//! motorhead — the game: front end (main menu, car and track selection, options), races
//! with the original HUD, pause and results. Reads a user-supplied install.
//!
//!   motorhead <installed_game> [--demo]
//!   motorhead <installed_game> --shot main|single|track|car|options|graphics|sound|controls|personal|statistics|credits|loading|race|pause|pausegfx|pausesfx|pausehud|results|rankings|league|leaguetable|leagueload|leagueresults|leaguemovie out.png
//!             [--size WxH] [--car N] [--track N] [--sim-seconds S] [--frame-hz HZ]
//!
//! Menus: arrows move, Enter selects, Esc goes back (a gamepad's d-pad, A and B too).
//! Race: the control layout's keys (Keyboard.clo: arrows drive, A/S gears, Space horn,
//! Shift handbrake, Ctrl look back, F1 in-car, F2 chase, F4 switch car, F5 rear mirror),
//! plus Respawn, Change camera and the FPS counter (our tasks, R, V and ~ by default), Esc pause. F9 switches Classic / Remaster graphics, F8 / Pause freezes the race (comparison shots),
//! Alt+Enter toggles fullscreen, F12 saves a screenshot (menus too) to the settings folder's `screenshots`. `--demo` lets the
//! AI drive your car; `--mirror` turns the rear mirror on; `--remaster` shoots in Remaster mode.
//! `--shot loading --menu-style modern --load-progress P` draws the Remaster loading screen's bar at P (1 = READY).
//! `--shot car --remaster --car-reveal wait|T` draws the Car screen's disc scanning for the garage (`wait`), or T seconds
//! into the car's reveal (0..0.4; the classic menu style: the photo's fade, 0..0.3); without it the car shows.
//! `--card-art DIR` writes the Discord poster's art pack (#784): each car's Remaster preview and each track's map, transparent PNGs, `art.txt`.

mod audio;
mod cheats;
mod controls;
mod demo;
mod front;
mod hiscore;
mod hud;
mod hud_emblem;
mod hud_glass;
mod hud_layout;
mod hud_perf;
mod hud_transport;
mod league;
mod menu_fx;
mod movie;
mod net;
mod playback;
mod proximity;
mod line_edit;
mod race_chat;
mod rumble;
mod slide_fx;
mod stats;
mod talk_key;

use controls::{Code, PadIn};
use front::{Display, Game, Screen};
use motorview::render::{parse_aa_strength, CarDetail, CarShading, CloudQuality, Gpu, GrassLevel, LightShadows, PostAa, PostAaKind, RenderAa, RenderAaKind, RemasterView, RenderMode, ShadowQuality, SkySource, Tonemap};
use motorview::{device, instance, png};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::monitor::MonitorHandle;
use winit::window::{Fullscreen, Window, WindowId};

/// `KIND[:P]` of `--aa-render` / `--aa-post`: the method and an optional strength in percent.
fn parse_aa<K>(v: &str, kind: fn(&str) -> Option<K>) -> Result<(K, Option<u32>), String> {
    let (k, p) = v.split_once(':').map_or((v, None), |(k, p)| (k, Some(p)));
    let strength = p.map(|p| parse_aa_strength(p).ok_or_else(|| format!("bad anti-aliasing strength {p:?} (2x, 4x, 8x, 16x or a percent)"))).transpose()?;
    Ok((kind(k).ok_or_else(|| format!("unknown anti-aliasing method {k:?}"))?, strength))
}

/// An `on|off` value of the flag `flag`.
fn on_off(flag: &str, v: &str) -> Result<bool, String> {
    match v.to_ascii_lowercase().as_str() {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(format!("unknown {flag} {v} (on|off)")),
    }
}

const USAGE: &str = "usage: motorhead [installed_game] [--demo] [--shot SCREEN out.png [--size WxH] [--perf] [--perf-style original|modern] [--perf-frames 60|144|stutter|low] [--perf-controls on|off] [--perf-scope on|off] [--perf-back on|off] [--attract] [--idle S] [--knockout] [--laps N] [--time-attack [--ghost run.ghl|run.mhr] [--save-ghost out.ghl --autopilot]] [--threaded-load [--cancel-load] [--cancel-upload]] [--league] [--league-div 0-3] [--locked none|TRACK,TRACK] [--league-name TEXT] [--season-end 1-7] [--stats FILE [--stats-page 0-3]] [--hiscores DIR] [--player-name NAME] [--team TEAM] [--sound-devices NAME;NAME;.. [--sound-device NAME]] [--leagues DIR] [--demos DIR] [--compare A,B [--car-a C] [--car-b C] [--lap-a N] [--lap-b N]] [--analysis-overlay working|drop|keep] [--analysis-drop FILE] [--ui-check] [--car N] [--track N] [--sim-seconds S] [--tune KEY=VALUE,...] [--engine-character \"carNN PITCH LOW HIGH LEVEL BODY AIR\"]... [--place X,Z[,HEADING[,FROM_Y]]] [--emblem P[@S]] [--club-seen] [--frame-hz HZ] [--mirror] [--cheat casper,gulliver,makeitrain,greatscott] [--free-look X,Y] [--orbit YAW,TILT] [--car-shading flat|gouraud|reflection|glenz] [--car-detail low|medium|high] [--remaster [--msaa 1|2|4|8] [--aa-render off|msaa|ssaa[:2x|4x|8x|16x]] [--aa-post off|fxaa|smaa|taa[:2x|4x|8x|16x]] [--colour-grade] [--no-hdr] [--tonemap neutral|aces|agx] [--exposure P] [--bloom P] [--ssao P] [--halos classic|smooth] [--flares classic|smooth] [--hud classic|modern] [--rev-meter G,I,A,S,B,T,D,R] [--hud-scale P] [--hud-margin P] [--hud-map circuit|close[,rotate]] [--hud-width full|16:9] [--hud-hide cluster,clocks,lap,pos,map,proximity,numbers,frame,delta,countdown,messages,wrongway,tags,chat,splits,plates] [--hud-place ELEM,ANCHOR,X,Y,SCALE]... [--hud-edit ELEM [--hud-mouse SPEC]] [--hud-show live|sector|sector-slow|chat|chat-typing] [--name-plates off|flat|see-through] [--shadows classic|real] [--blur classic|velocity] [--skids off|on|detailed] [--car-models original|generated] [--car-reveal wait|T]] [--motion-blur] [--view-distance PERCENT] [--no-fill] [--no-intro] [--no-rt] [--log-level normal|detailed|trace] [--weather dry|light|rain [--lightning T[,cloud]]] [--units metric|imperial] [--trees on|off] [--water on|off] [--car-water simple|full] [--rain-detail simple|full] [--water-reflect sky|scene] [--glass off|reflective|ssr] [--rt-reflections on|off] [--rt-shadows on|off] [--rt-sun-shadows on|off] [--rt-lamp-shadows on|off] [--rt-fog-beams on|off] [--rt-ao on|off] [--rt-glare on|off] [--rt-car-glare on|off] [--rt-emissive on|off] [--rt-softness PCT] [--rt-refl-distance M] [--rt-ao-reach M] [--local-light on|off] [--texture-pack on|off] [--grass off|short|full|ultra] [--grass-range P] [--car-lod-distance P] [--fog-strength P] [--god-rays P] [--sun-beams P] [--car-colours R,G,B/R,G,B/R,G,B] [--car-finish gloss|metallic|pearl[,F,F]]] [(--net-server HOST[:PORT] | --net-host PORT) (--net-create NAME [--net-track N] [--net-laps N] [--net-min-players N] [--net-weather dry|light|heavy|random] | --net-join NAME) [--net-password P] [--net-lag MS] [--net-loss PERCENT] [--net-cut AT_MS,LEN_MS] [--net-seat-file F] | --net-rejoin F [--net-seat-file F]] [--multi-state NAME] [--multi-server HOST[:PORT] [--multi-race [--persist]]] [--multi-rejoin yes|no] | --menu-walk SCREEN --keys ... [--max-frame-ms N] [--ui-check] [the shot's graphics flags] | --film SCREEN out.mp4 [--keys ...] [--replay F.mhr] [--film-seconds S] [--film-music on|off] [--film-codec h264|hevc|nvenc|png|edit] [--settings FILE] [the shot's flags] | --card-art DIR";

struct Args {
    root: PathBuf,
    shot: Option<(Screen, PathBuf)>,
    size: (u32, u32),
    car: usize,
    track: usize,
    sim_seconds: f32,
    /// `--place X,Z[,HEADING[,FROM_Y]]`: stand the followed car there before the shot's frames (dev tool for #366)
    place: Option<[f32; 4]>,
    /// `--club-seen`: the Credits screen shows the hidden page, as after the RuhrStadt club message
    club_seen: bool,
    /// race shots: the frame rate the race is stepped at (60; #374: other rates draw between physics ticks)
    frame_hz: f32,
    demo: bool,
    /// `--attract`: race shots are the attract demo (#210); `--idle S`: a menu shot after S seconds of the idle timer
    attract: bool,
    track_given: bool,
    idle: Option<f32>,
    /// race shots: play this recording (.mhr) back / drive with the up key held and save the
    /// recording here
    replay: Option<PathBuf>,
    playback: Option<String>,
    save_replay: Option<PathBuf>,
    ghost_demo: Option<PathBuf>,
    save_demo: Option<PathBuf>,
    ghost: Option<PathBuf>,
    save_ghost: Option<PathBuf>,
    autopilot: bool,
    /// `--perf`: the FPS counter (#545) shown, fed 1/60 s per frame
    perf: bool,
    /// `--perf-frames`: made-up frames for the FPS counter (#545)
    perf_frames: Option<motorview::frame_stats::Profile>,
    /// DEBUG (#719): `--emblem P[@S]`, the shot's player finished in place P (1..3) S seconds ago (`pretend_finish`)
    emblem: Option<(usize, f32)>,
    /// DEBUG: start the race through the loading screen and its worker thread (#335), as the window does
    threaded_load: bool,
    /// DEBUG with `--threaded-load`: press Esc once the worker runs, then load again
    cancel_load: bool,
    /// `--cancel-upload`: Esc once the GPU upload has started (#335)
    cancel_upload: bool,
    /// race in Time Attack (alone, with the record gaps)
    time_attack: bool,
    /// `--hud-show sector|sector-slow`: seed a sample sector delta after the race's frames (shots only, #409)
    sector_sample: Option<bool>,
    /// `--hud-show chat|chat-typing`: sample chat lines over the race (and the entry line when typing); shots only (#7)
    chat_sample: Option<bool>,
    knockout: bool,
    /// --laps N: the shot's race length (default: the track's)
    laps: Option<u32>,
    /// race shots: the current league's next race (a new league when headless)
    league: bool,
    /// league shots: you start in this division (0 = the final) instead of Division 3
    league_div: Option<usize>,
    /// simulate the unlock flags: `none` or a comma list of the flagged track names
    locked: Option<String>,
    /// league screen shots: the New league name entry with this text typed
    league_name: Option<String>,
    /// league shots: the season ends with this code 1..7 (results screen, `leaguemovie` plays its movie)
    season_end: Option<u32>,
    stats: Option<PathBuf>,
    stats_page: usize,
    /// rear mirror on
    mirror: bool,
    difficulty: Option<motor_sim::Difficulty>,
    /// #577 `--ai-style classic|rivals`: how the AI cars drive, over the setting
    ai_style: Option<motor_sim::AiStyle>,
    /// #201 `--weather dry|light|rain`: every offline race's weather, instead of the Random weather roll
    weather: Option<motor_sim::Weather>,
    /// #201 phase 7 `--lightning T[,cloud]`: one extra lightning strike at race time T, straight ahead (a wet race; sound too;
    /// #810: `cloud` = sheet lightning)
    lightning: Option<motorview::lightning::Force>,
    /// MotionBlur on (the race shot renders its last frames to build the history)
    motion_blur: bool,
    car_shading: Option<CarShading>,
    car_detail: Option<CarDetail>,
    /// draw in the Remaster graphics mode
    remaster: bool,
    /// `--no-rt` (#625): never ask the GPU device for REMASTER ray tracing (as settings.cfg `RayTracing Off`)
    no_rt: bool,
    /// REMASTER shot options: MSAA samples, post pass on (50 %), view distance in percent
    msaa: Option<u32>,
    /// `--aa-render KIND[:P]`, `--aa-post KIND[:P]`: method and optional strength
    render_aa: Option<(RenderAaKind, Option<u32>)>,
    post_aa: Option<(PostAaKind, Option<u32>)>,
    grade: bool,
    no_hdr: bool,
    tonemap: Option<Tonemap>,
    smooth_halos: Option<bool>,
    fog_style: Option<motorview::render::FogStyle>,
    /// `--fog-tune key=value,...`: the keys of `remaster/fog/trackNN.fog` over the track's own values
    fog_tune: Option<String>,
    /// --sky classic|hdri|dynamic (09-remaster 9.32, #439), --sky-exposure EV, --sky-yaw DEG (09-remaster 9.32)
    sky: Option<SkySource>,
    /// --sky-time S (#439 phase 2, DEBUG): the Dynamic sky's cloud clock held at S seconds (a shot holds it at
    /// --sim-seconds without this)
    sky_time: Option<f32>,
    sky_exposure: Option<f32>,
    sky_yaw: Option<f32>,
    /// --night DEG (#444 phase 5): the Dynamic sky's sun placed DEG degrees under the horizon (the track's night)
    night: Option<f32>,
    /// --time H[:MM]|own|dawn|noon|dusk|night (#444 phases 7, 8): the Dynamic sky's time of day (the sun on the track's day arc)
    time: Option<motorview::render::TimeOfDay>,
    /// --day-minutes M (#444 phase 7 stage B): a whole day takes M real minutes of the race's clock (with --time, else from
    /// the track's own hour)
    day_minutes: Option<f32>,
    no_sky_sun: bool,
    no_sky_ambient: bool,
    sky_ambient_tint: Option<f32>,
    smooth_flares: Option<bool>,
    retro_signs: Option<bool>,
    /// `--rt-reflections on|off` (#625 phase 2): REMASTER ray-traced paint reflections
    rt_reflections: Option<bool>,
    /// `--rt-shadows on|off` (#625 phases 4-5, #760 phase 2): REMASTER all three ray-traced shadow switches (sun, lamps,
    /// fog beams), applied before the single ones below
    rt_shadows: Option<bool>,
    /// `--rt-sun-shadows`, `--rt-lamp-shadows`, `--rt-fog-beams on|off` (#760 phase 2): one traced shadow switch each
    rt_sun_shadows: Option<bool>,
    rt_lamp_shadows: Option<bool>,
    rt_fog_beams: Option<bool>,
    /// `--rt-ao on|off` (#742): REMASTER ray-traced ambient occlusion (with Ambient occlusion on)
    rt_ao: Option<bool>,
    /// `--rt-glare on|off` (#798 phase 2): REMASTER the sun mirrored by the building glass (with Glass reflections on)
    rt_glare: Option<bool>,
    /// `--rt-car-glare on|off` (#800 phase 2): REMASTER the sun mirrored by the generated cars' windows
    rt_car_glare: Option<bool>,
    /// `--rt-emissive on|off` (#842 phase 2): REMASTER the signs and lit windows light their surroundings
    rt_emissive: Option<bool>,
    /// `--rt-softness P`, `--rt-refl-distance M`, `--rt-ao-reach M` (#760 phase 2): REMASTER ray tracing values (%, m, cm
    /// once parsed)
    rt_softness: Option<u32>,
    rt_refl_distance: Option<u32>,
    rt_ao_reach: Option<u32>,
    car_shadows: Option<bool>,
    velocity_blur: Option<bool>,
    /// --skids off|on|detailed: (marks drawn, detailed)
    skids: Option<(bool, bool)>,
    ssao: Option<u32>,
    generated_cars: Option<bool>,
    no_fill: bool,
    /// --no-intro: start at the main menu
    no_intro: bool,
    /// --log-level normal|detailed|trace (#637): the debug log's detail for this run, over settings.cfg's `LogLevel`
    log_level: Option<motor_log::Level>,
    /// --crash-notice crash|stopped (#637, with --shot): the "last session ended unexpectedly" notice, as after a panic or a kill
    crash_notice: Option<motor_log::Previous>,
    /// --shot: start the garage scene's background build on the way to the Car screen (the window's behaviour)
    prefetch: bool,
    light_shadows: Option<LightShadows>,
    /// `--grass`: REMASTER grass level
    grass: Option<GrassLevel>,
    /// `--grass-range`: REMASTER grass range, percent
    grass_range: Option<u32>,
    /// `--car-lod-distance`: REMASTER car detail distance, percent
    car_lod_distance: Option<u32>,
    /// `--fog-strength`: REMASTER fog strength, percent
    fog_strength: Option<u32>,
    /// `--god-rays`: REMASTER Dynamic sky god rays, percent of the track's (#836)
    god_rays: Option<u32>,
    /// `--sun-beams`: REMASTER sun beams under cover, percent of the track's dust (#839)
    sun_beams: Option<u32>,
    /// `--water-reflect`: REMASTER water reflections, true = the scene (SSR), false = the sky only
    water_ssr: Option<bool>,
    /// REMASTER glass curtain walls (#626): `--glass off|reflective|ssr` (`on` = ssr)
    glass: Option<motorview::render::GlassLevel>,
    local_light: Option<bool>,
    texture_pack: Option<bool>,
    /// `--water`: REMASTER water surfaces on/off (off: the original water textures)
    water: Option<bool>,
    /// `--car-water simple|full` (#770 phase 5)
    car_water: Option<bool>,
    /// `--rain-detail simple|full` (#774 phase 4)
    rain_full: Option<bool>,
    /// `--trees`: DEBUG REMASTER tree models on (#389; the default is off: the original tree cards)
    trees: Option<bool>,
    shadow_quality: Option<ShadowQuality>,
    cloud_quality: Option<CloudQuality>,
    /// --bench N: after the shot, time N more frames of the same view
    bench: usize,
    /// `--menu-walk SCREEN`: the menus on the window's path, in real time (#571), instead of a shot
    walk: bool,
    /// `--film SCREEN OUT` (#614): the shot's start, then `--keys` filmed at 60 fps with the game's sound, into a video
    film: bool,
    /// `--film-music on|off`: the CD music (and Menyloop.wav) in the film; off by default (the original's soundtrack)
    film_music: bool,
    /// `--film-codec h264|hevc|nvenc|png|edit` (Cine's encoders; png = a PNG sequence and audio.wav, edit = key frames every 0.5 s)
    film_codec: motorview::cine_render::Codec,
    /// `--film-seconds S`: the film stops after S seconds (else at the end of the keys, a replay at its end)
    film_seconds: Option<f32>,
    /// `--settings FILE` (#614): a shot or film starts from that settings.cfg instead of the defaults (the flags still win)
    settings_file: Option<PathBuf>,
    /// `--sim-seconds` was given: a film starts that far in (else at once)
    sim_given: bool,
    /// `--max-frame-ms N`: the walk fails when a key's handler or a frame after the first takes longer
    max_frame_ms: Option<f64>,
    /// --bench-move: step the race between the bench frames (camera and car motion for the blur)
    bench_move: bool,
    /// --bench-live (#444 phase 7 stage B): `--bench-move` timing the window's whole frame (`Game::prepare` too, nothing waited for)
    bench_live: bool,
    modern_hud: Option<bool>,
    /// NamePlates for the shot: 0 off, 1 flat, 2 see-through
    name_plates: Option<usize>,
    /// --units metric|imperial (#501)
    units: Option<front::Units>,
    modern_menu: Option<bool>,
    menu_stretch: Option<bool>,
    /// REMASTER HUD Settings for the shot (--hud-scale/--hud-margin/--hud-map/--hud-hide)
    hud: hud_layout::HudSettings,
    /// --hud-edit ELEM: the piece the layout editor's shot (`--shot hudedit`) has selected (#542)
    hud_edit: Option<hud_layout::HudElem>,
    /// --hud-mouse SPEC: the mouse in the layout editor's shot (#542 phase 3)
    hud_mouse: Option<String>,
    exposure: Option<u32>,
    bloom: Option<u32>,
    view_distance: Option<f32>,
    /// CustomCarColours on with these CarColour1..3
    car_colours: Option<[[u8; 3]; 3]>,
    /// REMASTER CarFinish1..3 (#135): one value for all three paints, or three
    car_finish: Option<[front::PaintFinish; 3]>,
    /// fixed free-look stick during the race shot
    free_look: Option<glam::Vec2>,
    /// `--orbit YAW,TILT` (degrees): the race shot frozen (F8) with the camera turned round the car and tilted
    orbit: Option<(f32, f32)>,
    record_audio: Option<PathBuf>,
    /// --acoustics on|off (with --record-audio, #752): the Remaster reverb; on also turns on the Remaster mode
    acoustics: Option<bool>,
    /// --engine-sound classic|enhanced (with --record-audio, #494)
    engine_sound: motorview::race_audio::EngineSound,
    /// --tune KEY=VALUE,... (repeatable): tunables by their tune.cfg key, set after start-up (#494 phase 4's kit)
    tune: Vec<String>,
    /// --engine-character "carNN pitch low high level body air" (repeatable): replace a car's Enhanced engine line for this run (#515)
    engine_character: Vec<String>,
    /// seconds of menu animation before a menu screenshot
    menu_time: f32,
    /// `--leave-time S`: press `--keys` after the menu has settled and run S more seconds (a Classic screen sliding out)
    leave_time: Option<f32>,
    /// REMASTER pause menu shots: the Restart / Exit hold's fill (0..1)
    pause_hold: Option<f32>,
    /// REMASTER loading screen shots (#90): the bar's share (0..1, 1 = READY)
    load_progress: Option<f32>,
    /// REMASTER Car screen shots (#543): the disc scanning (`wait`) or T seconds into the car's reveal
    car_reveal: Option<front::CarReveal>,
    /// --mode-dissolve P: the shot is the F9 dissolve P (0..1) of the way through
    mode_dissolve: Option<f32>,
    /// open the exit requester before the screenshot
    confirm_exit: bool,
    save_requester: Option<String>,
    cheats: Option<String>,
    keep_display: bool,
    /// REMASTER: navigation glyph set of the shot (keyboard, xbox, playstation)
    glyphs: Option<controls::Device>,
    /// REMASTER: write a sample sheet of the modern HUD fonts (9.21) instead of a shot
    font_specimen: Option<PathBuf>,
    /// REMASTER: write the glass rev meter at three fills (9.21 phase 4) instead of a shot
    rev_meter_sheet: Option<PathBuf>,
    /// #784: write the Discord poster's art pack (car renders, track maps, art.txt) into this folder instead of a shot
    card_art: Option<PathBuf>,
    /// REMASTER: the rev meter's tune (--rev-meter, 8 percentages as in RevMeterTune)
    rev_meter: Option<motorview::revmeter::RevMeterTune>,
    /// keys pressed before the screenshot (left,right,up,down,enter,esc)
    /// `--keys`: the keys to press, and `text:XYZ` entries to type (`Game::type_text`) and `click:X:Y` left clicks
    /// (window px, #557) in between
    keys: Vec<ShotKey>,
    /// text typed into the field a `--keys` Enter opened (a name, a team)
    type_text: Option<String>,
    /// `.MHI` tables of the Rankings shot read from this folder (never written), and the name that counts as you
    hiscores: Option<PathBuf>,
    leagues: Option<PathBuf>,
    demos: Option<PathBuf>,
    /// `--shot analysis`: the two laps (`--compare A,B`) with each side's car and lap (#429)
    compare: Option<[PathBuf; 2]>,
    compare_car: [Option<String>; 2],
    compare_lap: [Option<u32>; 2],
    /// `--analysis-overlay working|drop|keep`: the working overlay on the selected side, the drop overlay, or side B kept from outside
    analysis_overlay: Option<String>,
    /// `--analysis-drop FILE`: that file dropped on the screen before the shot (the drop path of #429 phase 4)
    analysis_drop: Option<PathBuf>,
    player_name: Option<String>,
    team: Option<String>,
    /// the Sound screen's output list (`;` between names) instead of the machine's, and the output picked in it (#260)
    sound_devices: Option<Vec<String>>,
    sound_device: Option<String>,
    /// `--car` was given (the network race's car; else the settings' car)
    car_given: bool,
    /// `--multi-state NAME`: the Multi page as one of the mockup's states (`Game::preview_multi`)
    multi_state: Option<String>,
    /// `--multi-server HOST[:PORT]`: the Internet tab's server for a shot (`NetServer` of the settings); given more
    /// than once (#621), all of them are the saved servers and the first is the open one
    multi_server: Vec<String>,
    /// `--multi-race`: through the Multi page to a network race and back to the room (#7 phase 5b)
    multi_race: bool,
    /// #709 `--multi-results-esc stay|leave`: Esc on the online results instead of Enter
    multi_results_esc: Option<bool>,
    /// `--multi-rejoin yes|no` (#554): the restarted game's way into a running race: `rejoin.cfg` beside settings.cfg (a private
    /// `XDG_CONFIG_HOME`), the requester answered yes (the race loads and a shot follows) or no
    multi_rejoin: Option<bool>,
    /// `--persist`: the game keeps its files as the interactive one does (`Demos/` beside settings.cfg), for a headless
    /// run of the recorded race's save (#412); use a private `XDG_CONFIG_HOME`
    persist: bool,
    /// multiplayer (#7) debug flags until the lobby exists: `--net-*`
    net: motorview::netplay::NetFlags,
}

fn parse_args() -> Result<Args, String> {
    let mut it = std::env::args().skip(1);
    let mut a = Args { root: PathBuf::new(), shot: None, size: (1280, 800), car: 1, track: 1, sim_seconds: 20.0, place: None, club_seen: false, frame_hz: 60.0, demo: false, attract: false, track_given: false, idle: None, replay: None, playback: None, save_replay: None, ghost_demo: None, save_demo: None, ghost: None, save_ghost: None, autopilot: false, perf: false, perf_frames: None, emblem: None, threaded_load: false, cancel_load: false, cancel_upload: false, time_attack: false, sector_sample: None, chat_sample: None, knockout: false, laps: None, league: false, league_div: None, locked: None, league_name: None, season_end: None, stats: None, stats_page: 0, mirror: false, difficulty: None, ai_style: None, weather: None, lightning: None, motion_blur: false, car_shading: None, car_detail: None, remaster: false, msaa: None, render_aa: None, post_aa: None, grade: false, no_hdr: false, tonemap: None, smooth_halos: None, fog_style: None, fog_tune: None, sky: None, sky_time: None, sky_exposure: None, sky_yaw: None, night: None, time: None, day_minutes: None, no_sky_sun: false, no_sky_ambient: false, sky_ambient_tint: None, smooth_flares: None, retro_signs: None, rt_reflections: None, rt_shadows: None, rt_sun_shadows: None, rt_lamp_shadows: None, rt_fog_beams: None, rt_ao: None, rt_glare: None, rt_car_glare: None, rt_emissive: None, rt_softness: None, rt_refl_distance: None, rt_ao_reach: None, car_shadows: None, velocity_blur: None, skids: None, ssao: None, generated_cars: None, no_fill: false, no_intro: false, prefetch: false, light_shadows: None, grass: None, grass_range: None, car_lod_distance: None, fog_strength: None, god_rays: None, sun_beams: None, water_ssr: None, glass: None, local_light: None, texture_pack: None, water: None, trees: None, car_water: None, rain_full: None, shadow_quality: None, cloud_quality: None, bench: 0, bench_move: false, bench_live: false, walk: false, film: false, film_music: false, film_codec: motorview::cine_render::Codec::H264, film_seconds: None, settings_file: None, sim_given: false, max_frame_ms: None, modern_hud: None, name_plates: None, units: None, modern_menu: None, menu_stretch: None, hud: Default::default(), hud_edit: None, hud_mouse: None, exposure: None, bloom: None, view_distance: None, car_colours: None, car_finish: None, free_look: None, orbit: None, record_audio: None, acoustics: None, engine_sound: Default::default(), tune: Vec::new(), engine_character: Vec::new(), menu_time: 0.5, leave_time: None, pause_hold: None, load_progress: None, car_reveal: None, mode_dissolve: None, confirm_exit: false, save_requester: None, cheats: None, keep_display: false, glyphs: None, font_specimen: None, rev_meter_sheet: None, card_art: None, rev_meter: None, keys: Vec::new(), type_text: None, hiscores: None, leagues: None, demos: None, compare: None, compare_car: [None, None], compare_lap: [None, None], analysis_overlay: None, analysis_drop: None, player_name: None, team: None, sound_devices: None, sound_device: None, car_given: false, multi_state: None, multi_server: Vec::new(), multi_race: false, multi_results_esc: None, multi_rejoin: None, persist: false, net: Default::default(), log_level: None, crash_notice: None, no_rt: false };
    let mut root = None;
    while let Some(x) = it.next() {
        let mut val = |n: &str| it.next().ok_or(format!("{n} needs a value"));
        match x.as_str() {
            "--shot" => {
                let s = val("--shot")?;
                let screen = Screen::parse(&s).ok_or(format!("unknown screen {s}"))?;
                a.shot = Some((screen, val("--shot")?.into()));
            }
            "--menu-walk" => {
                let s = val("--menu-walk")?;
                a.shot = Some((Screen::parse(&s).ok_or(format!("unknown screen {s}"))?, PathBuf::from("/dev/null")));
                a.walk = true;
            }
            "--film" => {
                let s = val("--film")?;
                let screen = Screen::parse(&s).ok_or(format!("unknown screen {s}"))?;
                a.shot = Some((screen, val("--film")?.into()));
                a.film = true;
            }
            "--settings" => a.settings_file = Some(val("--settings")?.into()),
            "--film-seconds" => a.film_seconds = Some(val("--film-seconds")?.parse().map_err(|_| "--film-seconds S")?),
            "--film-music" => a.film_music = on_off("--film-music", &val("--film-music")?)?,
            "--film-codec" => {
                let v = val("--film-codec")?;
                a.film_codec = motorview::cine_render::Codec::parse(&v).ok_or_else(|| format!("--film-codec: h264, hevc, nvenc, png or edit, not {v}"))?;
            }
            "--max-frame-ms" => a.max_frame_ms = Some(val("--max-frame-ms")?.parse().map_err(|_| "--max-frame-ms N")?),
            "--size" => {
                let v = val("--size")?;
                let (w, h) = v.split_once('x').ok_or("--size WxH")?;
                a.size = (w.parse().map_err(|_| "bad width")?, h.parse().map_err(|_| "bad height")?);
            }
            "--car" => { a.car = val("--car")?.parse().map_err(|_| "bad --car")?; a.car_given = true; }
            "--track" => { a.track = val("--track")?.parse().map_err(|_| "bad --track")?; a.track_given = true; }
            "--place" => {
                let v: Vec<f32> = val("--place")?.split(',').map(|s| s.trim().parse()).collect::<Result<_, _>>().map_err(|_| "bad --place X,Z[,HEADING[,FROM_Y]]")?;
                if !(2..=4).contains(&v.len()) {
                    return Err("bad --place X,Z[,HEADING[,FROM_Y]]".into());
                }
                a.place = Some([v[0], v[1], v.get(2).copied().unwrap_or(0.0), v.get(3).copied().unwrap_or(100.0)]);
            }
            "--club-seen" => a.club_seen = true,
            "--sim-seconds" => {
                a.sim_seconds = val("--sim-seconds")?.parse().map_err(|_| "bad --sim-seconds")?;
                a.sim_given = true;
            }
            "--frame-hz" => a.frame_hz = val("--frame-hz")?.parse::<f32>().ok().filter(|&h| (1.0..=1000.0).contains(&h)).ok_or("bad --frame-hz")?,
            "--demo" => a.demo = true,
            "--attract" => a.attract = true,
            "--idle" => a.idle = Some(val("--idle")?.parse().map_err(|_| "bad --idle")?),
            "--replay" => a.replay = Some(val("--replay")?.into()),
            "--playback" => a.playback = Some(val("--playback")?),
            "--save-replay" => a.save_replay = Some(val("--save-replay")?.into()),
            "--ghost-demo" => a.ghost_demo = Some(val("--ghost-demo")?.into()),
            "--save-demo" => a.save_demo = Some(val("--save-demo")?.into()),
            "--ghost" => a.ghost = Some(val("--ghost")?.into()),
            "--save-ghost" => a.save_ghost = Some(val("--save-ghost")?.into()),
            "--autopilot" => a.autopilot = true,
            // #545: the FPS counter as with its key held, at a fixed 60 fps
            "--perf" => a.perf = true,
            // REMASTER (#545): the FPS counter piece of a shot: its style, the Modern card's parts, made-up frames
            "--perf-style" => {
                let v = val("--perf-style")?;
                a.hud.perf_style = match v.as_str() {
                    "original" => hud_layout::PerfStyle::Original,
                    "modern" => hud_layout::PerfStyle::Modern,
                    _ => return Err(format!("unknown --perf-style {v} (original|modern)")),
                };
            }
            "--perf-controls" => a.hud.perf_controls = on_off("--perf-controls", &val("--perf-controls")?)?,
            "--perf-scope" => a.hud.perf_scope = on_off("--perf-scope", &val("--perf-scope")?)?,
            "--perf-back" => a.hud.perf_back = on_off("--perf-back", &val("--perf-back")?)?,
            "--perf-frames" => {
                let v = val("--perf-frames")?;
                a.perf_frames = Some(motorview::frame_stats::Profile::parse(&v).ok_or(format!("unknown --perf-frames {v} (60|144|stutter|low)"))?);
            }
            "--emblem" => {
                let v = val("--emblem")?;
                let (p, t) = v.split_once('@').unwrap_or((v.as_str(), "4"));
                let p: usize = p.parse().ok().filter(|p| (1..=3).contains(p)).ok_or("--emblem: place 1, 2 or 3 [@seconds]")?;
                a.emblem = Some((p, t.parse().map_err(|_| "--emblem: bad seconds")?));
            }
            "--threaded-load" => a.threaded_load = true,
            "--cancel-load" => a.cancel_load = true,
            "--cancel-upload" => a.cancel_upload = true,
            "--time-attack" => a.time_attack = true,
            "--knockout" => a.knockout = true,
            "--laps" => a.laps = Some(val("--laps")?.parse().ok().filter(|n| (1..=99).contains(n)).ok_or("--laps needs 1-99")?),
            "--league" => a.league = true,
            "--league-div" => a.league_div = Some(val("--league-div")?.parse().ok().filter(|d| *d <= 3).ok_or("--league-div needs 0-3")?),
            "--league-name" => a.league_name = Some(val("--league-name")?),
            "--season-end" => a.season_end = Some(val("--season-end")?.parse().ok().filter(|c| (1..=7).contains(c)).ok_or("--season-end needs 1-7")?),
            "--stats" => a.stats = Some(PathBuf::from(val("--stats")?)),
            "--stats-page" => a.stats_page = val("--stats-page")?.parse().map_err(|_| "--stats-page needs 0-3")?,
            "--locked" => a.locked = Some(val("--locked")?),
            "--mirror" => a.mirror = true,
            "--difficulty" => {
                use motor_sim::Difficulty::*;
                a.difficulty = Some(match val("--difficulty")?.as_str() {
                    "easy" => Easy,
                    "medium" => Medium,
                    "hard" => Hard,
                    "beginner" => Beginner,
                    _ => return Err("--difficulty easy|medium|hard|beginner".into()),
                });
            }
            "--ai-style" => a.ai_style = Some(motor_sim::AiStyle::parse(&val("--ai-style")?).ok_or("--ai-style classic|rivals")?),
            "--lightning" => a.lightning = Some(motorview::lightning::Force::parse(&val("--lightning")?).ok_or("bad --lightning (T or T,cloud)")?),
            "--weather" => a.weather = Some(motor_sim::Weather::parse(&val("--weather")?).ok_or("--weather dry|light|rain")?),
            "--motion-blur" => a.motion_blur = true,
            "--car-detail" => {
                let v = val("--car-detail")?;
                a.car_detail = Some(CarDetail::parse(&v).ok_or(format!("unknown car detail {v}"))?);
            }
            "--car-shading" => {
                let v = val("--car-shading")?;
                a.car_shading = Some(CarShading::parse(&v).ok_or(format!("unknown car shading {v}"))?);
            }
            "--remaster" => a.remaster = true,
            "--no-rt" => a.no_rt = true,
            "--no-msaa" => a.msaa = Some(1),
            "--aa-render" => a.render_aa = Some(parse_aa(&val("--aa-render")?, RenderAaKind::parse)?),
            "--aa-post" => a.post_aa = Some(parse_aa(&val("--aa-post")?, PostAaKind::parse)?),
            "--msaa" => a.msaa = Some(val("--msaa")?.parse().map_err(|e: std::num::ParseIntError| e.to_string())?),
            "--colour-grade" => a.grade = true,
            "--no-hdr" => a.no_hdr = true,
            "--tonemap" => {
                let v = val("--tonemap")?;
                a.tonemap = Some(Tonemap::parse(&v).ok_or(format!("unknown tonemapper {v}"))?);
            }
            "--exposure" => a.exposure = Some(val("--exposure")?.parse().map_err(|e: std::num::ParseIntError| e.to_string())?),
            "--fog" => {
                let v = val("--fog")?;
                a.fog_style = Some(motorview::render::FogStyle::parse(&v).ok_or(format!("unknown fog style {v}"))?);
            }
            "--fog-tune" => {
                let v = val("--fog-tune")?;
                if !v.contains('=') {
                    return Err(format!("--fog-tune takes key=value pairs (start=20,full=120,density=0.5,colour=sky; the keys of remaster/fog/trackNN.fog), got {v}"));
                }
                a.fog_tune = Some(v);
            }
            "--sky" => {
                let v = val("--sky")?;
                a.sky = Some(match v.to_ascii_lowercase().as_str() {
                    "classic" | "band" => SkySource::Classic,
                    "hdri" | "dome" => SkySource::Hdri,
                    "dynamic" | "atmosphere" => SkySource::Dynamic,
                    _ => return Err(format!("unknown sky {v} (classic, hdri or dynamic)")),
                });
            }
            "--sky-time" => a.sky_time = Some(val("--sky-time")?.parse().map_err(|e: std::num::ParseFloatError| e.to_string())?),
            "--sky-exposure" => a.sky_exposure = Some(val("--sky-exposure")?.parse().map_err(|e: std::num::ParseFloatError| e.to_string())?),
            "--time" => {
                let v = val("--time")?;
                a.time = Some(motorview::render::TimeOfDay::parse(&v).ok_or(format!("bad --time {v} (H, H:MM in 0..24, own, dawn, noon, dusk or night)"))?);
            }
            "--day-minutes" => {
                let v = val("--day-minutes")?;
                a.day_minutes = Some(v.parse().ok().filter(|m: &f32| *m >= 0.0 && m.is_finite()).ok_or(format!("bad --day-minutes {v} (real minutes a whole day takes, 0 = still)"))?);
            }
            "--night" => {
                let v = val("--night")?;
                a.night = Some(v.parse().ok().filter(|d: &f32| (0.0..=90.0).contains(d)).ok_or(format!("bad --night {v} (degrees under the horizon, 0..90)"))?);
            }
            "--no-sky-sun" => a.no_sky_sun = true,
            "--no-sky-ambient" => a.no_sky_ambient = true,
            "--sky-ambient-tint" => a.sky_ambient_tint = Some(val("--sky-ambient-tint")?.parse().map_err(|e: std::num::ParseFloatError| e.to_string())?),
            "--sky-yaw" => a.sky_yaw = Some(val("--sky-yaw")?.parse().map_err(|e: std::num::ParseFloatError| e.to_string())?),
            "--halos" => {
                let v = val("--halos")?;
                a.smooth_halos = Some(match v.to_ascii_lowercase().as_str() {
                    "classic" => false,
                    "smooth" => true,
                    _ => return Err(format!("unknown halo style {v}")),
                });
            }
            "--flares" => {
                let v = val("--flares")?;
                a.smooth_flares = Some(match v.to_ascii_lowercase().as_str() {
                    "classic" => false,
                    "smooth" => true,
                    _ => return Err(format!("unknown flare style {v}")),
                });
            }
            // REMASTER ray tracing switches (#625, #742, #760, #798)
            "--rt-reflections" | "--rt-shadows" | "--rt-sun-shadows" | "--rt-lamp-shadows" | "--rt-fog-beams" | "--rt-ao" | "--rt-glare" | "--rt-car-glare" | "--rt-emissive" => {
                let v = val(x.as_str())?;
                let on = Some(match v.to_ascii_lowercase().as_str() {
                    "on" => true,
                    "off" => false,
                    _ => return Err(format!("unknown {} value {v}", &x[2..])),
                });
                match x.as_str() {
                    "--rt-reflections" => a.rt_reflections = on,
                    "--rt-shadows" => a.rt_shadows = on,
                    "--rt-sun-shadows" => a.rt_sun_shadows = on,
                    "--rt-lamp-shadows" => a.rt_lamp_shadows = on,
                    "--rt-fog-beams" => a.rt_fog_beams = on,
                    "--rt-glare" => a.rt_glare = on,
                    "--rt-car-glare" => a.rt_car_glare = on,
                    "--rt-emissive" => a.rt_emissive = on,
                    _ => a.rt_ao = on,
                }
            }
            // REMASTER ray tracing values (#760 phase 2)
            "--rt-softness" => {
                let (lo, hi) = RemasterView::RT_SOFTNESS;
                a.rt_softness = Some(val("--rt-softness")?.parse::<u32>().map_err(|e| e.to_string())?.clamp(lo, hi));
            }
            "--rt-refl-distance" => {
                let (lo, hi) = RemasterView::RT_REFL_DISTANCE;
                a.rt_refl_distance = Some(val("--rt-refl-distance")?.parse::<u32>().map_err(|e| e.to_string())?.clamp(lo, hi));
            }
            "--rt-ao-reach" => {
                let (lo, hi) = RemasterView::RT_AO_REACH;
                let m = val("--rt-ao-reach")?.parse::<f32>().map_err(|e| e.to_string())?;
                a.rt_ao_reach = Some(((m * 100.0).round().max(0.0) as u32).clamp(lo, hi));
            }
            "--signs" => {
                let v = val("--signs")?;
                a.retro_signs = Some(match v.to_ascii_lowercase().as_str() {
                    "on" => true,
                    "off" => false,
                    _ => return Err(format!("unknown signs value {v}")),
                });
            }
            "--shadows" => {
                let v = val("--shadows")?;
                a.car_shadows = Some(match v.to_ascii_lowercase().as_str() {
                    "classic" => false,
                    "real" => true,
                    _ => return Err(format!("unknown shadow style {v}")),
                });
            }
            "--blur" => {
                let v = val("--blur")?;
                a.velocity_blur = Some(match v.to_ascii_lowercase().as_str() {
                    "classic" => false,
                    "velocity" => true,
                    _ => return Err(format!("unknown motion blur style {v}")),
                });
            }
            "--skids" => {
                let v = val("--skids")?;
                a.skids = Some(match v.to_ascii_lowercase().as_str() {
                    "off" => (false, false),
                    "on" | "classic" => (true, false),
                    "detailed" => (true, true),
                    _ => return Err(format!("unknown skid marks {v}")),
                });
            }
            "--light-shadows" => {
                let v = val("--light-shadows")?;
                a.light_shadows = Some(LightShadows::parse(&v).ok_or(format!("unknown light shadows {v}"))?);
            }
            "--shadow-quality" => {
                let v = val("--shadow-quality")?;
                a.shadow_quality = Some(ShadowQuality::parse(&v).ok_or(format!("unknown shadow quality {v} (low|medium|high|ultra)"))?);
            }
            "--cloud-quality" => {
                let v = val("--cloud-quality")?;
                a.cloud_quality = Some(CloudQuality::parse(&v).ok_or(format!("unknown cloud quality {v} (low|medium|high)"))?);
            }
            "--bench-move" => a.bench_move = true,
            "--bench-live" => (a.bench_move, a.bench_live) = (true, true),
            "--ui-check" => UI_CHECK.store(true, std::sync::atomic::Ordering::Relaxed),
            "--bench" => a.bench = val("--bench")?.parse().map_err(|e: std::num::ParseIntError| e.to_string())?,
            "--no-fill" => a.no_fill = true,
            "--no-intro" => a.no_intro = true,
            "--log-level" => {
                let v = val("--log-level")?;
                a.log_level = Some(motor_log::Level::parse(&v).ok_or(format!("unknown log level {v} (normal|detailed|trace)"))?);
            }
            "--crash-notice" => {
                a.crash_notice = Some(match val("--crash-notice")?.as_str() {
                    "crash" => motor_log::Previous::Unclean { panicked: true },
                    "stopped" => motor_log::Previous::Unclean { panicked: false },
                    v => return Err(format!("unknown --crash-notice {v} (crash|stopped)")),
                })
            }
            "--prefetch" => a.prefetch = true,
            "--grass" => {
                let v = val("--grass")?;
                a.grass = Some(GrassLevel::parse(&v).ok_or(format!("unknown grass level {v} (off|short|full|ultra)"))?);
            }
            "--grass-range" => {
                let (lo, hi) = RemasterView::GRASS_RANGE;
                a.grass_range = Some(val("--grass-range")?.parse::<u32>().map_err(|e| e.to_string())?.clamp(lo, hi));
            }
            "--car-lod-distance" => {
                let (lo, hi) = RemasterView::CAR_LOD_DISTANCE;
                a.car_lod_distance = Some(val("--car-lod-distance")?.parse::<u32>().map_err(|e| e.to_string())?.clamp(lo, hi));
            }
            "--god-rays" => {
                let (lo, hi) = RemasterView::GOD_RAYS;
                a.god_rays = Some(val("--god-rays")?.parse::<u32>().map_err(|e| e.to_string())?.clamp(lo, hi));
            }
            "--sun-beams" => {
                let (lo, hi) = RemasterView::SUN_BEAMS;
                a.sun_beams = Some(val("--sun-beams")?.parse::<u32>().map_err(|e| e.to_string())?.clamp(lo, hi));
            }
            "--fog-strength" => {
                let (lo, hi) = RemasterView::FOG_STRENGTH;
                a.fog_strength = Some(val("--fog-strength")?.parse::<u32>().map_err(|e| e.to_string())?.clamp(lo, hi));
            }
            "--trees" => {
                let v = val("--trees")?;
                a.trees = Some(match v.to_ascii_lowercase().as_str() {
                    "on" => true,
                    "off" => false,
                    _ => return Err(format!("unknown trees {v} (on|off)")),
                });
            }
            "--car-water" => {
                let v = val("--car-water")?;
                a.car_water = Some(match v.to_ascii_lowercase().as_str() {
                    "full" => true,
                    "simple" => false,
                    _ => return Err(format!("unknown car water {v} (simple|full)")),
                });
            }
            "--rain-detail" => {
                let v = val("--rain-detail")?;
                a.rain_full = Some(match v.to_ascii_lowercase().as_str() {
                    "full" => true,
                    "simple" => false,
                    _ => return Err(format!("unknown rain detail {v} (simple|full)")),
                });
            }
            "--water" => {
                let v = val("--water")?;
                a.water = Some(match v.to_ascii_lowercase().as_str() {
                    "on" => true,
                    "off" => false,
                    _ => return Err(format!("unknown water {v} (on|off)")),
                });
            }
            "--texture-pack" => {
                let v = val("--texture-pack")?;
                a.texture_pack = Some(match v.to_ascii_lowercase().as_str() {
                    "on" => true,
                    "off" => false,
                    _ => return Err(format!("unknown texture pack {v} (on|off)")),
                });
            }
            "--local-light" => {
                let v = val("--local-light")?;
                a.local_light = Some(match v.to_ascii_lowercase().as_str() {
                    "on" => true,
                    "off" => false,
                    _ => return Err(format!("unknown local light {v} (on|off)")),
                });
            }
            "--water-reflect" => {
                let v = val("--water-reflect")?;
                a.water_ssr = Some(match v.to_ascii_lowercase().as_str() {
                    "sky" => false,
                    "scene" => true,
                    _ => return Err(format!("unknown water reflections {v} (sky|scene)")),
                });
            }
            "--glass" => {
                let v = val("--glass")?;
                a.glass = Some(motorview::render::GlassLevel::parse(&v).ok_or_else(|| format!("unknown glass {v} (off|reflective|ssr)"))?);
            }
            "--car-models" => {
                let v = val("--car-models")?;
                a.generated_cars = Some(match v.to_ascii_lowercase().as_str() {
                    "original" => false,
                    "generated" => true,
                    _ => return Err(format!("unknown car models {v}")),
                });
            }
            "--font-specimen" => a.font_specimen = Some(val("--font-specimen")?.into()),
            "--rev-meter-sheet" => a.rev_meter_sheet = Some(val("--rev-meter-sheet")?.into()),
            "--card-art" => a.card_art = Some(val("--card-art")?.into()),
            "--rev-meter" => {
                let v: Vec<u32> = val("--rev-meter")?.split(',').map(|x| x.trim().parse::<u32>().map_err(|e| e.to_string())).collect::<Result<_, _>>()?;
                let v = <[u32; motorview::revmeter::RevMeterTune::FIELDS]>::try_from(v.as_slice()).map_err(|_| "--rev-meter wants 8 values: glow,inner,alpha,spec,bloom,thickness,depth,roundness".to_string())?;
                a.rev_meter = Some(motorview::revmeter::RevMeterTune::from_array(v));
            }
            "--menu-style" => {
                let v = val("--menu-style")?;
                a.modern_menu = Some(match v.to_ascii_lowercase().as_str() {
                    "classic" => false,
                    "modern" => true,
                    _ => return Err(format!("unknown menu style {v}")),
                });
            }
            "--menu-picture" => {
                let v = val("--menu-picture")?;
                a.menu_stretch = Some(match v.to_ascii_lowercase().as_str() {
                    "stretch" => true,
                    "keep" => false,
                    _ => return Err(format!("unknown menu picture {v}")),
                });
            }
            "--hud" => {
                let v = val("--hud")?;
                a.modern_hud = Some(match v.to_ascii_lowercase().as_str() {
                    "classic" => false,
                    "modern" => true,
                    _ => return Err(format!("unknown HUD style {v}")),
                });
            }
            "--units" => {
                let v = val("--units")?;
                a.units = Some(match v.to_ascii_lowercase().as_str() {
                    "metric" | "kmh" | "kph" => front::Units::Metric,
                    "imperial" | "mph" => front::Units::Imperial,
                    _ => return Err(format!("unknown units {v} (metric|imperial)")),
                });
            }
            "--name-plates" => {
                let v = val("--name-plates")?;
                a.name_plates = Some(match v.to_ascii_lowercase().as_str() {
                    "off" | "none" => 0,
                    "flat" => 1,
                    "see-through" | "transparent" => 2,
                    _ => return Err(format!("unknown name plates {v}")),
                });
            }
            "--hud-scale" => a.hud.scale = val("--hud-scale")?.parse().map_err(|e: std::num::ParseIntError| e.to_string())?,
            "--hud-margin" => a.hud.margin = val("--hud-margin")?.parse::<u32>().map_err(|e| e.to_string())?.min(100),
            "--hud-map" => {
                for m in val("--hud-map")?.split(',') {
                    match m.to_ascii_lowercase().as_str() {
                        "circuit" => a.hud.map_mode = hud_layout::MapMode::Circuit,
                        "close" => a.hud.map_mode = hud_layout::MapMode::Close,
                        "rotate" => a.hud.map_rotate = true,
                        _ => return Err(format!("unknown --hud-map value {m}")),
                    }
                }
            }
            // #703: the HUD over the whole window or its centre 16:9
            "--hud-width" => {
                a.hud.width = match val("--hud-width")?.to_ascii_lowercase().as_str() {
                    "full" => hud_layout::HudWidth::Full,
                    "16:9" | "16x9" => hud_layout::HudWidth::Box16x9,
                    v => return Err(format!("unknown --hud-width value {v} (full or 16:9)")),
                };
            }
            "--hud-hide" => {
                for e in val("--hud-hide")?.split(',') {
                    let h = &mut a.hud;
                    match e.to_ascii_lowercase().as_str() {
                        "cluster" => h.cluster = false,
                        "clocks" => h.clocks = [false; 3],
                        "lap" => h.lap = false,
                        "pos" => h.pos = false,
                        "map" => h.map = false,
                        "proximity" => h.proximity = false,
                        "numbers" => h.map_numbers = false,
                        "frame" => h.plate_frame = false,
                        "delta" => h.sector_delay = 0,
                        "countdown" => h.countdown = false,
                        "messages" => h.messages = false,
                        "wrongway" => h.wrong_way = false,
                        "tags" => h.mode_tags = false,
                        "chat" => h.chat = false,
                        "splits" => h.splits = false,
                        "plates" => h.plates = false,
                        _ => return Err(format!("unknown --hud-hide element {e}")),
                    }
                }
            }
            // REMASTER (#542): place a piece as the settings.cfg `HudPlace` line does: ELEM,ANCHOR,X,Y,SCALE (repeatable)
            "--hud-place" => {
                let v = val("--hud-place")?;
                let mut it = v.split([',', ' ']).filter(|x| !x.is_empty());
                let elem = it.next().unwrap_or("");
                if !a.hud.layout.apply_place(elem, &mut it) {
                    return Err(format!("bad --hud-place {v} (ELEM,ANCHOR,X,Y,SCALE)"));
                }
            }
            // REMASTER (#542): the piece `--shot hudedit` has selected
            "--hud-edit" => {
                let v = val("--hud-edit")?;
                a.hud_edit = Some(hud_layout::HudElem::from_key(&v).ok_or(format!("unknown --hud-edit element {v}"))?);
            }
            "--hud-mouse" => a.hud_mouse = Some(val("--hud-mouse")?),
            "--hud-show" => {
                for e in val("--hud-show")?.split(',') {
                    match e.to_ascii_lowercase().as_str() {
                        "live" => a.hud.live_gaps = true,
                        "sector" => a.sector_sample = Some(false),
                        "sector-slow" => a.sector_sample = Some(true),
                        "chat" => a.chat_sample = Some(false),
                        "chat-typing" => a.chat_sample = Some(true),
                        _ => return Err(format!("unknown --hud-show element {e}")),
                    }
                }
            }
            "--ssao" => a.ssao = Some(val("--ssao")?.parse().map_err(|e: std::num::ParseIntError| e.to_string())?),
            "--bloom" => a.bloom = Some(val("--bloom")?.parse().map_err(|e: std::num::ParseIntError| e.to_string())?),
            "--view-distance" => a.view_distance = Some(val("--view-distance")?.parse::<f32>().map_err(|e| e.to_string())? / 100.0),
            "--car-colours" => {
                let v = val("--car-colours")?;
                let c: Vec<[u8; 3]> = v
                    .split('/')
                    .map(|c| {
                        let n: Vec<u8> = c.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                        n.try_into().map_err(|_| "--car-colours R,G,B/R,G,B/R,G,B")
                    })
                    .collect::<Result<_, _>>()?;
                a.car_colours = Some(c.try_into().map_err(|_| "--car-colours needs 3 colours")?);
            }
            "--car-finish" => {
                let v = val("--car-finish")?;
                let f: Vec<front::PaintFinish> = v.split(',').map(|x| front::PaintFinish::from_key(x.trim()).ok_or("--car-finish gloss|metallic|pearl[,F,F]")).collect::<Result<_, _>>()?;
                a.car_finish = Some(match f[..] {
                    [one] => [one; 3],
                    [x, y, z] => [x, y, z],
                    _ => return Err("--car-finish needs 1 or 3 finishes".into()),
                });
            }
            "--orbit" => {
                let v = val("--orbit")?;
                let (y, t) = v.split_once(',').ok_or("--orbit YAW,TILT")?;
                a.orbit = Some((y.trim().parse().map_err(|_| "bad --orbit")?, t.trim().parse().map_err(|_| "bad --orbit")?));
            }
            "--free-look" => {
                let v = val("--free-look")?;
                let (x, y) = v.split_once(',').ok_or("--free-look X,Y")?;
                a.free_look = Some(glam::Vec2::new(x.trim().parse().map_err(|_| "bad --free-look")?, y.trim().parse().map_err(|_| "bad --free-look")?));
            }
            "--confirm-exit" => a.confirm_exit = true,
            "--save-requester" => a.save_requester = Some(val("--save-requester")?),
            "--cheat" => a.cheats = Some(val("--cheat")?),
            "--keep-display" => a.keep_display = true,
            "--glyphs" => {
                let v = val("--glyphs")?;
                a.glyphs = Some(controls::Device::parse(&v).ok_or_else(|| format!("unknown glyph set {v}"))?);
            }
            "--keys" => {
                for k in val("--keys")?.split(',') {
                    // #707: `ctrl+` / `shift+` before a key name or `code:NAME` hold that modifier
                    let (mut ctrl, mut shift, mut k) = (false, false, k);
                    loop {
                        if let Some(r) = k.strip_prefix("ctrl+") {
                            (ctrl, k) = (true, r);
                        } else if let Some(r) = k.strip_prefix("shift+") {
                            (shift, k) = (true, r);
                        } else {
                            break;
                        }
                    }
                    let held = |c: KeyCode| if ctrl || shift { ShotKey::Mods(ctrl, shift, c) } else { ShotKey::Key(c) };
                    if let Some(t) = k.strip_prefix("text:") {
                        a.keys.push(ShotKey::Text(t.to_owned()));
                        continue;
                    }
                    // REMASTER (#557): a left click at window px X:Y of the shot (the Glass menus' point-and-click)
                    if let Some(t) = k.strip_prefix("click:") {
                        let xy = t.split_once(':').and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)));
                        a.keys.push(ShotKey::Click(xy.ok_or("--keys: bad click:X:Y")?));
                        continue;
                    }
                    // REMASTER (#557): N wheel notches at window px X:Y (up for a positive N)
                    if let Some(t) = k.strip_prefix("wheel:") {
                        let v: Option<(f32, f32, i32)> = (|| {
                            let mut p = t.split(':');
                            Some((p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?))
                        })();
                        let (x, y, n) = v.ok_or("--keys: bad wheel:X:Y:N")?;
                        a.keys.push(ShotKey::Wheel((x, y), n));
                        continue;
                    }
                    // `code:NAME` = the key of a DirectInput name (code:LeftControl, code:M, code:F13), for a combination to record (#569);
                    // `pad:NAME` = that pad button pressed (pad:North), as the pad capture takes it
                    if let Some(t) = k.strip_prefix("code:") {
                        match Code::parse(t) {
                            Some(Code::Key(c)) => a.keys.push(held(c)),
                            _ => return Err("--keys: bad code:NAME (a key's DirectInput name)".into()),
                        }
                        continue;
                    }
                    if let Some(t) = k.strip_prefix("pad:") {
                        a.keys.push(ShotKey::Pad(PadIn::parse(t).ok_or("--keys: bad pad:NAME")?));
                        continue;
                    }
                    if let Some(t) = k.strip_prefix("wait:") {
                        a.keys.push(ShotKey::Wait(t.parse().map_err(|_| "--keys: bad wait:SECONDS")?));
                        continue;
                    }
                    // `f9`: the graphics-mode key, as the window takes it (not a `Game::key`; #571's menu walk)
                    if k == "f9" {
                        a.keys.push(ShotKey::Mode);
                        continue;
                    }
                    a.keys.push(held(match k {
                        "left" => KeyCode::ArrowLeft,
                        "right" => KeyCode::ArrowRight,
                        "up" => KeyCode::ArrowUp,
                        "down" => KeyCode::ArrowDown,
                        "enter" => KeyCode::Enter,
                        "esc" => KeyCode::Escape,
                        "tabl" => KeyCode::PageUp,
                        "tabr" => KeyCode::PageDown,
                        // the Remaster Rankings' difficulty keys (Z / C, LT / RT)
                        "difl" => KeyCode::KeyZ,
                        "difr" => KeyCode::KeyC,
                        "apply" => KeyCode::Space,
                        "reset" => KeyCode::KeyR,
                        // the Results screen's WATCH key
                        "watch" => KeyCode::KeyX,
                        "delete" => KeyCode::Delete,
                        // the Remaster Multi page's EDIT SERVER (#621)
                        "f2" => KeyCode::F2,
                        // the Classic Multi page's Insert (a new address-book entry, #7 phase 8)
                        "insert" => KeyCode::Insert,
                        "backspace" => KeyCode::Backspace,
                        // a text field's caret (#707)
                        "home" => KeyCode::Home,
                        "end" => KeyCode::End,
                        // the pad's X and Y (the pad keyboard's delete and space)
                        "padx" => KeyCode::F6,
                        "pady" => KeyCode::F5,
                        // the HUD layout editor's options (O, the pad's View)
                        "options" => KeyCode::KeyO,
                        // the multiplayer room (#7): T types a chat line, key0..key9 send the chat keys
                        "chat" => KeyCode::KeyT,
                        // the owner's remove-a-player key
                        "remove" => KeyCode::KeyK,
                        x if x.strip_prefix("key").is_some_and(|d| d.len() == 1 && d.as_bytes()[0].is_ascii_digit()) => {
                            [KeyCode::Digit0, KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3, KeyCode::Digit4, KeyCode::Digit5, KeyCode::Digit6, KeyCode::Digit7, KeyCode::Digit8, KeyCode::Digit9][usize::from(x.as_bytes()[3] - b'0')]
                        }
                        x => return Err(format!("--keys: unknown key {x}")),
                    }));
                }
            }
            "--type" => a.type_text = Some(val("--type")?),
            "--multi-state" => a.multi_state = Some(val("--multi-state")?),
            "--multi-server" => a.multi_server.push(val("--multi-server")?),
            "--multi-race" => a.multi_race = true,
            "--multi-results-esc" => {
                a.multi_results_esc = Some(match val("--multi-results-esc")?.as_str() {
                    "stay" => false,
                    "leave" => true,
                    _ => return Err("--multi-results-esc stay|leave".into()),
                })
            }
            "--multi-rejoin" => {
                a.multi_rejoin = Some(match val("--multi-rejoin")?.as_str() {
                    "yes" => true,
                    "no" => false,
                    other => return Err(format!("--multi-rejoin {other}: yes or no")),
                })
            }
            "--persist" => a.persist = true,
            "--hiscores" => a.hiscores = Some(PathBuf::from(val("--hiscores")?)),
            "--leagues" => a.leagues = Some(PathBuf::from(val("--leagues")?)),
            "--demos" => a.demos = Some(PathBuf::from(val("--demos")?)),
            "--compare" => {
                let v = val("--compare")?;
                let (x, y) = v.split_once(',').ok_or("--compare takes A,B")?;
                a.compare = Some([PathBuf::from(x), PathBuf::from(y)]);
            }
            "--car-a" => a.compare_car[0] = Some(val("--car-a")?),
            "--car-b" => a.compare_car[1] = Some(val("--car-b")?),
            "--lap-a" => a.compare_lap[0] = Some(val("--lap-a")?.parse().map_err(|_| "bad --lap-a")?),
            "--lap-b" => a.compare_lap[1] = Some(val("--lap-b")?.parse().map_err(|_| "bad --lap-b")?),
            "--analysis-overlay" => match val("--analysis-overlay")?.as_str() {
                x @ ("working" | "drop" | "keep") => a.analysis_overlay = Some(x.to_string()),
                x => return Err(format!("--analysis-overlay: unknown overlay {x} (working, drop, keep)")),
            },
            "--analysis-drop" => a.analysis_drop = Some(PathBuf::from(val("--analysis-drop")?)),
            "--player-name" => a.player_name = Some(val("--player-name")?),
            "--team" => a.team = Some(val("--team")?),
            "--sound-devices" => a.sound_devices = Some(val("--sound-devices")?.split(';').filter(|n| !n.is_empty()).map(str::to_string).collect()),
            "--sound-device" => a.sound_device = Some(val("--sound-device")?),
            "--mode-dissolve" => a.mode_dissolve = Some(val("--mode-dissolve")?.parse::<f32>().map_err(|_| "bad --mode-dissolve")?.clamp(0.0, 1.0)),
            "--pause-hold" => a.pause_hold = Some(val("--pause-hold")?.parse::<f32>().map_err(|_| "bad --pause-hold")?.clamp(0.0, 1.0)),
            "--car-reveal" => {
                let v = val("--car-reveal")?;
                a.car_reveal = Some(if v == "wait" { front::CarReveal::Wait } else { front::CarReveal::Reveal(v.parse::<f32>().map_err(|_| "bad --car-reveal (wait or seconds)")?.max(0.0)) });
            }
            "--load-progress" => a.load_progress = Some(val("--load-progress")?.parse::<f32>().map_err(|_| "bad --load-progress")?.clamp(0.0, 1.0)),
            "--menu-time" => a.menu_time = val("--menu-time")?.parse().map_err(|_| "bad --menu-time")?,
            "--leave-time" => a.leave_time = Some(val("--leave-time")?.parse().map_err(|_| "bad --leave-time")?),
            "--engine-sound" => {
                let v = val("--engine-sound")?;
                // the settings file maps the removed values to Classic; a flag that asks for one says so
                a.engine_sound = match v.to_ascii_lowercase().as_str() {
                    "classic" => motorview::race_audio::EngineSound::Classic,
                    "enhanced" => motorview::race_audio::EngineSound::Enhanced,
                    _ => return Err(format!("--engine-sound: classic or enhanced (the baked / live engine-sim ones were removed), not {v}")),
                };
            }
            "--record-audio" => a.record_audio = Some(val("--record-audio")?.into()),
            "--acoustics" => {
                let v = val("--acoustics")?;
                a.acoustics = Some(match v.to_ascii_lowercase().as_str() {
                    "on" => true,
                    "off" => false,
                    _ => return Err(format!("--acoustics: on or off, not {v}")),
                });
            }
            "--tune" => a.tune.push(val("--tune")?),
            "--engine-character" => a.engine_character.push(val("--engine-character")?),
            "-h" | "--help" => return Err(USAGE.into()),
            f if f.starts_with("--net-") => {
                if !a.net.take(f, &mut val)? {
                    return Err(format!("unexpected argument {x}\n{USAGE}"));
                }
            }
            _ if root.is_none() => root = Some(PathBuf::from(x)),
            _ => return Err(format!("unexpected argument {x}\n{USAGE}")),
        }
    }
    // a film of a race (a replay) starts at its first frame unless `--sim-seconds` skips into it
    if a.film && !a.sim_given {
        a.sim_seconds = 0.0;
    }
    a.root = root.or_else(motor_data::fs::default_install_root).ok_or_else(|| format!("{}\n{USAGE}", motor_data::fs::NOT_FOUND))?;
    Ok(a)
}

/// One entry of `--keys`: a key to press, or text to type into the field being edited.
enum ShotKey {
    Key(KeyCode),
    /// `ctrl+KEY`, `shift+KEY`, `ctrl+shift+KEY` (#707): the key with Ctrl / Shift held (a text field's editing keys)
    Mods(bool, bool, KeyCode),
    Text(String),
    /// `wait:S`: the game runs for S seconds in real time (a connection answers meanwhile)
    Wait(f32),
    /// `click:X:Y`: the left button pressed and let go at window px (X, Y)
    Click((f32, f32)),
    /// `wheel:X:Y:N`: N wheel notches at window px (X, Y), up for a positive N (#557)
    Wheel((f32, f32), i32),
    /// `pad:NAME`: a pad button pressed (#569)
    Pad(PadIn),
    /// `f9`: Classic <-> Remaster graphics (`Game::toggle_render_mode`)
    Mode,
}

impl ShotKey {
    fn press(&self, game: &mut Game) {
        match self {
            ShotKey::Key(k) => game.key(*k),
            ShotKey::Mods(ctrl, shift, k) => {
                (game.ctrl, game.shift) = (*ctrl, *shift);
                game.key(*k);
                (game.ctrl, game.shift) = (false, false);
            }
            ShotKey::Mode => {
                if game.is_render_mode_key(KeyCode::F9) {
                    game.toggle_render_mode();
                }
            }
            // (as the window does: a text field takes the letters, else the pause menu's cheat codes)
            ShotKey::Text(t) if game.editing_text() => game.type_text(t),
            ShotKey::Text(t) => game.cheat_text(t),
            ShotKey::Click((x, y)) => {
                // a picture first: the Glass widgets record where they take a click while drawn (`menu_hits`)
                let size = game.view_size;
                game.layers(size);
                game.pointer_moved(*x, *y, size);
                game.controls.mouse_button(0, true);
                game.controls.used_keyboard();
                game.menu_mouse(KeyCode::Enter);
                game.controls.mouse_button(0, false);
                // a slider set by the click moves a key step a frame
                for _ in 0..120 {
                    if !game.menu_sliding() {
                        break;
                    }
                    game.layers(size);
                    game.update(1.0 / 60.0, &HashSet::new());
                }
            }
            ShotKey::Pad(p) => {
                game.controls.fake_pad_pressed(*p);
                game.poll_pads();
            }
            ShotKey::Wheel((x, y), n) => {
                let size = game.view_size;
                game.layers(size);
                game.pointer_moved(*x, *y, size);
                game.controls.used_keyboard();
                // the window's wheel: up is Left, down is Right (`menu_mouse` turns it into Up / Down over a list's row)
                for _ in 0..n.unsigned_abs() {
                    game.menu_mouse(if *n > 0 { KeyCode::ArrowLeft } else { KeyCode::ArrowRight });
                }
            }
            ShotKey::Wait(s) => {
                for _ in 0..(s * 60.0) as usize {
                    game.update(1.0 / 60.0, &HashSet::new());
                    std::thread::sleep(Duration::from_millis(16));
                }
            }
        }
    }
}

/// `--shot` of a network race (#7): how long to wait for the server to start it.
const NET_SHOT_WAIT_S: u64 = 120;

/// Headless: put the game on `screen` (racing first if needed) and save a PNG.
/// design choice (09-remaster 9.1 rule 2, 9.7): how long the optional F9 dissolve takes
const DISSOLVE_SECS: f32 = 0.3;

/// `--ui-check` (#571 phase 4): every shot, bench and walk frame also builds its UI with and without the tessellation
/// memo and the cached runs and stops at the first difference (`Game::check_ui`).
static UI_CHECK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The `--ui-check` of one frame (outside the timed part); a difference ends the program with exit code 3.
fn ui_check(game: &Game, size: (u32, u32)) {
    if UI_CHECK.load(std::sync::atomic::Ordering::Relaxed) {
        if let Err(e) = game.check_ui(size) {
            eprintln!("{e} (screen {:?})", game.screen);
            std::process::exit(3);
        }
    }
}

/// The old image's share `p` (0..1) of the way through the dissolve: smoothstep, 1 -> 0.
fn dissolve_alpha(p: f32) -> f64 {
    let t = p.clamp(0.0, 1.0);
    (1.0 - t * t * (3.0 - 2.0 * t)) as f64
}

/// Multiplayer (#7): connect (and host) as the `--net-*` flags say; `--car` (else the settings' car), the settings'
/// track and laps are what `--net-create` offers unless `--net-track` / `--net-laps` say otherwise.
/// #786 a headless load wait's frame, drawn and dropped: a load that rehearses (a network race; with `--prefetch`
/// every REMASTER load, #788) goes on only after drawing the race (`Game::load_frame_wanted`), which the window does
/// every frame.
fn load_frame(game: &Game, gpu: &Gpu, (w, h): (u32, u32)) {
    if game.load_frame_wanted() {
        drop(gpu.offscreen_submit(w, h, |g, enc, target, depth| game.render(g, enc, target, depth, (w, h))));
    }
}

fn start_net(game: &mut Game, a: &Args) -> Result<(), String> {
    let s = &game.settings;
    let car = if a.car_given { a.car as u32 } else { game.cars[s.car].id };
    let track = game.tracks[s.track].n;
    let laps = s.laps.clamp(1, u32::from(motor_net::proto::LAPS_MAX));
    // #578: the weekly room knows a player by its key (headless shots read or make it too: give them their own
    // XDG_CONFIG_HOME)
    if a.net.daily() {
        net::init_player_key(hiscore::key_path(true));
    }
    game.net = Some(net::NetGame::start(&a.net, &a.root, car as u8, track as u8, laps as u8, &s.player_name, s.player_colour, game.horn_name())?);
    // #835: the flags' player readies by itself: its profile goes first
    game.net_send_profile(car as u8);
    Ok(())
}

fn shot(a: &Args, screen: Screen, path: &Path) -> Result<(), String> {
    let mut game = Game::new(a.root.clone());
    // #614: the look of a saved settings.cfg (the trailer's films); everything below and the flags still win
    if let Some(f) = &a.settings_file {
        game.apply_settings_text(&std::fs::read_to_string(f).map_err(|e| format!("--settings {}: {e}", f.display()))?);
    }
    game.prefetch = a.prefetch || a.walk;
    // the walk is the window's path: the screens open at once, the menu scene and the drive come from their workers (#543, #571)
    game.garage_wait = !a.walk;
    game.view_size = a.size;
    game.perf.shot = a.perf;
    game.perf.demo = a.perf_frames;
    // a results shot has no human unless `--autopilot` drives the human car (the YOU row)
    game.demo = a.demo || (matches!(screen, Screen::Results) && !a.autopilot);
    game.settings.cam.mirror = a.mirror;
    if let Some(c) = &a.cheats {
        game.cheats.set_by_names(c)?;
    }
    if a.time_attack {
        game.game_type = front::GameType::TimeAttack;
    }
    if a.knockout {
        game.game_type = front::GameType::Knockout;
    }
    game.free_look = a.free_look;
    if let Some(s) = a.multi_server.first() {
        game.settings.net_server = s.clone();
        if a.multi_server.len() > 1 {
            game.settings.net_book = a.multi_server.iter().map(|addr| front::BookEntry { addr: addr.clone(), desc: String::new() }).collect();
        }
        // #578: the weekly card of the Internet tab needs the player key, as `--net-daily` (give shots their own XDG_CONFIG_HOME)
        net::init_player_key(hiscore::key_path(true));
    }
    if let Some(c) = a.car_colours {
        game.settings.custom_car_colours = true;
        game.settings.car_colours = c;
    }
    if let Some(f) = a.car_finish {
        game.settings.car_finish = f;
    }
    game.settings.car = game.car_index(a.car as u32); // --car N: file carNN.car
    game.settings.track = game.track_index(a.track as u32); // --track N: file TrackN.trk
    game.settings.laps = a.laps.unwrap_or(game.tracks[game.settings.track].laps);
    game.settings.view.motion_blur = a.motion_blur;
    if let Some(d) = a.difficulty {
        game.settings.difficulty = d;
    }
    if let Some(s) = a.ai_style {
        game.settings.ai_style = s;
    }
    game.weather_flag = a.weather;
    game.lightning_flag = a.lightning;
    if let Some(c) = a.car_shading {
        game.settings.view.car_shading = c;
    }
    if let Some(c) = a.car_detail {
        game.settings.view.car_detail = c;
    }
    if a.remaster {
        game.settings.view.mode = RenderMode::Remaster;
    }
    if let Some((on, _)) = a.skids {
        game.settings.skid_marks = on;
    }
    let r = &mut game.settings.view.remaster;
    if let Some((_, detailed)) = a.skids {
        r.skids_detailed = detailed;
    }
    if let Some(n) = a.msaa {
        r.render_aa = RenderAa::msaa(n);
    }
    if let Some((kind, strength)) = a.render_aa {
        r.render_aa = RenderAa { kind, strength: strength.unwrap_or(r.render_aa.strength) };
    }
    if let Some((kind, strength)) = a.post_aa {
        r.post_aa = PostAa { kind, strength: strength.unwrap_or(r.post_aa.strength) };
    }
    if a.grade {
        (r.grade, r.vignette, r.grain) = (50, 50, 50);
    }
    r.hdr &= !a.no_hdr;
    r.tonemap = a.tonemap.unwrap_or(r.tonemap);
    r.smooth_halos = a.smooth_halos.unwrap_or(r.smooth_halos);
    r.fog_style = a.fog_style.unwrap_or(r.fog_style);
    if let Some(t) = &a.fog_tune {
        // the keys over this track's own fog (the league's next race may differ: its track keeps the override too)
        let (f, warnings) = motorview::fog::from_text(&t.replace(',', "\n").replace('=', " "), motorview::fog::load(&a.root, a.track as u32));
        for w in warnings {
            log::warn!(target: "render", "--fog-tune: {w}");
        }
        r.fog_tune = Some(f);
    }
    r.sky = a.sky.unwrap_or(r.sky);
    // the Dynamic sky's clouds stand where the wind has carried them by then, in every frame drawn for the shot (the
    // warm-up frames of TAA and the volumetric fog pin the clock at their own sim time, #628)
    r.sky_time = Some(a.sky_time.unwrap_or(a.sim_seconds));
    // #444 phase 5: the night is the Dynamic sky's
    if let (Some(d), None, None) = (a.night, a.time, a.day_minutes) {
        r.sky = SkySource::Dynamic;
        r.sky_recipe = Some(motorview::sky_dyn::night_recipe(motorview::sky_dyn::load(&a.root, a.track as u32), d));
    }
    // #444 phase 7: a time of day puts the sun on the track's day arc (`--night` is ignored with it)
    if let Some(h) = a.time.or(a.day_minutes.map(|_| motorview::render::TimeOfDay::at(f32::NAN))) {
        r.sky = SkySource::Dynamic;
        r.time_of_day = Some(motorview::render::TimeOfDay { day_minutes: a.day_minutes.unwrap_or(0.0), ..h });
    }
    r.sky_tune.exposure = a.sky_exposure.unwrap_or(r.sky_tune.exposure);
    r.sky_tune.yaw = a.sky_yaw.unwrap_or(r.sky_tune.yaw);
    r.sky_tune.sun &= !a.no_sky_sun;
    r.sky_tune.ambient &= !a.no_sky_ambient;
    r.sky_tune.ambient_tint = a.sky_ambient_tint.unwrap_or(r.sky_tune.ambient_tint);
    r.smooth_flares = a.smooth_flares.unwrap_or(r.smooth_flares);
    r.retro_signs = a.retro_signs.unwrap_or(r.retro_signs);
    // #760: naming an effect On turns the master on; with the master off in the saved settings the effects not named stay
    // off, so exactly the named ones trace (as the flags did before the master)
    if [a.rt_reflections, a.rt_shadows, a.rt_sun_shadows, a.rt_lamp_shadows, a.rt_fog_beams, a.rt_ao, a.rt_glare, a.rt_car_glare, a.rt_emissive].contains(&Some(true)) {
        if !r.rt {
            (r.rt_reflections, r.rt_sun_shadows, r.rt_lamp_shadows, r.rt_fog_beams, r.rt_ao, r.rt_glare, r.rt_car_glare, r.rt_emissive) = (false, false, false, false, false, false, false, false);
        }
        r.rt = true;
    }
    r.rt_reflections = a.rt_reflections.unwrap_or(r.rt_reflections);
    // (#760 phase 2: `--rt-shadows` sets the three shadow switches, the single flags then override)
    if let Some(on) = a.rt_shadows {
        (r.rt_sun_shadows, r.rt_lamp_shadows, r.rt_fog_beams) = (on, on, on);
    }
    r.rt_sun_shadows = a.rt_sun_shadows.unwrap_or(r.rt_sun_shadows);
    r.rt_lamp_shadows = a.rt_lamp_shadows.unwrap_or(r.rt_lamp_shadows);
    r.rt_fog_beams = a.rt_fog_beams.unwrap_or(r.rt_fog_beams);
    r.rt_ao = a.rt_ao.unwrap_or(r.rt_ao);
    r.rt_glare = a.rt_glare.unwrap_or(r.rt_glare);
    r.rt_car_glare = a.rt_car_glare.unwrap_or(r.rt_car_glare);
    r.rt_emissive = a.rt_emissive.unwrap_or(r.rt_emissive);
    r.rt_softness = a.rt_softness.unwrap_or(r.rt_softness);
    r.rt_refl_distance = a.rt_refl_distance.unwrap_or(r.rt_refl_distance);
    r.rt_ao_reach = a.rt_ao_reach.unwrap_or(r.rt_ao_reach);
    r.car_shadows = a.car_shadows.unwrap_or(r.car_shadows);
    r.velocity_blur = a.velocity_blur.unwrap_or(r.velocity_blur);
    r.generated_cars = a.generated_cars.unwrap_or(r.generated_cars);
    r.world_fill = !a.no_fill;
    r.grass = a.grass.unwrap_or(r.grass);
    r.grass_range = a.grass_range.unwrap_or(r.grass_range);
    r.car_lod_distance = a.car_lod_distance.unwrap_or(r.car_lod_distance);
    r.fog_strength = a.fog_strength.unwrap_or(r.fog_strength);
    r.god_rays = a.god_rays.unwrap_or(r.god_rays);
    r.sun_beams = a.sun_beams.unwrap_or(r.sun_beams);
    r.water = a.water.unwrap_or(r.water);
    r.car_water = a.car_water.unwrap_or(r.car_water);
    r.rain_full = a.rain_full.unwrap_or(r.rain_full);
    r.tree_models = a.trees.unwrap_or(r.tree_models);
    r.water_ssr = a.water_ssr.unwrap_or(r.water_ssr);
    r.glass = a.glass.unwrap_or(r.glass);
    r.local_light = a.local_light.unwrap_or(r.local_light);
    r.texture_pack = a.texture_pack.unwrap_or(r.texture_pack);
    r.light_shadows = a.light_shadows.unwrap_or(r.light_shadows);
    r.shadow_quality = a.shadow_quality.unwrap_or(r.shadow_quality);
    r.cloud_quality = a.cloud_quality.unwrap_or(r.cloud_quality);
    r.modern_hud = a.modern_hud.unwrap_or(r.modern_hud);
    r.modern_menu = a.modern_menu.unwrap_or(r.modern_menu);
    r.rev_meter = a.rev_meter.unwrap_or(r.rev_meter);
    game.settings.menu_stretch = a.menu_stretch.unwrap_or(game.settings.menu_stretch);
    let (lo, hi) = hud_layout::SCALE_RANGE;
    game.settings.hud = hud_layout::HudSettings { scale: a.hud.scale.clamp(lo, hi), ..a.hud };
    game.settings.name_plates = a.name_plates.unwrap_or(game.settings.name_plates);
    game.settings.units = a.units.unwrap_or(game.settings.units);
    // the --hud-* toggles are the shot's own set; Custom shows them (the centre texts draw as with All)
    game.settings.info_detail = hud_layout::INFO_CUSTOM;
    r.exposure = a.exposure.unwrap_or(r.exposure);
    r.bloom = a.bloom.unwrap_or(r.bloom);
    r.ssao = a.ssao.unwrap_or(r.ssao);
    if let Some(d) = a.view_distance {
        game.settings.view.distance = d;
    }
    if let Some(l) = &a.locked {
        let on: Vec<&str> = l.split(',').filter(|n| *n != "none").collect();
        game.flagged = Some(game.tracks.iter().map(|t| on.iter().any(|n| n.eq_ignore_ascii_case(&t.name))).collect());
    }
    if let Some(dir) = &a.hiscores {
        game.preview_hiscores(dir, a.player_name.as_deref());
    } else if let Some(n) = &a.player_name {
        game.settings.player_name = n.clone();
    }
    if let Some(t) = &a.team {
        game.settings.team = t.clone();
    }
    game.club_seen = a.club_seen;
    if a.persist {
        game.preview_persist();
    }
    if let Some(dir) = &a.leagues {
        game.preview_leagues(dir);
    }
    if let Some(dir) = &a.demos {
        game.preview_demos(dir);
    }
    if let Some(list) = &a.sound_devices {
        game.preview_sound_devices(list, a.sound_device.as_deref());
    }
    if let Some(f) = &a.stats {
        game.preview_stats(&stats::Stats::load(f), a.stats_page);
    }
    // before the screen opens: the control options pick their page from it, a name requester its keyboard sheet
    if let Some(d) = a.glyphs {
        game.controls.last = d;
    }
    if let Some(n) = &a.league_name {
        game.go(Screen::League);
        game.preview_league_name(n);
    }
    if let Some(c) = a.season_end {
        game.preview_season_end(c);
    }
    if a.league {
        // the league dial's Continue: the next race's track, then the car screen
        game.go(Screen::League);
        if let Some(d) = a.league_div {
            game.preview_league_div(d);
        }
        game.key(KeyCode::Enter);
    } else if let Some(d) = a.league_div {
        // a league screen's shot (View standings, Load) with you in that division
        game.preview_league_div(d);
    }
    let inst = instance();
    let adapter = pollster::block_on(inst.request_adapter(&Default::default())).map_err(|e| format!("no GPU adapter: {e}"))?;
    game.render_device = adapter.get_info().name;
    // (the shot reads no settings.cfg: ray tracing may be asked for unless `--no-rt`, #625)
    let (dev, queue) = pollster::block_on(device(&adapter, !a.no_rt))?;
    let mut gpu = Gpu::new(&adapter, dev, queue, wgpu::TextureFormat::Rgba8Unorm);
    front::set_rt_gpu(gpu.rt_available());
    // REMASTER local light: the whole probe bake in the shot (#83)
    gpu.wait_local_light(true);
    gpu.load_ui(&game.assets.atlas);
    let (w, h) = a.size;
    let mut keys = HashSet::new();
    if let Some(f) = &a.ghost {
        // a saved lap (.ghl), or the first lap of a recording (.mhr)
        game.ghost_override = Some(match f.extension().and_then(|e| e.to_str()) {
            Some("ghl") => motor_sim::replay::GhostTrack::load(f)?.0,
            _ => motor_sim::replay::Recording::load(f)?.ghost(&game.root)?,
        });
    }
    if a.save_replay.is_some() {
        game.save_mhr = true;
    }
    if a.save_replay.is_some() || a.save_demo.is_some() {
        game.settings.record_race = true;
        game.demo_export = a.save_demo.clone();
        keys.insert(KeyCode::ArrowUp);
    }
    // Ghost mode: race the recorded cars of an .MDE
    if let Some(f) = &a.ghost_demo {
        game.ghost_demo = Some(motor_data::mde::Mde::load(f).map_err(|e| e.to_string())?);
        game.game_type = front::GameType::GhostMode;
    }
    let dt = 1.0 / 60.0;
    match screen {
        s if s.in_race() || s == Screen::Results => {
            match &a.replay {
                // an .MDE is watched as a demo (GameType 6), an .mhr is replayed from its inputs
                Some(f) if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("mde")) => game.start_watch(motor_data::mde::Mde::load(f).map_err(|e| e.to_string())?)?,
                Some(f) => game.start_playback(motor_sim::replay::Recording::load(f)?)?,
                // #7: a network race, the window's way: connect, wait until the server starts the race, load it
                // #7 phase 5b: the lobby's way: the Multi page (`--multi-server`), `--keys` on it (join, ready), then the same wait
                None if a.multi_race => {
                    game.go(Screen::Multi);
                    for k in &a.keys {
                        for _ in 0..90 {
                            game.update(dt, &HashSet::new());
                            std::thread::sleep(Duration::from_millis(16));
                        }
                        k.press(&mut game);
                    }
                    let t0 = Instant::now();
                    while game.screen != Screen::Race || game.load_frame_wanted() {
                        game.update(dt, &HashSet::new());
                        game.prepare(&mut gpu);
                        load_frame(&game, &gpu, a.size);
                        std::thread::sleep(Duration::from_millis(2));
                        if game.net.is_none() || t0.elapsed() > Duration::from_secs(NET_SHOT_WAIT_S) {
                            return Err(format!("the network race did not load (screen {:?})", game.screen));
                        }
                    }
                }
                // #554: the restarted game's way: the seat file, the question over the main menu, then the race
                None if a.multi_rejoin.is_some() => {
                    game.preview_persist();
                    game.offer_rejoin();
                    let t0 = Instant::now();
                    while !game.rejoin_asking() {
                        game.update(dt, &HashSet::new());
                        game.prepare(&mut gpu);
                        std::thread::sleep(Duration::from_millis(2));
                        if game.net.is_none() || t0.elapsed() > Duration::from_secs(NET_SHOT_WAIT_S) {
                            return Err("no offer to rejoin: the seat is not held".into());
                        }
                    }
                    println!("rejoin: the requester is up on {:?}", game.screen);
                    if a.multi_rejoin == Some(false) {
                        game.key(KeyCode::Escape);
                        game.update(dt, &HashSet::new());
                        println!("rejoin: declined, the connection is {}", if game.net.is_some() { "still there" } else { "closed" });
                        return Ok(());
                    }
                    game.key(KeyCode::Enter);
                    while game.screen != Screen::Race || game.load_frame_wanted() {
                        game.update(dt, &HashSet::new());
                        game.prepare(&mut gpu);
                        load_frame(&game, &gpu, a.size);
                        std::thread::sleep(Duration::from_millis(2));
                        if game.net.is_none() || t0.elapsed() > Duration::from_secs(NET_SHOT_WAIT_S) {
                            return Err(format!("the network race did not load (screen {:?})", game.screen));
                        }
                    }
                }
                None if a.net.wanted() => {
                    start_net(&mut game, a)?;
                    let t0 = Instant::now();
                    while game.screen != Screen::Race || game.load_frame_wanted() {
                        game.update(dt, &HashSet::new());
                        game.prepare(&mut gpu);
                        load_frame(&game, &gpu, a.size);
                        std::thread::sleep(Duration::from_millis(2));
                        if game.net.is_none() || t0.elapsed() > Duration::from_secs(NET_SHOT_WAIT_S) {
                            return Err(format!("the network race did not load (screen {:?})", game.screen));
                        }
                    }
                }
                None if a.threaded_load => {
                    // the window's path: the loading screen starts the worker, the race follows
                    game.go(Screen::Loading);
                    if a.cancel_load {
                        while game.load_progress().is_none() {
                            game.update(dt, &HashSet::new());
                        }
                        std::thread::sleep(Duration::from_millis(100));
                        println!("cancel: at {:?}", game.load_progress());
                        game.key(KeyCode::Escape);
                        println!("cancel: screen {:?}, load running: {}", game.screen, game.load_progress().is_some());
                        game.go(Screen::Loading);
                    }
                    if a.cancel_upload {
                        while !game.load_uploading() && game.screen == Screen::Loading {
                            game.update(dt, &HashSet::new());
                            game.prepare(&mut gpu);
                            std::thread::sleep(Duration::from_millis(2));
                        }
                        println!("cancel: at {:?}, uploading {}", game.load_progress(), game.load_uploading());
                        game.key(KeyCode::Escape);
                        println!("cancel: screen {:?}, load running: {}", game.screen, game.load_progress().is_some());
                        game.go(Screen::Loading);
                    }
                    let t0 = Instant::now();
                    // the window's frame: `update`, then `prepare` (the upload's slices)
                    while game.screen == Screen::Loading {
                        game.update(dt, &HashSet::new());
                        game.prepare(&mut gpu);
                        load_frame(&game, &gpu, a.size);
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    if game.race.is_none() {
                        return Err("the threaded load failed".into());
                    }
                    println!("threaded load: {:.0} ms until the race screen", t0.elapsed().as_secs_f32() * 1000.0);
                }
                None => {
                    if a.attract {
                        game.begin_attract(a.track_given.then_some(game.settings.track));
                    }
                    game.start_race()?
                }
            }
            if a.autopilot {
                if let Some(r) = &mut game.race {
                    r.sess.race.autopilot = true;
                }
            }
            // REMASTER demo play (#346): the playback controls in a state (the held controls are the shot's held keys)
            if let Some(spec) = &a.playback {
                let (held, ptr, press) = game.set_playback(spec)?;
                keys.extend(held);
                if let Some((x, y)) = ptr {
                    game.pointer_moved(x, y, (w, h));
                }
                if press {
                    game.controls.mouse_button(0, true);
                }
            }
            // the race screen first: `prepare` loads the REMASTER menu-drive scene (Neo City) on a
            // modern-menu screen, over the race's scene
            if let (Some([x, z, hd, fy]), Some(r)) = (a.place, game.race.as_mut()) {
                let slot = r.sess.focus;
                if !r.sess.race.place_at(slot, x, z, hd, fy) {
                    return Err(format!("--place: no ground at {x},{z} below y {fy}"));
                }
            }
            game.screen = Screen::Race;
            game.prepare(&mut gpu);
            let limit = if screen == Screen::Results { 3600.0 } else { a.sim_seconds };
            // the race's frames at `--frame-hz` (60 by default: the loading above stays at 1/60)
            let dt = 1.0 / a.frame_hz;
            let mut t = 0.0;
            while t < limit && game.screen == Screen::Race {
                game.update(dt, &keys);
                t += dt;
                // a network race runs on the server's clock: real time
                if game.net.is_some() {
                    std::thread::sleep(Duration::from_secs_f32(dt));
                }
                // MotionBlur blends with the previous frames: draw the last few
                // (REMASTER TAA and the volumetric fog's temporal filter accumulate over 16 of them)
                let taa = a.remaster && matches!(a.post_aa, Some((PostAaKind::Taa, _)));
                let volumetric = a.remaster && a.fog_style == Some(motorview::render::FogStyle::Volumetric);
                if (a.motion_blur && t > limit - 10.0 * dt || (taa || volumetric) && t > limit - 16.0 * dt) && t + dt < limit {
                    // each warm-up frame at its own sim time (#628): the water and wind in the history move as a real run
                    // moves them and repeat, instead of following the wall clock
                    gpu.pin_clock(Some(t));
                    gpu.offscreen(w, h, |g, enc, target, depth| game.render(g, enc, target, depth, (w, h)));
                }
            }
            // `--orbit`: the F8 freeze with the camera turned (active pause free look); a few frames let it settle
            if let (Some((yaw, tilt)), Some(r)) = (a.orbit, game.race.as_mut()) {
                r.sess.set_orbit(yaw.to_radians(), tilt.to_radians());
                game.frozen = true;
                for _ in 0..30 {
                    game.update(dt, &keys);
                }
            }
            // `--emblem P[@S]` (#719): the player's finish in place P, S seconds ago, for the podium emblem and its panels
            if let (Some((place, secs)), Some(r)) = (a.emblem, game.race.as_mut()) {
                hud_emblem::pretend_finish(r, place, secs);
            }
            // `--hud-show sector`: sector 1 ahead of the best lap with a best-lap message; `sector-slow`: sector 2 behind it
            if let (Some(slow), Some(r)) = (a.sector_sample.filter(|_| a.hud.sector_delay > 0), game.race.as_mut()) {
                (r.sector_flash, r.lap_flash) = if slow { (Some((4.0, 2, 1_234)), None) } else { (Some((4.0, 1, -214)), Some((4.0, 83_120, true, Some(-540)))) };
            }
            // `--hud-show chat`: sample chat lines (a long one wraps); `chat-typing` adds the line being typed
            if let (Some(typing), true) = (a.chat_sample, game.race.is_some()) {
                use front::menu_modern::ChatLine;
                let line = |n: Option<(&str, [u8; 3])>, t: &str| ChatLine { from: n.map(|(n, c)| (n.to_owned(), c)), text: t.to_owned() };
                if let Some(r) = game.race.as_mut() {
                    r.chat.push(line(Some(("Fredrik", [0x7c, 0xf0, 0xa8])), "good luck everyone"));
                    r.chat.push(line(Some(("Danne", [0xc7, 0x9b, 0xff])), "nice start! watch the first corner, it is slippery on the inside line"));
                    r.chat.push(line(None, "Axl left the race"));
                    r.chat.push(line(Some(("Fredrik", [0x7c, 0xf0, 0xa8])), "gg"));
                }
                if typing {
                    game.race_type();
                    if let Some(r) = game.race.as_mut() {
                        r.chat.text = "see you at the chicane".into();
                    }
                }
            }
            if screen.race_paused() {
                game.key(KeyCode::Escape);
                // REMASTER: the tab bar; Classic: into GFX Options (3rd item) or SFX Options (4th item)
                let modern = game.settings.view.modern_menu();
                if modern {
                    game.pause_goto(match screen {
                        Screen::PauseHud | Screen::HudEdit => 5,
                        Screen::PauseGfx => 1,
                        Screen::PauseSfx => 2,
                        Screen::PauseControls => 3,
                        Screen::PauseCam => 4,
                        _ => 0,
                    });
                }
                let downs = if modern { 0 } else { match screen {
                    Screen::PauseGfx => 2,
                    Screen::PauseSfx => 3,
                    // the modern menu has Controls between Sound and HUD
                    Screen::PauseHud => 4 + 2 * game.settings.view.modern_menu() as usize,
                    Screen::PauseControls => 4,
                    Screen::PauseCam => 5,
                    _ => 0,
                } };
                for _ in 0..downs {
                    game.key(KeyCode::ArrowDown);
                }
                if downs > 0 {
                    game.key(KeyCode::Enter);
                }
                // REMASTER (#542): the HUD tab's Edit layout row
                if screen == Screen::HudEdit {
                    game.hud_edit_open();
                    if let Some(e) = a.hud_edit {
                        game.hud_edit_select(e);
                    }
                }
            }
            println!("screen after {t:.0} s: {:?}", game.screen);
            // #7 phase 5b: Enter on the results goes back to the room
            if a.multi_race && game.screen == Screen::Results {
                for _ in 0..30 {
                    game.update(dt, &keys);
                    std::thread::sleep(Duration::from_millis(16));
                }
                // #412: a recorded race asks "Save the recorded race?": yes, the offered name, then the download
                if game.saving_requester() {
                    println!("the recorded race is offered");
                    game.key(KeyCode::Enter);
                    game.key(KeyCode::Enter);
                    for _ in 0..300 {
                        game.update(dt, &keys);
                        std::thread::sleep(Duration::from_millis(16));
                    }
                }
                // #709: Esc asks "Leave the room?" first: `stay` answers Stay (Esc) and asks again for the shot, `leave` answers Yes
                if let Some(leave) = a.multi_results_esc {
                    game.key(KeyCode::Escape);
                    println!("results: Esc, the leave question is up {}", game.leave_asking());
                    if leave {
                        game.key(KeyCode::ArrowLeft);
                        game.key(KeyCode::Enter);
                    } else {
                        game.key(KeyCode::Escape);
                        println!("results: stayed, screen {:?}, question up {}", game.screen, game.leave_asking());
                        game.key(KeyCode::Escape);
                    }
                } else {
                    game.key(KeyCode::Enter);
                }
                for _ in 0..120 {
                    game.update(dt, &keys);
                    game.prepare(&mut gpu);
                    std::thread::sleep(Duration::from_millis(16));
                }
                println!("after the results: screen {:?}, in the room {}, question up {}", game.screen, game.in_room(), game.leave_asking());
            }
            if let Some(f) = &a.save_ghost {
                game.export_ghost(f)?;
                println!("wrote {}", f.display());
            }
            if let Some(f) = &a.save_demo {
                game.export_demo(f)?;
                println!("wrote {}", f.display());
            }
            if let Some(f) = &a.save_replay {
                game.export_recording(f)?;
                println!("wrote {}", f.display());
            }
        }
        // REMASTER Lap Analysis (#429): the `--compare` pair, else the Ghost screen's first recording
        Screen::Analysis => {
            let pair = a.compare.clone().map(|[x, y]| {
                let want = |i: usize| front::Want { slot: None, car: a.compare_car[i].clone(), lap: a.compare_lap[i] };
                [(x, want(0)), (y, want(1))]
            });
            game.preview_analysis(pair, a.analysis_overlay.as_deref())?;
            game.go(Screen::Analysis);
            if let Some(f) = a.analysis_drop.clone() {
                game.ana_dropped(f);
            }
        }
        s => {
            game.go(s);
            // #210: the idle timer runs for S seconds, then the demo (if it started) loads and plays a little
            if let Some(secs) = a.idle {
                game.attract_idle = true;
                let mut t = 0.0;
                while t < secs && game.screen == s {
                    game.update(dt, &HashSet::new());
                    t += dt;
                }
                // the main menu slides out before the demo's loading screen
                while game.leaving() {
                    game.update(dt, &HashSet::new());
                }
                while game.screen == Screen::Loading {
                    game.update(dt, &HashSet::new());
                    game.prepare(&mut gpu);
                    load_frame(&game, &gpu, a.size);
                    std::thread::sleep(Duration::from_millis(2));
                }
                if game.screen == Screen::Race {
                    game.prepare(&mut gpu);
                    for _ in 0..a.sim_seconds.mul_add(60.0, 0.0) as usize {
                        game.update(dt, &HashSet::new());
                    }
                }
                println!("idle {secs} s: screen {:?}, demo {}", game.screen, game.attract);
            }
        }
    }
    if let Some(state) = &a.multi_state {
        game.preview_multi(state)?;
    }
    if a.walk {
        return menu_walk(&mut game, &mut gpu, a);
    }
    if a.film {
        return film(&mut game, &mut gpu, a, path);
    }
    if a.prefetch {
        game.update(1.0 / 60.0, &Default::default()); // starts the menu scene's build, as the window's first frame does
    }
    // (`--multi-race` pressed them on the Multi page already)
    if a.leave_time.is_none() && !a.multi_race {
        for k in &a.keys {
            k.press(&mut game);
        }
    }
    if let Some(t) = &a.type_text {
        game.type_text(t);
    }
    if a.keep_display {
        game.preview_keep_display();
    }
    if a.confirm_exit {
        game.key(KeyCode::Escape);
    }
    game.crash_notice = a.crash_notice;
    // the Record race requester over the race: `ask` = the question, any other text = the name being typed
    if let Some(n) = &a.save_requester {
        game.preview_demo_save((n != "ask").then_some(n.as_str()));
    }
    // #7: a network race goes on behind the pause menu (`--menu-time` of it, in real time)
    let net_clock = |g: &Game| g.race.as_ref().filter(|_| g.net.is_some()).map(|r| r.sess.race.clock_ms / 1000.0);
    let before = net_clock(&game);
    for _ in 0..(a.menu_time / dt) as usize {
        // (the loading screen would start its load, and the shot would show the race or a timing-dependent frame)
        if !matches!(game.screen, Screen::Race | Screen::Loading) {
            game.update(dt, &keys); // let highlight animations settle
            if game.net.is_some() || game.multi_probing() {
                std::thread::sleep(Duration::from_secs_f32(dt));
            }
        }
    }
    if let (Some(b), Some(n)) = (before, net_clock(&game)) {
        println!("network race clock: {b:.2} s -> {n:.2} s on {:?}", game.screen);
    }
    // a Classic screen sliding out: the keys come after the settle, then the slide runs for S seconds
    if let Some(secs) = a.leave_time {
        for k in &a.keys {
            k.press(&mut game);
        }
        for _ in 0..(secs / dt).round() as usize {
            if !matches!(game.screen, Screen::Race | Screen::Loading) {
                game.update(dt, &keys);
                // a connection (the Multi page's, #7) or a status round (#621) needs the real time to answer
                if game.net.is_some() || game.multi_probing() {
                    std::thread::sleep(Duration::from_secs_f32(dt));
                }
            }
        }
    }
    if let Some(spec) = &a.hud_mouse {
        game.hud_edit_mouse_shot(spec, dt)?;
    }
    if let Some(v) = a.pause_hold {
        game.pause_hold.v = v;
    }
    game.load_preview = a.load_progress;
    game.car_reveal = a.car_reveal;
    // the water and wind at the sim time, not the wall clock: the shot repeats byte for byte
    gpu.pin_clock(Some(a.sim_seconds));
    game.prepare(&mut gpu);
    // design choice (09-remaster 9.1 rule 2): the old mode as F9 leaves it, faded over this one
    let old = a.mode_dissolve.map(|p| {
        let mode = game.settings.view.mode;
        game.settings.view.mode = mode.toggle();
        game.prepare(&mut gpu);
        let snap = gpu.snapshot_target(w, h);
        let depth = gpu.depth_view(w, h);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        game.render(&gpu, &mut enc, &snap.view, &depth, (w, h));
        gpu.queue.submit([enc.finish()]);
        game.settings.view.mode = mode;
        game.prepare(&mut gpu);
        (snap, p)
    });
    ui_check(&game, (w, h));
    let px = gpu.offscreen(w, h, |g, enc, target, depth| {
        game.render(g, enc, target, depth, (w, h));
        if let Some((snap, p)) = &old {
            g.draw_dissolve(enc, target, snap, dissolve_alpha(*p));
        }
    });
    png::write(path, w, h, &px).map_err(|e| e.to_string())?;
    println!("wrote {}", path.display());
    if a.bench > 0 {
        // #444 phase 7 stage B: `--bench-live` times the window's frame: the per-frame work (`prepare`: the sky's steps, the
        // probes' rebakes on their worker) as well as the render, with the shot's wait-for-everything switched off
        if a.bench_live {
            gpu.wait_local_light(false);
        }
        // wall time per frame incl. the read-back (equal in every run: compare differences)
        let mut ms: Vec<f64> = (0..a.bench)
            .map(|_| {
                if a.bench_move && game.screen == Screen::Race {
                    game.update(dt, &keys);
                }
                ui_check(&game, (w, h));
                let t = Instant::now();
                if a.bench_live {
                    game.prepare(&mut gpu);
                }
                gpu.offscreen(w, h, |g, enc, target, depth| game.render(g, enc, target, depth, (w, h)));
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        ms.sort_by(f64::total_cmp);
        let mean = ms.iter().sum::<f64>() / ms.len() as f64;
        println!("bench {} frames at {w}x{h}: mean {mean:.2} ms, median {:.2} ms, p95 {:.2} ms, worst {:.2} ms", ms.len(), ms[ms.len() / 2], ms[ms.len() * 95 / 100], ms[ms.len() - 1]);
    }
    Ok(())
}

/// One frame of the window's loop: `update`, `prepare`, an offscreen render; the three costs in ms.
fn walk_frame(game: &mut Game, gpu: &mut Gpu, size: (u32, u32)) -> [f64; 3] {
    let t = Instant::now();
    game.update(1.0 / 60.0, &HashSet::new());
    let u = t.elapsed();
    game.prepare(gpu);
    let p = t.elapsed();
    gpu.offscreen(size.0, size.1, |g, enc, target, depth| game.render(g, enc, target, depth, size));
    let r = t.elapsed();
    ui_check(game, size);
    // the window's 60 fps pace
    if let Some(rest) = Duration::from_micros(16_667).checked_sub(r) {
        std::thread::sleep(rest);
    }
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    [ms(u), ms(p - u), ms(r - p)]
}

/// What one key of the walk cost: the handler, the longest frame after it until the next key, the frames until the
/// screen's scene was up.
struct WalkStep {
    label: String,
    before: Screen,
    handler: f64,
    worst: [f64; 3],
    frames: usize,
    up: Option<usize>,
}

impl WalkStep {
    fn print(&self, game: &Game) {
        let up = self.up.map_or("never".to_owned(), |n| n.to_string());
        let [u, p, r] = self.worst;
        println!(
            "{:<10} {:?} -> {:?}: handler {:.0} ms, longest frame {:.0} ms (update {u:.0} / prepare {p:.0} / render {r:.0}) over {} frames, scene up after {up} frames",
            self.label,
            self.before,
            game.screen,
            self.handler,
            u + p + r,
            self.frames
        );
    }
}

/// `--menu-walk SCREEN --keys ...` (#571): the menus on the window's path (the menu scene and the menu drive built on
/// their workers, the scene uploaded a slice a frame), in real time at 60 fps, one offscreen frame each. A key is
/// pressed between two frames, `wait:S` runs S seconds of frames, `f9` is the graphics-mode key. Prints the first
/// frame (the one-off builds), every frame over the limit with its parts, then per key what the freeze was. Not a
/// shot: real time, background workers.
fn menu_walk(game: &mut Game, gpu: &mut Gpu, a: &Args) -> Result<(), String> {
    let size = a.size;
    // #575 the window's path: the local light's cache read and bake run on a worker (the shots wait for them)
    gpu.wait_local_light(false);
    let first = walk_frame(game, gpu, size);
    println!("first frame: {:.0} ms (update {:.0} / prepare {:.0} / render {:.0})", first.iter().sum::<f64>(), first[0], first[1], first[2]);
    let mut step = WalkStep { label: "start".into(), before: game.screen, handler: 0.0, worst: first, frames: 1, up: game.menu_scene_up().then_some(0) };
    let mut longest = 0.0f64;
    let mut worst_label = String::new();
    // the stall of a key's handler or a frame; the first frame is reported on its own line
    let mut note = |label: &str, ms: f64| {
        if ms > longest {
            (longest, worst_label) = (ms, label.to_owned());
        }
    };
    // a frame over the limit (33 ms without `--max-frame-ms`) gets its own line: which part of it was long
    let slow = a.max_frame_ms.unwrap_or(33.0);
    let frame = |game: &mut Game, gpu: &mut Gpu, step: &mut WalkStep, note: &mut dyn FnMut(&str, f64)| {
        let f = walk_frame(game, gpu, size);
        step.frames += 1;
        if f.iter().sum::<f64>() > slow {
            println!("  frame {} after {}: {:.0} ms (update {:.0} / prepare {:.0} / render {:.0})", step.frames, step.label, f.iter().sum::<f64>(), f[0], f[1], f[2]);
        }
        if f.iter().sum::<f64>() > step.worst.iter().sum::<f64>() {
            step.worst = f;
        }
        note(&step.label, f.iter().sum());
        if step.up.is_none() && game.menu_scene_up() {
            step.up = Some(step.frames);
        }
    };
    for k in &a.keys {
        match k {
            ShotKey::Wait(s) => {
                for _ in 0..(s * 60.0) as usize {
                    frame(game, gpu, &mut step, &mut note);
                }
            }
            k => {
                // the previous key's step ends here (one frame at least, so the key has shown)
                if step.frames == 0 {
                    frame(game, gpu, &mut step, &mut note);
                }
                if step.frames > 1 || step.label != "start" {
                    step.print(game);
                }
                let label = match k {
                    ShotKey::Key(c) => format!("{c:?}"),
                    ShotKey::Mode => "F9".to_owned(),
                    _ => "input".to_owned(),
                };
                let before = game.screen;
                let t = Instant::now();
                k.press(game);
                let handler = t.elapsed().as_secs_f64() * 1000.0;
                note(&label, handler);
                step = WalkStep { label, before, handler, worst: [0.0; 3], frames: 0, up: None };
                if game.menu_scene_up() {
                    step.up = Some(0);
                }
            }
        }
    }
    if step.frames == 0 {
        frame(game, gpu, &mut step, &mut note);
    }
    step.print(game);
    println!("longest stall {longest:.0} ms ({worst_label})");
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        if let Some(l) = status.lines().find(|l| l.starts_with("VmHWM")) {
            println!("peak memory: {}", l.trim_start_matches("VmHWM:").trim());
        }
    }
    match a.max_frame_ms {
        Some(m) if longest > m => Err(format!("a stall of {longest:.0} ms ({worst_label}) is over --max-frame-ms {m}")),
        _ => Ok(()),
    }
}

/// `--film` frames per second (the window's 60 fps pace, the game's 1/60 s step).
const FILM_FPS: u32 = 60;
/// `--film`'s sound: 44.1 kHz stereo, `FILM_RATE / FILM_FPS` samples a frame (735, exact).
const FILM_RATE: usize = 44100;

/// `--film SCREEN OUT` (#614): the game's own frames (menus, HUD) and its sound, written to a video. The shot's start
/// (its flags, the screen, a `--replay`, `--sim-seconds` into it), then the `--keys`: `wait:S` films S seconds, a key is
/// pressed between two frames as the window presses it (held for one frame, so the race's camera keys work too), `f9`
/// flips Classic / Remaster with the snapshot dissolve. A replay films on to its end after the keys (`--film-seconds`
/// cuts it short). Fixed 1/60 s steps, the workers waited for as in a shot, the render clock pinned to the film's time,
/// the sound mixed offline (the music waits for its decoder): a second run writes the same file. Not for a film that
/// loads a race from the menus (the load runs on its worker, in real time).
struct Film {
    size: (u32, u32),
    /// the render clock of the first frame (`--sim-seconds`)
    t0: f32,
    /// `--film-seconds` in frames
    max: usize,
    /// frames drawn
    n: usize,
    /// the keys down for the next frame's update (a pressed key, one frame)
    held: HashSet<KeyCode>,
    /// the F9 dissolve: the old mode's picture and the frame it was taken before
    dissolve: Option<(motorview::render::Snapshot, usize)>,
    /// the frame drawn and not yet read back, and its number (one in flight: the GPU draws while the game steps)
    pending: Option<(motorview::render::Readback, usize)>,
    sink: Option<motorview::cine_render::Sink>,
    sound: audio::GameAudio,
    mixer: Arc<std::sync::Mutex<motor_audio::Mixer>>,
    pcm: Vec<i16>,
    buf: Vec<f32>,
}

impl Film {
    /// One frame: the window's order (update, sound, prepare, render), the sound's share of it mixed. False when the
    /// film is over: `--film-seconds` reached, or a watched replay ended in this step (nothing drawn: an .mhr went back
    /// to the menu, a demo paused at its end).
    fn frame(&mut self, game: &mut Game, gpu: &mut Gpu) -> Result<bool, String> {
        const DT: f32 = 1.0 / FILM_FPS as f32;
        if self.n >= self.max {
            return Ok(false);
        }
        let watching = game.race.as_ref().is_some_and(|r| r.watch_running());
        game.update(DT, &self.held);
        self.held.clear();
        if watching && !game.race.as_ref().is_some_and(|r| r.watch_running()) {
            return Ok(false);
        }
        self.sound.sync(game, DT);
        // the film's mix is the sound output (the Sound page shows no "No output device")
        game.sound_silent = false;
        self.mixer.lock().map_err(|e| e.to_string())?.render(&mut self.buf, 2);
        self.pcm.extend(self.buf.iter().map(|&s| motor_audio::wav::to_pcm16(s)));
        self.n += 1;
        // the water, the wind and the clouds at the film's time, not the wall clock
        gpu.pin_clock(Some(self.t0 + self.n as f32 * DT));
        game.prepare(gpu);
        let size = self.size;
        ui_check(game, size);
        // design choice (09-remaster 9.1 rule 2): the window's F9 dissolve, timed in frames
        let fade = self.dissolve.as_ref().and_then(|(snap, at)| {
            let p = (self.n - at) as f32 / (DISSOLVE_SECS * FILM_FPS as f32);
            (p < 1.0).then(|| (snap, dissolve_alpha(p)))
        });
        let rb = gpu.offscreen_submit(size.0, size.1, |g, enc, target, depth| {
            game.render(g, enc, target, depth, size);
            if let Some((snap, alpha)) = fade {
                g.draw_dissolve(enc, target, snap, alpha);
            }
        });
        if fade.is_none() {
            self.dissolve = None;
        }
        if let Some(p) = self.pending.replace((rb, self.n - 1)) {
            self.write(gpu, p)?;
        }
        if self.n.is_multiple_of(10 * FILM_FPS as usize) {
            println!("film: {} s, {:?}", self.n / FILM_FPS as usize, game.screen);
        }
        Ok(true)
    }

    /// A drawn frame read back into the video.
    fn write(&mut self, gpu: &Gpu, (rb, n): (motorview::render::Readback, usize)) -> Result<(), String> {
        let px = gpu.read(rb);
        self.sink.as_mut().ok_or("film: the video is closed")?.write(n, self.size, &px)
    }

    /// One `--keys` entry, as the window takes it.
    fn press(&mut self, k: &ShotKey, game: &mut Game, gpu: &mut Gpu) -> Result<bool, String> {
        match k {
            ShotKey::Wait(s) => {
                for _ in 0..(s * FILM_FPS as f32).round() as usize {
                    if !self.frame(game, gpu)? {
                        return Ok(false);
                    }
                }
            }
            // the window's F9 with Dissolve (`App::capture_dissolve`): the old mode's frame first
            ShotKey::Mode => {
                if game.is_render_mode_key(KeyCode::F9) {
                    let (w, h) = self.size;
                    game.prepare(gpu);
                    let snap = gpu.snapshot_target(w, h);
                    let depth = gpu.depth_view(w, h);
                    let mut enc = gpu.device.create_command_encoder(&Default::default());
                    game.render(gpu, &mut enc, &snap.view, &depth, (w, h));
                    gpu.queue.submit([enc.finish()]);
                    self.dissolve = Some((snap, self.n));
                    game.toggle_render_mode();
                }
            }
            // down for the next update too (the race's controls: cameras), as a key press in the window is
            ShotKey::Key(c) => {
                self.held.insert(*c);
                k.press(game);
            }
            k => k.press(game),
        }
        Ok(true)
    }
}

fn film(game: &mut Game, gpu: &mut Gpu, a: &Args, out: &Path) -> Result<(), String> {
    // the clouds move with the film's clock (a shot holds them at --sim-seconds)
    game.settings.view.remaster.sky_time = a.sky_time;
    game.filming = true;
    let audio = motor_audio::Audio::silent();
    let mixer = audio.mixer.clone();
    // #490: the music waits for its decoder thread, so the file is the same every run
    audio.with(|m| m.offline = true);
    let mut sound = audio::GameAudio::new(&a.root, audio, None);
    sound.no_music = !a.film_music;
    let sink = motorview::cine_render::Sink::open(out, a.size, FILM_FPS, a.film_codec, true)?;
    let mut f = Film { size: a.size, t0: a.sim_seconds, max: a.film_seconds.map_or(usize::MAX, |s| (s * FILM_FPS as f32).round() as usize), n: 0, held: HashSet::new(), dissolve: None, pending: None, sink: Some(sink), sound, mixer, pcm: Vec::new(), buf: vec![0.0; 2 * FILM_RATE / FILM_FPS as usize] };
    // the first frame shows the start screen, before any key
    let mut on = f.frame(game, gpu)?;
    for k in &a.keys {
        if !on {
            println!("film: over before the last keys (the replay's end or --film-seconds)");
            break;
        }
        on = f.press(k, game, gpu)?;
    }
    // a replay plays to its end
    while on && game.race.as_ref().is_some_and(|r| r.watch_running()) {
        on = f.frame(game, gpu)?;
    }
    if let Some(p) = f.pending.take() {
        f.write(gpu, p)?;
    }
    let secs = f.n as f32 / FILM_FPS as f32;
    f.sink.take().ok_or("film: the video is closed")?.finish(Some(&f.pcm))?;
    println!("wrote {}: {} frames ({secs:.2} s) at {}x{}, {} fps, ends on {:?}", out.display(), f.n, a.size.0, a.size.1, FILM_FPS, game.screen);
    Ok(())
}

/// REMASTER: the modern HUD fonts (9.21) at a few sizes, styles and the fallback, drawn
/// through the sharp HUD batch on the 480-tall HUD canvas.
fn font_specimen(a: &Args, path: &Path) -> Result<(), String> {
    use motorview::ui::{Assets, Batch, Canvas, FontStyle};
    use motorview::ui_font::HudFont;
    let assets = Assets::font_only(&a.root);
    let inst = instance();
    let adapter = pollster::block_on(inst.request_adapter(&Default::default())).map_err(|e| format!("no GPU adapter: {e}"))?;
    let (dev, queue) = pollster::block_on(device(&adapter, false))?;
    let mut gpu = Gpu::new(&adapter, dev, queue, wgpu::TextureFormat::Rgba8Unorm);
    gpu.load_ui(&assets.atlas);
    let (w, h) = a.size;
    let canvas = Canvas::hud((w, h));
    let mut b = Batch::sharp(&assets, canvas);
    b.rect(0.0, 0.0, canvas.w, 240.0, [0.25, 0.3, 0.35, 1.0]);
    let yellow = [1.0, 0.86, 0.2, 1.0];
    let white = [1.0; 4];
    let mut y = 8.0;
    for (font, name) in [(HudFont::Clock, "Audiowide"), (HudFont::Speed, "Teko Bold"), (HudFont::Caption, "Rajdhani Medium")] {
        let st = FontStyle::new(14.0, white);
        let x = 8.0 + b.font_text(font, name, 8.0, y, &st) + 12.0;
        b.font_text(font, "ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz 0123456789 :/-+.%»", x, y, &st);
        y += 24.0;
    }
    for size in [6.0, 9.0, 24.0] {
        let x = 8.0 + b.font_text(HudFont::Caption, "TOTAL TIME", 8.0, y, &FontStyle::new(size, yellow).outline([0.0; 3], size * 0.08)) + 12.0;
        b.font_text(HudFont::Clock, "01:23.45  LAP 2/3  POS 4/8", x, y, &FontStyle::new(size, white).outline([0.0; 3], size * 0.08));
        y += size * 1.6 + 6.0;
    }
    // the speed cluster: Teko with the 12° synthetic italic, over the light and the dark half
    for (x0, y0) in [(8.0, 168.0), (8.0, 300.0)] {
        let st = FontStyle::new(60.0, white).skew(12.0).outline([0.0; 3], 2.0);
        let adv = b.font_text(HudFont::Speed, "287", x0, y0, &st);
        b.font_text(HudFont::Caption, "KM/H", x0 + adv + 6.0, y0 + 44.0, &FontStyle::new(16.0, yellow));
        b.font_text(HudFont::Clock, "5", x0 + adv + 90.0, y0, &FontStyle::new(60.0, yellow).outline([0.0; 3], 2.0));
        b.font_text(HudFont::Caption, "GEAR", x0 + adv + 140.0, y0 + 44.0, &FontStyle::new(16.0, yellow));
    }
    b.font_text(HudFont::Clock, "»", 420.0, 300.0, &FontStyle::new(60.0, [0.2, 1.0, 0.1, 1.0]).outline([0.0; 3], 2.0));
    // the bitmap fields beside them: myfont through the 9.12 path
    b.text("myfont: TOTAL TIME 01:23.45", 8.0, 400.0, 2.0, white);
    // FONT1.FNT (the original front end's font) at 1x and 2x, in the menu palette's orange and white
    b.fnt_text("FONT1.FNT: Name: NeoCity  Best laptime: 1:23,45", 8.0, 432.0, 1.0, [1.0, 100.0 / 255.0, 0.0, 1.0]);
    b.fnt_text("FONT1.FNT: Mode: Quick race  Laps: 3", 8.0, 454.0, 2.0, white);
    let px = gpu.offscreen(w, h, |g, enc, target, _| g.draw_ui(enc, target, (w, h), canvas, &b.verts, Some([0.0, 0.0, 0.0]), Some(assets.sdf())));
    png::write(path, w, h, &px).map_err(|e| e.to_string())?;
    println!("wrote {}", path.display());
    Ok(())
}

/// #784 the Discord poster's art pack: a headless game in REMASTER graphics with the modern menu and the default
/// settings (as `--shot`), its garage scene drawn per car (`Game::write_card_art`, menu_modern/card_art.rs).
fn card_art(a: &Args, dir: &Path) -> Result<(), String> {
    let mut game = Game::new(a.root.clone());
    game.garage_wait = true;
    game.settings.view.mode = RenderMode::Remaster;
    game.settings.view.remaster.modern_menu = true;
    let inst = instance();
    let adapter = pollster::block_on(inst.request_adapter(&Default::default())).map_err(|e| format!("no GPU adapter: {e}"))?;
    let (dev, queue) = pollster::block_on(device(&adapter, false))?;
    let mut gpu = Gpu::new(&adapter, dev, queue, wgpu::TextureFormat::Rgba8Unorm);
    gpu.load_ui(&game.assets.atlas);
    game.write_card_art(&mut gpu, dir)
}

/// REMASTER: the glass rev meter at fill 0.18 / 0.55 / 1.0 over the Blender preview's
/// background (RevMeter_750_preview.png has 0.18 / 0.75 / 1.0), plus a row at HUD size.
fn rev_meter_sheet(a: &Args, path: &Path) -> Result<(), String> {
    use motorview::revmeter;
    use motorview::ui::{Assets, Batch, Canvas};
    let assets = Assets::font_only(&a.root);
    let inst = instance();
    let adapter = pollster::block_on(inst.request_adapter(&Default::default())).map_err(|e| format!("no GPU adapter: {e}"))?;
    let (dev, queue) = pollster::block_on(device(&adapter, false))?;
    let mut gpu = Gpu::new(&adapter, dev, queue, wgpu::TextureFormat::Rgba8Unorm);
    gpu.load_ui(&assets.atlas);
    let (w, h) = a.size;
    let canvas = Canvas::hud((w, h));
    let mut b = Batch::sharp(&assets, canvas);
    let tune = a.rev_meter.unwrap_or_default();
    b.rect(0.0, 0.0, canvas.w, canvas.h, [0.13, 0.135, 0.145, 1.0]);
    // the big ones: 3 x the HUD size, drawn at 100 % then scaled like `hud::place`
    let k = 3.0;
    let (mw, mh) = revmeter::size();
    for (i, frac) in [0.18, 0.55, 1.0].into_iter().enumerate() {
        let start = b.verts.len();
        let (x, y) = (12.0, 8.0 + i as f32 * (mh * k + 10.0));
        b.rev_meter(0.0, 0.0, frac, &tune);
        for v in &mut b.verts[start..] {
            v.pos = [x + v.pos[0] * k, y + v.pos[1] * k];
        }
        b.rect(x + mw * k + 16.0, y, 1.0, mh * k, [0.3, 0.3, 0.3, 1.0]);
    }
    // HUD size (100 %) over a light and a dark ground
    let x0 = 12.0 + mw * k + 40.0;
    b.rect(x0 - 6.0, 8.0, mw + 12.0, mh * 3.0 + 30.0, [0.55, 0.6, 0.7, 1.0]);
    for (i, frac) in [0.18, 0.55, 1.0].into_iter().enumerate() {
        b.rev_meter(x0, 12.0 + i as f32 * (mh + 8.0), frac, &tune);
        b.rev_meter(x0, 200.0 + i as f32 * (mh + 8.0), frac, &tune);
    }
    let px = gpu.offscreen(w, h, |g, enc, target, _| g.draw_ui(enc, target, (w, h), canvas, &b.verts, Some([0.0, 0.0, 0.0]), Some(assets.sdf())));
    png::write(path, w, h, &px).map_err(|e| e.to_string())?;
    println!("wrote {}", path.display());
    Ok(())
}

/// #637: the frame times of one race (frames drawn on the race screen), logged once when the race is left.
#[derive(Default)]
struct FrameStats {
    ms: Vec<f32>,
}

impl FrameStats {
    /// One redraw: `racing` is the race screen with the clock running; leaving the race writes the summary.
    fn tick(&mut self, racing: bool, in_race: bool, dt_ms: f32) {
        if racing {
            // bounded: a long race keeps its first hour at 60 fps, the summary says it covers the start
            if self.ms.len() < 216_000 {
                self.ms.push(dt_ms);
            }
        } else if !in_race {
            self.flush();
        }
    }

    fn flush(&mut self) {
        if self.ms.len() < 60 {
            self.ms.clear();
            return;
        }
        let mut v = std::mem::take(&mut self.ms);
        let n = v.len();
        let mean = v.iter().sum::<f32>() / n as f32;
        let over = |t: f32| v.iter().filter(|&&m| m > t).count();
        let (o33, o50) = (over(33.4), over(50.0));
        v.sort_by(f32::total_cmp);
        let at = |q: usize| v[(n * q / 100).min(n - 1)];
        log::info!(target: "render", "race frames: {n}, mean {mean:.1} ms, median {:.1}, p95 {:.1}, p99 {:.1}, worst {:.1}; over 33 ms {o33}, over 50 ms {o50}", at(50), at(95), at(99), v[n - 1]);
    }
}

struct App {
    game: Game,
    frames: FrameStats,
    sound: audio::GameAudio,
    window: Option<Arc<Window>>,
    surface: Option<wgpu::Surface<'static>>,
    config: Option<wgpu::SurfaceConfiguration>,
    gpu: Option<Gpu>,
    depth: Option<wgpu::TextureView>,
    keys: HashSet<KeyCode>,
    /// accumulated touchpad wheel pixels
    wheel: f32,
    /// REMASTER ray tracing (#625): may the device be asked for it (settings.cfg `RayTracing`, not `--no-rt`)
    rt: bool,
    last: Instant,
    /// design choice: the old mode's last frame and when the F9 dissolve started
    dissolve: Option<(motorview::render::Snapshot, Instant)>,
    /// when the next frame is due (frame limit)
    next_frame: Instant,
    /// connected screens, in `Game::monitors` order
    monitors: Vec<MonitorHandle>,
    /// display settings the window currently has
    applied: Option<Display>,
    /// Wayland session: no exclusive fullscreen, windows can't place themselves
    wayland: bool,
    /// F12 pressed: save the next frame
    screenshot: bool,
    /// the system mouse arrow is shown (`Game::os_pointer`)
    cursor_shown: bool,
    /// the pointer's shape (`Game::cursor_icon`)
    cursor_icon: winit::window::CursorIcon,
    /// Lap Analysis's BROWSE FILES (#429): the file dialog runs on its own thread (the frames go on); its answer comes here
    dialog: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    /// the dialog took the window out of exclusive fullscreen: `apply_display` puts it back when the dialog closes
    dialog_unfullscreened: bool,
    /// #707: the system clipboard for the text fields, made on first use (kept: on X11 the copied text lives in
    /// this process)
    clipboard: Option<arboard::Clipboard>,
}

impl App {
    /// #707: the clipboard keys of the text field being typed into: Ctrl+C / Ctrl+Insert copy, Ctrl+X / Shift+Delete cut,
    /// Ctrl+V / Shift+Insert paste. Whether `code` was one (it then goes no further).
    fn clipboard_key(&mut self, code: KeyCode) -> bool {
        let (ctrl, shift) = (self.game.ctrl, self.game.shift);
        let copy = ctrl && matches!(code, KeyCode::KeyC | KeyCode::Insert);
        let cut = (ctrl && code == KeyCode::KeyX) || (shift && !ctrl && code == KeyCode::Delete);
        let paste = (ctrl && code == KeyCode::KeyV) || (shift && !ctrl && code == KeyCode::Insert);
        if !(copy || cut || paste) {
            return false;
        }
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().map_err(|e| log::warn!(target: "input", "clipboard: {e}")).ok();
        }
        let Some(cb) = &mut self.clipboard else { return true };
        if paste {
            match cb.get_text() {
                Ok(t) => self.game.edit_paste(&t),
                Err(e) => log::info!(target: "input", "clipboard: {e}"),
            }
        } else if let Some(t) = self.game.edit_copy(cut) {
            if let Err(e) = cb.set_text(t) {
                log::warn!(target: "input", "clipboard: {e}");
            }
        }
        true
    }

    /// REMASTER Lap Analysis (#429): the system's file dialog for a ghost, race replay or demo, over the window. It runs on a
    /// thread so the game keeps drawing (and a Linux portal dialog never blocks the event loop); exclusive fullscreen
    /// would hide it, so the window goes borderless meanwhile.
    fn open_file_dialog(&mut self) {
        let Some(w) = self.window.clone() else { return self.game.ana_dialog_done(None) };
        if matches!(w.fullscreen(), Some(Fullscreen::Exclusive(_))) {
            w.set_fullscreen(Some(Fullscreen::Borderless(w.current_monitor())));
            self.dialog_unfullscreened = true;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let p = rfd::FileDialog::new()
                .set_title("Choose a lap to compare")
                .add_filter("Motorhead laps (.ghl .mhr .MDE)", &["ghl", "GHL", "mhr", "MHR", "mde", "MDE"])
                .set_parent(&*w)
                .pick_file();
            let _ = tx.send(p);
        });
        self.dialog = Some(rx);
    }

    /// The file dialog answered (or its thread ended): the window goes back to its mode and the lap loads.
    fn poll_file_dialog(&mut self) {
        let Some(rx) = &self.dialog else { return };
        let p = match rx.try_recv() {
            Ok(p) => p,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        };
        self.dialog = None;
        if std::mem::take(&mut self.dialog_unfullscreened) {
            self.applied = None;
            self.apply_display();
        }
        self.game.ana_dialog_done(p);
    }

    /// Bring the window and surface in line with the graphic options: screen, window or
    /// fullscreen at the chosen resolution, vsync.
    fn apply_display(&mut self) {
        let d = self.game.settings.display;
        if self.applied == Some(d) {
            return;
        }
        let Some(w) = self.window.clone() else { return };
        // only vsync changed: reconfigure the surface, leave the window (fullscreen mode, size, place) alone
        if self.applied.is_some_and(|a| Display { vsync: d.vsync, ..a } == d) {
            if let (Some(s), Some(c), Some(g)) = (&self.surface, &mut self.config, &self.gpu) {
                c.present_mode = present_mode(d.vsync);
                s.configure(&g.device, c);
            }
            log::info!(target: "render", "display: vsync {}", if d.vsync { "on" } else { "off" });
            self.applied = Some(d);
            return;
        }
        let mon = self.monitors.get(self.game.monitor()).cloned().or_else(|| w.current_monitor());
        let size = winit::dpi::PhysicalSize::new(d.size.0, d.size.1);
        let moved = self.applied.is_some_and(|a| a.monitor != d.monitor);
        if d.fullscreen {
            // exclusive mode at the resolution when the screen offers it (fastest refresh),
            // else borderless at the screen's own size. Wayland ignores exclusive mode.
            let mode = if self.wayland {
                None
            } else {
                mon.as_ref().and_then(|m| m.video_modes().filter(|v| v.size() == size).max_by_key(|v| v.refresh_rate_millihertz()))
            };
            // compositors keep a fullscreen window where it is: leave fullscreen to change screen
            if moved && w.fullscreen().is_some() {
                w.set_fullscreen(None);
            }
            w.set_fullscreen(Some(match mode {
                Some(m) => Fullscreen::Exclusive(m),
                None => Fullscreen::Borderless(mon.clone()),
            }));
        } else {
            if moved && self.wayland {
                log::warn!(target: "render", "display: Wayland doesn't let a window move itself to another screen; use fullscreen (or move it with the desktop)");
            }
            w.set_fullscreen(None);
            if let Some(s) = w.request_inner_size(size) {
                self.resize(s.width, s.height);
            }
            // centre on the chosen screen (ignored where windows can't be placed)
            if let Some(m) = &mon {
                let (p, ms) = (m.position(), m.size());
                let x = p.x + (ms.width as i32 - size.width as i32).max(0) / 2;
                let y = p.y + (ms.height as i32 - size.height as i32).max(0) / 2;
                w.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
            }
        }
        let vsync_changed = self.applied.is_none_or(|a| a.vsync != d.vsync);
        if let (true, Some(s), Some(c), Some(g)) = (vsync_changed, &self.surface, &mut self.config, &self.gpu) {
            c.present_mode = present_mode(d.vsync);
            s.configure(&g.device, c);
        }
        let name = self.game.monitors.get(self.game.monitor()).map_or("default screen", |s| s.as_str());
        let mode = if d.fullscreen { "fullscreen" } else { "window" };
        log::info!(target: "render", "display: {name}, {mode} {}x{}, vsync {}", d.size.0, d.size.1, if d.vsync { "on" } else { "off" });
        self.applied = Some(d);
    }

    fn resize(&mut self, w: u32, h: u32) {
        let (Some(s), Some(c), Some(g)) = (&self.surface, &mut self.config, &self.gpu) else { return };
        c.width = w.max(1);
        c.height = h.max(1);
        log::debug!(target: "render", "surface resized to {}x{}", c.width, c.height);
        self.game.view_size = (c.width, c.height);
        self.game.pointer_left();
        s.configure(&g.device, c);
        self.depth = Some(g.depth_view(c.width, c.height));
    }

    /// F9 with the Dissolve option: render the old mode's frame into a snapshot first.
    fn capture_dissolve(&mut self) {
        self.dissolve = None;
        let (Some(gpu), Some(cfg), Some(depth)) = (&mut self.gpu, &self.config, &self.depth) else { return };
        if !self.game.settings.mode_dissolve {
            return;
        }
        self.game.prepare(gpu);
        let snap = gpu.snapshot_target(cfg.width, cfg.height);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        self.game.render(gpu, &mut enc, &snap.view, depth, (cfg.width, cfg.height));
        gpu.queue.submit([enc.finish()]);
        self.dissolve = Some((snap, Instant::now()));
    }

    fn frame(&mut self) {
        let (Some(surface), Some(gpu), Some(cfg)) = (&self.surface, &mut self.gpu, &self.config) else { return };
        self.game.prepare(gpu);
        let Some(depth) = &self.depth else { return };
        let frame = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated => {
                log::debug!(target: "render", "the surface was out of date: configured again");
                surface.configure(&gpu.device, cfg);
                return;
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                log::warn!(target: "render", "the surface was lost: configured again at {}x{}", cfg.width, cfg.height);
                surface.configure(&gpu.device, cfg);
                return;
            }
            _ => return,
        };
        let view = frame.texture.create_view(&Default::default());
        // REMASTER: the screenshot draws this frame again, with the same velocity blur
        let held = self.screenshot.then(|| gpu.motion_history());
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        self.game.render(gpu, &mut enc, &view, depth, (cfg.width, cfg.height));
        // design choice (09-remaster 9.1 rule 2): the F9 dissolve over the finished frame
        if let Some((snap, start)) = &self.dissolve {
            let p = start.elapsed().as_secs_f32() / DISSOLVE_SECS;
            if p < 1.0 && snap.size == (cfg.width, cfg.height) {
                gpu.draw_dissolve(&mut enc, &view, snap, dissolve_alpha(p));
            } else {
                self.dissolve = None;
            }
        }
        gpu.queue.submit([enc.finish()]);
        gpu.queue.present(frame);
        if std::mem::take(&mut self.screenshot) {
            // the frame again, offscreen at the window size (the swapchain can't be read back)
            let (w, h) = (cfg.width, cfg.height);
            if let Some(m) = held {
                gpu.restore_motion_history(m);
            }
            let mut px = gpu.offscreen(w, h, |g, enc, target, depth| self.game.render(g, enc, target, depth, (w, h)));
            save_screenshot(gpu.color_format, w, h, &mut px);
        }
    }
}

impl ApplicationHandler for App {
    /// The event loop is over (window closed or the exit requester): save the statistics.
    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.frames.flush();
        self.game.shutdown();
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        #[cfg(target_os = "linux")]
        {
            use winit::platform::wayland::ActiveEventLoopExtWayland;
            self.wayland = el.is_wayland();
        }
        self.game.set_wayland(self.wayland);
        self.monitors = el.available_monitors().collect();
        self.game.monitors = self.monitors.iter().enumerate().map(|(i, m)| m.name().unwrap_or_else(|| format!("Screen {}", i + 1))).collect();
        let (w, h) = self.game.settings.display.size;
        let window = Arc::new(
            el.create_window(motorview::app_icon::apply(Window::default_attributes()).with_title(format!("Motorhead {}", motor_version::DISPLAY)).with_inner_size(winit::dpi::PhysicalSize::new(w, h)))
                .expect("create window"),
        );
        let inst = instance();
        let surface = inst.create_surface(window.clone()).expect("create surface");
        let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions { compatible_surface: Some(&surface), ..Default::default() }))
            .expect("no GPU adapter");
        let (dev, queue) = pollster::block_on(device(&adapter, self.rt)).unwrap_or_else(|e| motorview::exit_unsupported(&e));
        let size = window.inner_size();
        let mut cfg = surface.get_default_config(&adapter, size.width.max(1), size.height.max(1)).expect("surface config");
        // gamma-space output, like the original
        if let Some(f) = surface.get_capabilities(&adapter).formats.into_iter().find(|f| !f.is_srgb()) {
            cfg.format = f;
        }
        cfg.present_mode = present_mode(self.game.settings.display.vsync);
        // MotionBlur copies each frame into its history texture
        if surface.get_capabilities(&adapter).usages.contains(wgpu::TextureUsages::COPY_SRC) {
            cfg.usage |= wgpu::TextureUsages::COPY_SRC;
        }
        surface.configure(&dev, &cfg);
        let info = adapter.get_info();
        log::info!(target: "render", "gpu: {} ({:?}, vendor {:#06x} device {:#06x}), {:?}, driver {} {}", info.name, info.device_type, info.vendor, info.device, info.backend, info.driver, info.driver_info);
        // (Wayland does not say which screen the window is on: no refresh rate then)
        let refresh = window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map_or(String::new(), |r| format!(", screen {:.2} Hz", r as f64 / 1000.0));
        let offered = surface.get_capabilities(&adapter).present_modes;
        log::info!(target: "render", "surface: {}x{} {:?}, {:?} (driver offers {:?}), window scale {}{refresh}", cfg.width, cfg.height, cfg.format, cfg.present_mode, offered, window.scale_factor());
        // #790: a cap that does not divide the refresh rate shows frames for 2 or 3 refreshes in turn: fast scenery doubles
        let limit = self.game.settings.fps_limit;
        if let Some(hz) = window.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map(|r| r as f64 / 1000.0) {
            if limit != 0 && limit != front::FRAME_SCREEN && ((hz / limit as f64) - (hz / limit as f64).round()).abs() > 0.02 {
                log::warn!(target: "render", "frame limit {limit} does not divide the screen's {hz:.0} Hz: uneven frame times; the Screen frame limit follows the screen");
            }
        }
        // wgpu's own error handler logs a validation error and panics: the panic hook writes the error and the backtrace
        self.game.render_device = info.name;
        let mut gpu = Gpu::new(&adapter, dev, queue, cfg.format);
        log::info!(target: "render", "ray tracing: {}", motorview::rt::state(&adapter, self.rt, gpu.rt_available()));
        front::set_rt_gpu(gpu.rt_available());
        gpu.load_ui(&self.game.assets.atlas);
        self.depth = Some(gpu.depth_view(cfg.width, cfg.height));
        self.gpu = Some(gpu);
        self.game.view_size = (cfg.width, cfg.height);
        self.config = Some(cfg);
        self.surface = Some(surface);
        self.window = Some(window);
        self.apply_display();
        self.last = Instant::now();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        match ev {
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(s) => self.resize(s.width, s.height),
            // push to talk (#569): the key is sent to a game in front only, and let go at once when it is not
            WindowEvent::Focused(f) => {
                // Wayland sends no release for a key held while the focus leaves (Alt+Tab): the next Enter would
                // read as Alt+Enter (#702)
                if !f {
                    self.keys.remove(&KeyCode::AltLeft);
                    self.keys.remove(&KeyCode::AltRight);
                }
                self.game.set_focus(f);
            }
            WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else { return };
                if event.state == ElementState::Released {
                    self.keys.remove(&code);
                    self.game.key_up(code);
                    return;
                }
                // push to talk (#569): the key combination the game sends comes back as key presses
                if self.game.talk_masks(code) {
                    return;
                }
                // Alt+Enter (#702): that Enter reaches neither the game nor `keys`, so its repeats (also after Alt is
                // let go) and the presses X11 / Windows replay with the focus never act as a plain Enter
                if matches!(code, KeyCode::Enter | KeyCode::NumpadEnter) && (is_synthetic || (event.repeat && !self.keys.contains(&code))) {
                    return;
                }
                if self.game.is_fullscreen_key(code, &self.keys) {
                    if !event.repeat {
                        self.game.toggle_fullscreen();
                        self.apply_display();
                    }
                    return;
                }
                let typing = self.game.editing_text();
                if event.repeat && !typing && !matches!(code, KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::ArrowLeft | KeyCode::ArrowRight) {
                    return;
                }
                self.keys.insert(code);
                // #707: Ctrl for the text fields' keys; with Alt it is AltGr (a typed character), not a shortcut. Worked
                // out before the key's text is typed: Ctrl+A / C / V must not also type "a" / "c" / "v"
                self.game.shift = self.keys.contains(&KeyCode::ShiftLeft) || self.keys.contains(&KeyCode::ShiftRight);
                let alt = self.keys.contains(&KeyCode::AltLeft) || self.keys.contains(&KeyCode::AltRight);
                self.game.ctrl = !alt && (self.keys.contains(&KeyCode::ControlLeft) || self.keys.contains(&KeyCode::ControlRight));
                if let Some(t) = &event.text {
                    if typing {
                        if !self.game.ctrl {
                            self.game.type_text(t);
                        }
                    } else {
                        self.game.cheat_text(t);
                    }
                }
                self.game.controls.used_keyboard();
                if self.game.is_screenshot_key(code) {
                    self.screenshot = true;
                } else if self.game.is_render_mode_key(code) {
                    self.capture_dissolve();
                    self.game.toggle_render_mode();
                } else {
                    if !(typing && self.clipboard_key(code)) {
                        self.game.key(code);
                    }
                }
                self.apply_display();
                if self.game.quit {
                    el.exit();
                }
            }
            // the mouse pointer for the demo-play controls (#352)
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(c) = &self.config {
                    self.game.pointer_moved(position.x as f32, position.y as f32, (c.width, c.height));
                }
            }
            WindowEvent::CursorLeft { .. } => self.game.pointer_left(),
            // Lap Analysis (#429): a file dragged onto the window (Windows and X11; winit 0.30 sends none on Wayland)
            WindowEvent::HoveredFile(_) => self.game.ana_hover(true),
            WindowEvent::HoveredFileCancelled => self.game.ana_hover(false),
            WindowEvent::DroppedFile(p) => self.game.ana_dropped(p),
            WindowEvent::MouseInput { state, button, .. } => {
                let i = match button {
                    MouseButton::Left => 0,
                    MouseButton::Right => 1,
                    MouseButton::Middle => 2,
                    _ => return,
                };
                self.game.controls.mouse_button(i, state == ElementState::Pressed);
                if state == ElementState::Pressed {
                    self.game.controls.used_keyboard();
                    self.game.menu_mouse(if i == 0 { KeyCode::Enter } else if i == 1 { KeyCode::Escape } else { return });
                    self.apply_display();
                    if self.game.quit {
                        el.exit();
                    }
                }
            }
            // the wheel steps the menus: up = left / up, down = right / down
            WindowEvent::MouseWheel { delta, .. } => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => {
                        self.wheel += p.y as f32 / 40.0;
                        let n = self.wheel.trunc();
                        self.wheel -= n;
                        n
                    }
                };
                if y != 0.0 {
                    self.game.controls.used_keyboard();
                    self.game.menu_mouse(if y > 0.0 { KeyCode::ArrowLeft } else { KeyCode::ArrowRight });
                }
            }
            WindowEvent::RedrawRequested => {
                let now = Instant::now();
                let raw = (now - self.last).as_secs_f32();
                let dt = raw.min(0.1);
                self.last = now;
                self.frames.tick(self.game.screen == Screen::Race, self.game.screen.in_race(), raw * 1000.0);
                self.game.poll_pads();
                if self.game.quit {
                    el.exit();
                }
                self.poll_file_dialog();
                self.game.update(dt, &self.keys);
                // the FPS counter (#545) takes the frame's real length, not the clamped step
                self.game.perf_frame(raw);
                if self.dialog.is_none() && self.game.ana_take_browse() {
                    self.open_file_dialog();
                }
                self.apply_display(); // the keep-settings countdown may revert
                // the system's mouse arrow shows in the menus only; a race has none (demo play draws its own)
                let shown = self.game.os_pointer();
                if shown != self.cursor_shown {
                    if let Some(w) = &self.window {
                        w.set_cursor_visible(shown);
                    }
                    self.cursor_shown = shown;
                }
                // the layout editor's own pointer shapes (#542 phase 3)
                let icon = self.game.cursor_icon();
                if icon != self.cursor_icon {
                    if let Some(w) = &self.window {
                        w.set_cursor(icon);
                    }
                    self.cursor_icon = icon;
                }
                self.sound.sync(&mut self.game, dt);
                self.frame();
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, ev: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = ev {
            self.game.controls.mouse_motion(delta.0, delta.1);
        }
    }

    /// Frame pacing: redraw now, or wait until the next frame slot of the graphic-options
    /// frame limit (presentation runs without vsync so 120/240 aren't capped at the monitor).
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(w) = &self.window else { return };
        let mut limit = self.game.settings.fps_limit;
        // the screen's own rate (#790): with vsync the present paces the game, without it a sleep limit at the refresh rate
        if limit == front::FRAME_SCREEN {
            limit = if self.game.settings.display.vsync {
                0
            } else {
                w.current_monitor().and_then(|m| m.refresh_rate_millihertz()).map_or(60, |r| (r as f64 / 1000.0).round().max(30.0) as u32)
            };
        }
        if limit == 0 {
            el.set_control_flow(ControlFlow::Poll);
            w.request_redraw();
            return;
        }
        let period = Duration::from_secs_f64(1.0 / limit as f64);
        let now = Instant::now();
        if now >= self.next_frame {
            // keep a steady cadence; after a stall start counting again from now
            self.next_frame = if self.next_frame + period < now { now + period } else { self.next_frame + period };
            w.request_redraw();
        }
        el.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}

/// F12: write `screenshots/MotorheadNNNN.png` (first free number) next to the settings file,
/// on a worker thread. Design choice: PNG under the settings folder; the original writes numbered
/// TGAs (`MenuSnapShot0000.TGA`, file offset 0xbc590) [O], in-race name and folder [U].
fn save_screenshot(format: wgpu::TextureFormat, w: u32, h: u32, px: &mut [u8]) {
    use wgpu::TextureFormat as F;
    match format {
        F::Rgba8Unorm | F::Rgba8UnormSrgb => {}
        F::Bgra8Unorm | F::Bgra8UnormSrgb => px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2)),
        // packed little-endian u32: r bits 0..10, g 10..20, b 20..30, a 30..32
        F::Rgb10a2Unorm => px.as_chunks_mut::<4>().0.iter_mut().for_each(|p| {
            let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
            let c = |s: u32| (((v >> s) & 0x3ff) >> 2) as u8;
            p.copy_from_slice(&[c(0), c(10), c(20), 255]);
        }),
        f => {
            eprintln!("screenshot: surface format {f:?} not supported");
            return;
        }
    }
    let Some(dir) = front::settings_path().and_then(|p| p.parent().map(|d| d.join("screenshots"))) else { return };
    let Some(path) = (0..10000).map(|n| dir.join(format!("Motorhead{n:04}.png"))).find(|p| !p.exists()) else { return };
    let px = px.to_vec();
    std::thread::spawn(move || {
        let r = std::fs::create_dir_all(&dir).and_then(|_| png::write(&path, w, h, &px));
        match r {
            Ok(()) => println!("screenshot: {}", path.display()),
            Err(e) => eprintln!("screenshot: {}: {e}", path.display()),
        }
    });
}

/// Vsync on: wait for the screen (the frame limit still caps below its rate); off: the frame
/// limit alone paces the game, so 120/240 aren't capped at the monitor.
/// Vsync on is strict `Fifo`, not `AutoVsync`: wgpu resolves `AutoVsync` to FifoRelaxed (adaptive vsync)
/// where the driver offers it (NVIDIA on Vulkan), and that tears whenever a frame is late.
fn present_mode(vsync: bool) -> wgpu::PresentMode {
    if vsync {
        wgpu::PresentMode::Fifo
    } else {
        wgpu::PresentMode::AutoNoVsync
    }
}

/// Headless: race with the AI driving for `sim_seconds` and write the game's sound to a WAV
/// (44.1 kHz stereo 16-bit) through the same mixer the window uses.
fn record_audio(a: &Args, path: &Path) -> Result<(), String> {
    let mut game = Game::new(a.root.clone());
    game.demo = true;
    game.settings.car = game.car_index(a.car as u32); // --car N: file carNN.car
    game.settings.engine_sound = a.engine_sound;
    // REMASTER: Enhanced plays only in the Remaster mode (audio only here, nothing is drawn)
    // #752: Acoustics plays only in the Remaster mode too; `--remaster` asks for it with the setting's default (on)
    if a.engine_sound == motorview::race_audio::EngineSound::Enhanced || a.remaster || a.acoustics == Some(true) {
        game.settings.view.mode = RenderMode::Remaster;
    }
    if let Some(on) = a.acoustics {
        game.settings.acoustics = on;
    }
    game.settings.track = game.track_index(a.track as u32); // --track N: file TrackN.trk
    game.weather_flag = a.weather;
    game.lightning_flag = a.lightning;
    let audio = motor_audio::Audio::silent();
    let mixer = audio.mixer.clone();
    // #490: the music waits for its decoder thread, so the file is the same every run
    audio.with(|m| m.offline = true);
    let mut sound = audio::GameAudio::new(&a.root, audio, None);
    match &a.replay {
        // #494 phase 4: a recorded drive (its car and track) instead of the AI, heard from the chase camera
        Some(f) if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("mhr")) => {
            game.demo = false;
            game.start_playback(motor_sim::replay::Recording::load(f)?)?;
        }
        Some(f) => return Err(format!("--record-audio --replay: an .mhr recording, not {}", f.display())),
        None => game.start_race()?,
    }
    game.go(Screen::Race);
    let (dt, rate) = (1.0 / 60.0, 44100usize);
    let keys = HashSet::new();
    let mut pcm: Vec<i16> = Vec::new();
    let mut buf = vec![0.0f32; 2 * rate / 60];
    // #648: the frames the rain loop was held back under cover, and the first and last second of them
    let (mut covered, mut span) = (0usize, None::<(f32, f32)>);
    // #752: the frames the reverb's tail was up (late tail level over `TAIL_FROM`), the stretches of them (a gap under
    // half a second joins two), the probe's cost
    const TAIL_FROM: f32 = 0.1;
    let (mut tail, mut spans, mut probe) = (0usize, Vec::<(f32, f32)>::new(), None::<f64>);
    // #752: the other cars' frames in hearing and of those more than half hidden by the world, and the stretches of
    // the latter (racer, from, to)
    let (mut heard, mut hidden, mut hides) = (0usize, 0usize, Vec::<(usize, f32, f32)>::new());
    // #756: the skyway train voices, and the frames each was rolling (level over 0.05)
    let mut rolling: Vec<usize> = Vec::new();
    for k in 0..(a.sim_seconds / dt) as usize {
        game.update(dt, &keys);
        sound.sync(&mut game, dt);
        let levels = sound.extra_levels();
        rolling.resize(levels.len(), 0);
        for (r, l) in rolling.iter_mut().zip(&levels) {
            *r += usize::from(*l > 0.05);
        }
        if sound.rain_open().is_some_and(|o| o < 1.0) {
            covered += 1;
            let t = k as f32 * dt;
            span = Some((span.map_or(t, |s| s.0), t));
        }
        if let Some((space, us)) = sound.acoustics() {
            probe = Some(us);
            if space.late > TAIL_FROM {
                tail += 1;
                let t = k as f32 * dt;
                match spans.last_mut() {
                    Some(s) if t - s.1 <= 0.5 => s.1 = t,
                    _ => spans.push((t, t)),
                }
            }
        }
        for (i, o) in sound.occlusion().iter().enumerate().filter_map(|(i, o)| o.map(|o| (i, o))) {
            heard += 1;
            if o > 0.5 {
                hidden += 1;
                let t = k as f32 * dt;
                match hides.iter_mut().rev().find(|h| h.0 == i) {
                    Some(h) if t - h.2 <= 0.5 => h.2 = t,
                    _ => hides.push((i, t, t)),
                }
            }
        }
        mixer.lock().map_err(|e| e.to_string())?.render(&mut buf, 2);
        pcm.extend(buf.iter().map(|&s| motor_audio::wav::to_pcm16(s)));
    }
    let water = sound.water_stats();
    sound.stop_race();
    if !rolling.is_empty() {
        let list = rolling.iter().map(|&r| format!("{:.1}", r as f32 * dt)).collect::<Vec<_>>().join(", ");
        println!("train voices: {}, rolling {list} s", rolling.len());
    }
    // #776: the water sounds of the car heard and of the others (REMASTER, a wet race)
    if let Some(w) = water.filter(|w| w.splashes + w.plunges + w.other_splashes + w.other_plunges > 0 || w.swish_s + w.wash_s + w.other_loop_s > 0.0) {
        println!("water sounds: player {} splashes ({} plunges), swish {:.1} s, wash {:.1} s, deepest {:.1} mm; other cars {} splashes ({} plunges, {} held back), loops {:.1} car-s", w.splashes + w.plunges, w.plunges, w.swish_s, w.wash_s, w.deepest * 1000.0, w.other_splashes + w.other_plunges, w.other_plunges, w.other_held, w.other_loop_s);
    }
    if let Some((from, to)) = span {
        println!("rain loop under cover: {:.1} s (from {from:.1} s to {to:.1} s)", covered as f32 * dt);
    }
    if let Some(us) = probe {
        let list = spans.iter().map(|(a, b)| format!("{a:.1}-{b:.1}")).collect::<Vec<_>>().join(", ");
        println!("acoustics: wet tail {:.1} s ({list} s), probe {us:.0} us/frame", tail as f32 * dt);
        hides.sort_by(|a, b| (b.2 - b.1).total_cmp(&(a.2 - a.1)));
        let list = hides.iter().take(6).map(|(i, a, b)| format!("racer {i} {a:.1}-{b:.1}")).collect::<Vec<_>>().join(", ");
        println!("occlusion: other cars in hearing {:.1} car-s, {:.1} car-s more than half hidden (longest: {list} s)", heard as f32 * dt, hidden as f32 * dt);
    }
    std::fs::write(path, motor_audio::wav::encode_pcm16(rate as u32, 2, &pcm)).map_err(|e| e.to_string())?;
    if let Some(r) = &game.race {
        println!("skid-mark segments on the track: {}", r.sess.skid_marks(false).len() / 6);
        let [smoke, grass, sparks, spray, drops] = r.sess.fx.spawned;
        println!("particles spawned: {smoke} smoke, {grass} grass, {sparks} sparks, {spray} spray, {drops} spray drops");
    }
    println!("wrote {}", path.display());
    Ok(())
}

/// `--tune KEY=VALUE,...`: set tunables by their tune.cfg key (`motorview::race_audio::BODY_DB=-9`). A key this
/// program does not have, a shader value or a bad number is an error, so a typo cannot pass for a setting.
fn apply_tune_flags(a: &Args) -> Result<(), String> {
    for l in &a.engine_character {
        motorview::race_audio::override_characters(l)?;
    }
    for kv in a.tune.iter().flat_map(|s| s.split(',')).map(str::trim).filter(|s| !s.is_empty()) {
        let (k, v) = kv.split_once('=').ok_or_else(|| format!("--tune: KEY=VALUE, not {kv}"))?;
        let k = k.trim();
        if k.split("::").next().is_some_and(|f| f.ends_with(".wgsl")) {
            return Err(format!("--tune: shader values are not set from here: {kv}"));
        }
        let l = motor_tune::load_str(&format!("{k} {}", v.trim()));
        if l.applied != 1 || !l.unknown.is_empty() {
            return Err(format!("--tune: no such tunable in the game, or a bad value: {kv}"));
        }
    }
    Ok(())
}

/// A start-up or tool failure: the message on the log (terminal and, once attached, the file), then the exit code.
fn die(code: i32, e: &dyn std::fmt::Display) -> ! {
    log::error!(target: "sys", "{e}");
    motor_log::shutdown();
    std::process::exit(code)
}

fn main() {
    if std::env::args().any(|a| a == "--version") {
        println!("motorhead {}", motor_version::DISPLAY);
        return;
    }
    // #637: the debug log; the terminal only until the settings say where the file goes (never for --shot and tools)
    motor_log::init(motor_log::Config::from_env(motor_log::Level::Normal));
    motor_log::install_panic_hook();
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            die(2, &e);
        }
    };
    if let Err(e) = apply_tune_flags(&args) {
        die(2, &e);
    }
    if let Some(path) = &args.record_audio {
        if let Err(e) = record_audio(&args, path) {
            die(1, &e);
        }
        return;
    }
    if let Some(path) = &args.rev_meter_sheet {
        if let Err(e) = rev_meter_sheet(&args, path) {
            die(1, &e);
        }
        return;
    }
    if let Some(path) = &args.font_specimen {
        if let Err(e) = font_specimen(&args, path) {
            die(1, &e);
        }
        return;
    }
    if let Some(dir) = &args.card_art {
        if let Err(e) = card_art(&args, dir) {
            die(1, &e);
        }
        return;
    }
    if let Some((screen, path)) = &args.shot {
        if let Err(e) = shot(&args, *screen, path) {
            die(1, &e);
        }
        return;
    }
    // #398: live values tuned on motorview's Constants page (none: the source's values)
    motorview::consts::load_overrides();
    // the command line's --tune wins over tune.cfg (checked above)
    let _ = apply_tune_flags(&args);
    let mut game = Game::new(args.root.clone());
    game.demo = args.demo;
    // #210: the idle main menu plays the attract demo (not while waiting for a network race)
    game.attract_idle = !args.net.wanted();
    game.prefetch = true;
    game.lan_discovery = true;
    // #543 the Car screen opens at once (#571: every menu does; the scene and the drive come from their workers)
    game.garage_wait = false;
    game.load_settings();
    start_log(&mut game, &args);
    // #571 the menu scene's worker starts now: the car bodies build while the window and the GPU come up
    game.prefetch_menu();
    // multiplayer (#7): connect (and host) as the --net-* flags say; the race starts when everybody is ready
    if args.net.wanted() {
        if let Err(e) = start_net(&mut game, &args) {
            die(2, &e);
        }
    } else {
        // #554: a race this game left with its restart: ask the server for the seat in the background (the main menu asks
        // the player once it answers)
        game.offer_rejoin();
    }
    game.controls.open_pads();
    if let Some(pads) = game.controls.pad_names() {
        log::info!(target: "input", "pads: {}", if pads.is_empty() { "none".into() } else { pads.join(", ") });
    }
    let el = EventLoop::new().expect("event loop");
    // #260: the output picked on the Sound screen, else the system default
    let device = game.settings.sound_device.as_ref().map(|d| d.id.clone());
    let audio = motor_audio::Audio::open_on(device.as_deref());
    match audio.output_format() {
        Some((rate, ch)) => {
            let which = match (&device, audio.fallback()) {
                (None, _) => "the system default",
                (Some(_), None) => "the output picked on the Sound screen",
                (Some(_), Some(_)) => "the system default, the picked output is not available",
            };
            log::info!(target: "audio", "output: {rate} Hz, {ch} channels ({which})");
        }
        None => log::warn!(target: "audio", "no sound output: continuing without sound"),
    }
    // the intro movies (#42): the sound output keeps their clock when a device runs
    game.movie_hold = audio.has_device();
    // (no intro while a seat is being asked for: the server holds it for a minute or so)
    if game.settings.intro && !args.no_intro && game.net.is_none() && game.has_movies() {
        game.go(Screen::Intro);
    }
    let sound = audio::GameAudio::new(&args.root, audio, device);
    let rt = game.settings.display.ray_tracing && !args.no_rt;
    let mut app = App { game, frames: FrameStats::default(), sound, window: None, surface: None, config: None, gpu: None, depth: None, keys: HashSet::new(), wheel: 0.0, rt, last: Instant::now(), dissolve: None, next_frame: Instant::now(), monitors: Vec::new(), applied: None, wayland: false, screenshot: false, cursor_shown: true, cursor_icon: Default::default(), dialog: None, dialog_unfullscreened: false, clipboard: None };
    el.run_app(&mut app).expect("event loop");
    motor_log::shutdown();
}

/// #637: the log's level and file (beside settings.cfg) and its header, once the settings are loaded.
fn start_log(game: &mut Game, args: &Args) {
    game.log_level_flag = args.log_level.is_some();
    game.weather_flag = args.weather;
    game.lightning_flag = args.lightning;
    motor_log::set_level(args.log_level.unwrap_or(game.settings.log_level));
    motor_log::set_player_name(game.log_player_name());
    let build = if cfg!(debug_assertions) { "debug" } else { "release" };
    log::info!(target: "sys", "Motorhead {} ({} {}, {build} build)", motor_version::DISPLAY, std::env::consts::OS, std::env::consts::ARCH);
    log::info!(target: "sys", "started {}", motor_log::started_utc());
    for l in motor_log::sysinfo_lines() {
        log::info!(target: "sys", "{l}");
    }
    for l in game.graphics_log_lines() {
        log::info!(target: "render", "{l}");
    }
    let Some(path) = hiscore::debug_log_path(true) else { return };
    if let Err(e) = motor_log::attach_file(&path) {
        log::warn!(target: "data", "no log file ({e}): the terminal only");
    }
    // REMASTER: a run that did not end normally gets a one-time notice on the main menu (the log of that run is now `.1`)
    game.crash_notice = motor_log::previous_session().filter(|p| matches!(p, motor_log::Previous::Unclean { .. }));
}
