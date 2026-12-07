//! Race sound: the car you hear (engine, tyres, hits, cues), the other cars, the track
//! ambience, heard from a listener (`Ear`). Shared by the game (bin motorhead audio.rs) and the
//! cine render (cine_render.rs). Spec: re-notes/07-audio.md, 20-cine.md "Audio".

use crate::acoustics::{muffle, Acoustics, Space, ECHO_LOOPS_WITH_REVERB};
use crate::drive::Session;
use crate::loading::{Progress, Stage};
use crate::render::Camera;
use glam::Vec3;
use motor_audio::{wav, Audio, Clip, Params, Tone, VoiceId};
use motor_sim::session::Race;
use motor_sim::world::MatSound;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

motor_tune::tunable! {
    /// Rain (#201, our design): the rain loop's level at the track's full rain intensity, times the ambience volume [I: at 3 and
    /// intensity 0.7 the loop is about 17 dB under an 8-car race's mix on track 2 before GO, `--record-audio`].
    /// range: 0..6
    /// area: Audio/Weather
    RAIN_LEVEL: f32 = 0.7;
    /// Rain: the share of the rain loop's level heard from the in-car and bumper cameras (inside or on the car) [I].
    /// range: 0..1
    /// area: Audio/Weather
    RAIN_INSIDE: f32 = 0.5;
    /// Rain: how far the two rain voices sit to the left and right (pan), so the mono loop sounds wide [design choice].
    /// range: 0..1
    /// area: Audio/Weather
    RAIN_WIDTH: f32 = 1.0;
    /// Rain (#201 phase 7): the thunder's level for a strike at `LIGHTNING_NEAR_KM` or nearer (farther ones are quieter, down to a
    /// sixth), times the ambience volume [I: at 5 a 2 km clap is about 9 dB under an 8-car race's mix at its loudest, `--record-audio`,
    /// the mix peaks at 30000 of 32767 with no clipped sample].
    /// range: 0..8
    /// area: Audio/Weather
    THUNDER_LEVEL: f32 = 2.87;
    /// Rain (#648, our design): the share of the rain loop's level heard from fully under cover (a tunnel, a roof), the camera's
    /// shelter eased over about a second; 1 = no change, 0 = silent [design choice: 0.3 is about 10 dB down].
    /// range: 0..1
    /// area: Audio/Weather
    RAIN_COVER: f32 = 0.695;
    /// Rain (#648): the rain loop's low-pass fully under cover (a muffled hiss); it opens up to 16 kHz as the camera leaves cover
    /// [design choice].
    /// range: 200..8000
    /// unit: Hz
    /// area: Audio/Weather
    RAIN_COVER_LP_HZ: f32 = 4800.0;
    /// Rain (#201 phase 7): how far to the side the thunder is heard from a strike abeam (pan, 0 = always in the middle) [design choice].
    /// range: 0..1
    /// area: Audio/Weather
    THUNDER_WIDTH: f32 = 0.7;
    /// Rain tone (our design): a high-pass on the rain loop, cutting its low rumble; 0 = off. With every rain tone value at 0
    /// (and the cover cut-off wide open) the loop plays unfiltered, exactly as the file [design choice].
    /// range: 0..2000
    /// unit: Hz
    /// area: Audio/Weather
    RAIN_HP_HZ: f32 = 420.0;
    /// Rain tone: a low-pass on the rain loop in the open (darker, more muffled); 0 = off. Under cover the lower of this and the
    /// cover cut-off (`RAIN_COVER_LP_HZ`) applies [design choice].
    /// range: 0..16000
    /// unit: Hz
    /// area: Audio/Weather
    RAIN_LP_HZ: f32 = 0.0;
    /// Rain tone: the low shelf's corner (the body of the rain), its gain is `RAIN_LOW_DB` [design choice].
    /// range: 50..1000
    /// unit: Hz
    /// area: Audio/Weather
    RAIN_LOW_HZ: f32 = 200.0;
    /// Rain tone: the low shelf's gain below `RAIN_LOW_HZ` (warmer above 0, thinner below); 0 = flat [design choice].
    /// range: -18..18
    /// unit: dB
    /// area: Audio/Weather
    RAIN_LOW_DB: f32 = -3.8;
    /// Rain tone: the high shelf's corner (the hiss of the rain), its gain is `RAIN_HIGH_DB` [design choice].
    /// range: 1000..12000
    /// unit: Hz
    /// area: Audio/Weather
    RAIN_HIGH_HZ: f32 = 9220.0;
    /// Rain tone: the high shelf's gain above `RAIN_HIGH_HZ` (brighter above 0, softer below); 0 = flat [design choice].
    /// range: -18..18
    /// unit: dB
    /// area: Audio/Weather
    RAIN_HIGH_DB: f32 = -0.8;
}

motor_tune::tunable! {
    /// Water (#776, REMASTER, our design): the swish loop's level, a tyre in a shallow puddle at full speed (`WATER_FULL_SPEED`),
    /// times the effects volume [I].
    /// range: 0..2
    /// area: Audio/Water
    WATER_SWISH_LEVEL: f32 = 0.55;
    /// Water: the wash loop's level, a tyre ploughing deep water (`WATER_DEEP_HI`) at full speed [I].
    /// range: 0..2
    /// area: Audio/Water
    WATER_WASH_LEVEL: f32 = 0.8;
    /// Water: a splash's level, a wheel running into a puddle at full speed (a fifth of it at a crawl) [I].
    /// range: 0..2
    /// area: Audio/Water
    WATER_SPLASH_LEVEL: f32 = 0.8;
    /// Water: a plunge's level, a wheel running into deep water at full speed [I].
    /// range: 0..2
    /// area: Audio/Water
    WATER_PLUNGE_LEVEL: f32 = 1.0;
    /// Water: the depth where the deep-water wash starts; it is full at `WATER_DEEP_HI` (the shallow swish is full from the drawn
    /// puddle's 8 mm, `roadwater::puddle_of`) [design choice: the aquaplaning starts at 5 mm, `WATER_FLOAT_DEPTH_LO`].
    /// range: 0.003..0.1
    /// unit: m
    /// area: Audio/Water
    WATER_DEEP_LO: f32 = 0.012;
    /// Water: the depth where the wash is full (the road's water stops at 12 cm, `WATER_GULLY`).
    /// range: 0.005..0.12
    /// unit: m
    /// area: Audio/Water
    WATER_DEEP_HI: f32 = 0.05;
    /// Water: the car's speed below which its water is silent [design choice].
    /// range: 0..20
    /// unit: m/s
    /// area: Audio/Water
    WATER_MIN_SPEED: f32 = 2.0;
    /// Water: the car's speed from which its water sounds are full (30 m/s = 108 km/h) [design choice].
    /// range: 5..80
    /// unit: m/s
    /// area: Audio/Water
    WATER_FULL_SPEED: f32 = 30.0;
    /// Water: the shortest time between two splashes of one car (its four wheels into the same puddle sound as one) [design choice].
    /// range: 0..1
    /// unit: s
    /// area: Audio/Water
    WATER_SPLASH_GAP: f32 = 0.12;
    /// Water: the share of the water sounds heard from the in-car and bumper cameras [I].
    /// range: 0..1
    /// area: Audio/Water
    WATER_INSIDE: f32 = 0.5;
    /// Water: the low-pass of the water sounds heard from the in-car and bumper cameras (through the body) [I].
    /// range: 300..16000
    /// unit: Hz
    /// area: Audio/Water
    WATER_INSIDE_LP_HZ: f32 = 2500.0;
    /// Water: another car's water sounds as a share of the same sounds of the car you hear, before they are placed by
    /// distance and direction like its engine (full up to 10 m, silent from 100 m) [I].
    /// range: 0..2
    /// area: Audio/Water
    WATER_AI_LEVEL: f32 = 1.0;
    /// Water: the most splashes and plunges a second of all the other cars together (the loudest go first), so a pack in
    /// the rain does not turn into a rattle [design choice].
    /// range: 0..30
    /// unit: 1/s
    /// area: Audio/Water
    WATER_AI_SPLASH_RATE: f32 = 5.0;
}

/// Water (#776, REMASTER): the voice glide of the swish and wash loops (s), so the per-frame level and pitch do not zipper.
const WATER_GLIDE_S: f32 = 0.06;
/// Water: a loop held at no level this long is stopped (s); stopping at once would cut its glide short (a click).
const WATER_QUIET_S: f32 = 0.4;
/// Water: the other cars' splashes the limiter saves up while none fire (two cars into water at once are both heard).
const WATER_AI_BURST: f32 = 2.0;
/// Water: another car's splash this loud (before the effects volume) needs only one place in the limiter; a quieter one waits for
/// more, so the far cars do not use up the near ones' places.
const WATER_AI_LOUD: f32 = 0.3;
/// Water: another car's splash quieter than this (before the effects volume) is not played and takes no place in the limiter.
const WATER_AI_FLOOR: f32 = 0.03;

/// Water (#776, REMASTER): the synthesized water sounds (`motor_audio::splash`) as voice clips, made once.
struct WaterSet {
    swish: Clip,
    wash: Clip,
    splash: [Clip; 4],
    plunge: [Clip; 2],
}

fn water_set() -> &'static WaterSet {
    static SET: std::sync::OnceLock<WaterSet> = std::sync::OnceLock::new();
    SET.get_or_init(|| {
        let c = motor_audio::splash::WaterClips::make();
        let clip = |x: Vec<f32>, glide: f32| Clip { rate: motor_audio::splash::RATE, data: std::sync::Arc::new(x), loop_points: None, interp: motor_audio::Interp::Sinc, glide };
        let [s0, s1, s2, s3] = c.splash;
        let [p0, p1] = c.plunge;
        WaterSet {
            swish: clip(c.swish, WATER_GLIDE_S),
            wash: clip(c.wash, WATER_GLIDE_S),
            splash: [s0, s1, s2, s3].map(|x| clip(x, 0.0)),
            plunge: [p0, p1].map(|x| clip(x, 0.0)),
        }
    })
}

/// Water (#776): what the water sounds did in a race, for `--record-audio`'s report: the car you hear, then the others.
#[derive(Clone, Copy, Debug, Default)]
pub struct WaterStats {
    pub splashes: u32,
    pub plunges: u32,
    /// seconds the swish / wash loop was heard (level over 0.02 before the effects volume)
    pub swish_s: f32,
    pub wash_s: f32,
    /// the deepest water under a wheel of the car heard (m)
    pub deepest: f32,
    /// the other cars: splashes and plunges played, those the limiter held back, car-seconds of their loops heard
    pub other_splashes: u32,
    pub other_plunges: u32,
    pub other_held: u32,
    pub other_loop_s: f32,
}

/// Water (#776): one car's water sounds: its swish and wash loops, how long each has been at no level, the splash and plunge
/// triggers per wheel (armed while the wheel is out of the water, fired when it is in), the time since its last splash.
#[derive(Default)]
struct CarWater {
    swish: Option<VoiceId>,
    wash: Option<VoiceId>,
    quiet: [f32; 2],
    /// false until the car's water was first read (new in hearing, a cut): its triggers are set from the water without firing
    primed: bool,
    shallow_armed: [bool; 4],
    deep_armed: [bool; 4],
    since: f32,
}

impl CarWater {
    /// The one-shot of this frame, (a plunge, the wheel). A wheel's trigger is armed while it is out of the water (under a
    /// fifth of the ramp) and fires once it is half in; four wheels into one puddle make one splash (`gap` s), deep water a
    /// plunge. A car not `moving` makes none; `cut` (a camera cut) and the first frame only set the triggers.
    fn trigger(&mut self, shallow: [f32; 4], deep: [f32; 4], cut: bool, moving: bool, gap: f32, dt: f32) -> Option<(bool, usize)> {
        self.since += dt;
        if !self.primed || cut {
            self.shallow_armed = shallow.map(|s| s < 0.2);
            self.deep_armed = deep.map(|d| d < 0.2);
            self.primed = true;
            return None;
        }
        let mut fire: Option<(bool, usize)> = None;
        for k in 0..4 {
            self.shallow_armed[k] |= shallow[k] < 0.2;
            self.deep_armed[k] |= deep[k] < 0.2;
            if self.deep_armed[k] && deep[k] >= 0.5 {
                (self.deep_armed[k], self.shallow_armed[k]) = (false, false);
                fire = Some((true, k));
            } else if self.shallow_armed[k] && shallow[k] >= 0.5 {
                self.shallow_armed[k] = false;
                fire = fire.or(Some((false, k)));
            }
        }
        let fire = fire.filter(|&(plunge, _)| moving && (plunge || self.since >= gap));
        if fire.is_some() {
            self.since = 0.0;
        }
        fire
    }
}

/// Water (#776): what is under a car's wheels now.
struct Wading {
    /// per wheel (FL, FR, BR, BL): how much it is in a puddle (the drawn one's 3..8 mm ramp) and in deep water
    shallow: [f32; 4],
    deep: [f32; 4],
    /// the deepest water under a wheel (m)
    depth: f32,
    /// 0..1 of `WATER_MIN_SPEED`..`WATER_FULL_SPEED`
    speed: f32,
    /// the swish and the wash loop: (volume before the effects volume, pitch)
    swish: (f32, f32),
    wash: (f32, f32),
}

impl Wading {
    fn of(race: &Race, car: &motor_sim::car::Car) -> Wading {
        let (mut shallow, mut deep, mut depth) = ([0.0f32; 4], [0.0f32; 4], 0.0f32);
        for k in 0..4 {
            if let (true, Some((p, _))) = (car.wheel_contact[k], car.wheel_ground[k]) {
                let d = race.water_depth_at(p);
                depth = depth.max(d);
                shallow[k] = crate::roadwater::puddle_of(d);
                deep[k] = smoothstep(WATER_DEEP_LO.get(), WATER_DEEP_HI.get(), d);
            }
        }
        let (lo, full) = (WATER_MIN_SPEED.get(), WATER_FULL_SPEED.get());
        let speed = ((car.vel.z.abs() - lo) / (full - lo).max(0.1)).clamp(0.0, 1.0);
        let (a, b) = (shallow.iter().copied().fold(0.0, f32::max), deep.iter().copied().fold(0.0, f32::max));
        let float = car.wheel_float.iter().sum::<f32>() * 0.25;
        // the loops [design choice]: the swish brightens with speed and gives way to the wash in deep water; the wash drops
        // with depth and rises towards a hiss as the tyres aquaplane
        let swish = (WATER_SWISH_LEVEL.get() * a * speed.powf(0.7) * (1.0 - 0.5 * b), 0.8 + 0.4 * speed);
        let wash = (WATER_WASH_LEVEL.get() * b * speed, (0.85 + 0.3 * speed) * (1.0 - 0.2 * b) * (1.0 + 0.3 * float));
        Wading { shallow, deep, depth, speed, swish, wash }
    }
}

/// Water (#776): a splash or plunge about to play.
struct Splash {
    plunge: bool,
    /// before the effects volume
    volume: f32,
    pan: f32,
    /// the pitch the car's speed and its Doppler give, before the variant's own
    pitch: f32,
    tone: Option<Tone>,
    /// to the reverb, with the bus on
    send: f32,
}

/// Water (#776): the lower of two low-pass corners (Hz), 0 being no filter.
fn lower_corner(a: f32, b: f32) -> f32 {
    match (a > 0.0, b > 0.0) {
        (true, true) => a.min(b),
        (true, false) => a,
        _ => b,
    }
}

/// Water (#776): the limiter of the other cars' splashes, a token bucket: `rate` a second, at most `WATER_AI_BURST` saved.
struct SplashLimit(f32);

impl SplashLimit {
    fn refill(&mut self, rate: f32, dt: f32) {
        self.0 = (self.0 + rate * dt).min(WATER_AI_BURST);
    }

    /// A splash of `volume` takes one place. It needs one saved when loud (`WATER_AI_LOUD`), up to the full bucket when faint.
    fn take(&mut self, volume: f32) -> bool {
        let faint = 1.0 - (volume / WATER_AI_LOUD).clamp(0.0, 1.0);
        let ok = self.0 >= 1.0 + (WATER_AI_BURST - 1.0) * faint;
        if ok {
            self.0 -= 1.0;
        }
        ok
    }
}

fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Rain (#201, #658): the rain loop, embedded. `assets/audio/rain/rain_loop.wav`: 30 s of Pixabay sound 11938 (Abbas Ali), mixed to
/// mono and crossfaded into a seamless loop (`assets/audio/rain/LICENSE.md`: Pixabay Content License, not CC0).
static RAIN_WAV: &[u8] = include_bytes!("../../../assets/audio/rain/rain_loop.wav");

/// Atlantika's skyway trains (#756 phase 4, REMASTER): the rumble of a train, embedded. `assets/audio/train/train_loop.wav`: a 6 s
/// seamless loop cut from the Pixabay "train passing" (`assets/audio/train/LICENSE.md`; Pixabay Content License, not CC0).
static TRAIN_WAV: &[u8] = include_bytes!("../../../assets/audio/train/train_loop.wav");

/// The train loop as a voice clip, decoded once (a glide, so the speed-driven level and pitch ramp, no zipper); None if the
/// asset would not decode.
fn train_clip() -> Option<&'static Clip> {
    static CLIP: std::sync::OnceLock<Option<Clip>> = std::sync::OnceLock::new();
    CLIP.get_or_init(|| wav::decode(TRAIN_WAV).map(|c| Clip { glide: TRAIN_GLIDE_S, ..c }).map_err(|e| log::warn!(target: "audio", "train loop: {e}")).ok())
        .as_ref()
}

/// The embedded sound an added scene's `.esd` line names (`motor_sim::props::extra_esd`), None for an unknown name.
fn embedded_sound(name: &str) -> Option<&'static Clip> {
    name.eq_ignore_ascii_case("train_loop.wav").then(train_clip).flatten()
}

/// A voice's level of a train moving at `speed` (m/s): 0 standing, 1 from `TRAIN_FULL_SPEED`, square-root in between (the rumble
/// is there as soon as it rolls). Our design [design choice]: the NeoCity trains never stop, ours wait at the ends.
fn train_ratio(speed: f32) -> f32 {
    (speed / TRAIN_FULL_SPEED.get().max(0.1)).clamp(0.0, 1.0).sqrt()
}

/// A scene object lower than this (game y, m) is a hidden car (`rail_keys.py` parks one at y -90): its voice is muted.
const HIDDEN_BELOW_Y: f32 = -50.0;
/// A jump of an object's position over this many metres between two frames is a cut (a car shown or hidden), not a speed (m).
const TRAIN_CUT_M: f32 = 15.0;
/// Time constant of the train's measured speed (s): the ramp of the sound follows the brake and the start, not the key steps.
const TRAIN_SPEED_EASE_S: f32 = 0.35;
/// Voice glide of the train rumble (s).
const TRAIN_GLIDE_S: f32 = 0.12;

/// Thunder (#201 phase 7): three claps, embedded: a near crack, a rolling one and a distant rumble (`Strike::clip`).
/// `assets/audio/rain/thunder1..3.wav`: cut from two CC0 files of OpenGameArt (`assets/audio/rain/LICENSE.md`).
static THUNDER_WAV: [&[u8]; 3] = [
    include_bytes!("../../../assets/audio/rain/thunder1.wav"),
    include_bytes!("../../../assets/audio/rain/thunder2.wav"),
    include_bytes!("../../../assets/audio/rain/thunder3.wav"),
];

/// The thunder clips, decoded once; None if an asset would not decode.
fn thunder_clips() -> Option<&'static [Clip; 3]> {
    static CLIPS: std::sync::OnceLock<Option<[Clip; 3]>> = std::sync::OnceLock::new();
    CLIPS
        .get_or_init(|| {
            let d = |k: usize| wav::decode(THUNDER_WAV[k]).map_err(|e| log::warn!(target: "audio", "thunder {k}: {e}")).ok();
            Some([d(0)?, d(1)?, d(2)?])
        })
        .as_ref()
}

/// A stall or a jump of the race clock longer than this (a seek, a restart, a loading hitch) plays no thunder for the time it
/// skipped (s).
const THUNDER_JUMP: f32 = 1.0;

/// Rain tone (our design): the `RAIN_HP_HZ` / `RAIN_LOW_*` / `RAIN_HIGH_*` / `RAIN_LP_HZ` tunables as a `Tone`; None when all are
/// at their neutral values (no high-pass, no low-pass, both shelves flat), so the voice is not filtered at all.
fn rain_tone() -> Option<Tone> {
    let t = Tone {
        low_hz: RAIN_LOW_HZ.get().clamp(20.0, 4000.0),
        low_db: RAIN_LOW_DB.get().clamp(-24.0, 24.0),
        high_hz: RAIN_HIGH_HZ.get().clamp(200.0, 16000.0),
        high_db: RAIN_HIGH_DB.get().clamp(-24.0, 24.0),
        low_pass: RAIN_LP_HZ.get().clamp(0.0, 20000.0),
        high_pass: RAIN_HP_HZ.get().clamp(0.0, 4000.0),
    };
    (t.low_db != 0.0 || t.high_db != 0.0 || t.low_pass > 0.0 || t.high_pass > 0.0).then_some(t)
}

/// Rain (#648) [design choice]: the rain loop's (gain, tone) for a listener `open` (0..1, `BakeSource::shelter_at`) to the sky:
/// the loop through the rain tone (`rain_tone`; none by default: the exact file) in the open, `RAIN_COVER` of the level through a
/// low-pass at `RAIN_COVER_LP_HZ` fully under cover, the cut-off in between rising geometrically to 16 kHz; the lower of that
/// cut-off and `RAIN_LP_HZ` applies, the rain tone's other stages stay.
fn rain_cover(open: f32) -> (f32, Option<Tone>) {
    if open.is_nan() || open >= 1.0 {
        return (1.0, rain_tone());
    }
    let o = open.clamp(0.0, 1.0);
    let gain = 1.0 - (1.0 - RAIN_COVER.get().clamp(0.0, 1.0)) * (1.0 - o);
    let low = RAIN_COVER_LP_HZ.get().clamp(200.0, 8000.0);
    let cover = low * (16000.0 / low).powf(o);
    let mut tone = rain_tone().unwrap_or_default();
    tone.low_pass = if tone.low_pass > 0.0 { tone.low_pass.min(cover) } else { cover };
    (gain, Some(tone))
}

/// The rain loop as two clips, the second turned by half its length, so the two voices panned apart do not sound as one
/// (a wide rain from a mono file) [design choice]. Decoded once; None if the asset would not decode.
fn rain_clips() -> Option<&'static [Clip; 2]> {
    static CLIPS: std::sync::OnceLock<Option<[Clip; 2]>> = std::sync::OnceLock::new();
    CLIPS
        .get_or_init(|| {
            let a = wav::decode(RAIN_WAV).map_err(|e| log::warn!(target: "audio", "rain loop: {e}")).ok()?;
            let mut turned = a.data.as_ref().clone();
            let half = turned.len() / 2;
            turned.rotate_left(half);
            let b = Clip { data: std::sync::Arc::new(turned), ..a.clone() };
            Some([a, b])
        })
        .as_ref()
}

motor_tune::tunable! {
    /// Engine pitch slope: pitch = rpm x this + `PITCH_BASE` (0x483efe) [O].
    /// range: 0..0.001
    /// area: Audio/Engine
    PITCH_PER_RPM: f32 = 0.00017;
    /// Engine pitch at 0 rpm (0x483efe) [O].
    /// range: 0..1
    /// area: Audio/Engine
    PITCH_BASE: f32 = 0.31746;
}
motor_tune::tunable! {
    /// Another player's horn in a network race (#560) is at full volume up to this distance [design choice: the
    /// original has no horn of other cars].
    /// range: 1..100
    /// unit: m
    /// area: Audio/Multiplayer
    pub HORN_NEAR: f32 = 15.0;
    /// ... and silent from this distance.
    /// range: 10..500
    /// unit: m
    /// area: Audio/Multiplayer
    pub HORN_FAR: f32 = 150.0;
}
/// The other cars' sounds (engine, slide) are at full level up to `CAR_NEAR` metres and silent from `CAR_FAR`
/// (0x4845e5) [O].
const CAR_NEAR: f32 = 10.0;
const CAR_FAR: f32 = 100.0;
/// REMASTER Acoustics: the occlusion rays aim this far above a car's position, which lies under the drawn road [O: 0.30
/// to 0.46 m under it at the start of track 2], so on the car's body.
const CAR_AIM: f32 = 1.0;
/// Load-time volumes of the six engine samples (0x483630..0x48379d: 0x4c490c = 1.5,
/// 0x4c4910 = 1.0, 0x4c4914 = 0.9, the R channels x0.8 where noted).
const ENGINE_SAMPLES: [(&str, f32, f32); 6] = [
    ("gason.wav", 1.5, 0.0),
    ("gasrele.wav", 1.0, 0.0),
    ("gasotl.wav", 0.9, -1.0),
    ("gasotr.wav", 0.8, 1.0),
    ("gasrtl.wav", 0.9, -1.0),
    ("gasrtr.wav", 0.9, 1.0),
];
motor_tune::tunable! {
    /// Loop-sample boost relative to the one-shots (0x4d83a7 = 1.8) [O].
    /// range: 0..4
    /// area: Audio/Engine
    LOOP_GAIN: f32 = 1.8;
    /// Pitch slope of the other cars' engines (0x4d835f; the car you hear: `PITCH_PER_RPM`) [O].
    /// range: 0..0.001
    /// area: Audio/Engine
    AI_PITCH_PER_RPM: f32 = 0.00016512;
}

/// REMASTER: the engine sound (the `EngineSound` setting). The engine-sim Baked / Live engines were tried and
/// removed (#493, re-notes/09-remaster.md 9.19); Enhanced (#494) is the game's own samples, cleaner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EngineSound {
    /// the game's engine recordings through the original linear mixer
    #[default]
    Classic,
    /// the same recordings, band-limited resampling and seamless loops (`motor_audio::resample`), smoothed blends, a
    /// character per car and the body / air layers (#494)
    Enhanced,
}

impl EngineSound {
    pub const ALL: [EngineSound; 2] = [EngineSound::Classic, EngineSound::Enhanced];

    /// the settings file's word
    pub fn key(self) -> &'static str {
        match self {
            EngineSound::Classic => "Classic",
            EngineSound::Enhanced => "Enhanced",
        }
    }

    /// the menu's word
    pub fn label(self) -> &'static str {
        self.key()
    }

    /// a settings word or command-line value; the removed `simulated` / `baked` / `live` fall back to Classic
    pub fn parse(v: &str) -> Option<EngineSound> {
        match v.to_ascii_lowercase().as_str() {
            "classic" | "simulated" | "baked" | "live" => Some(EngineSound::Classic),
            "enhanced" => Some(EngineSound::Enhanced),
            _ => None,
        }
    }
}
motor_tune::tunable! {
    /// REMASTER Enhanced engine: length of the crossfade that closes each engine loop's seam [design choice].
    /// range: 0..100
    /// unit: ms
    /// applies: reload
    /// area: Audio/Enhanced
    SEAM_XFADE_MS: f32 = 20.0;
    /// REMASTER Enhanced engine: how far back from a loop's end the seam search looks for the best match with its start [design choice].
    /// range: 0..300
    /// unit: ms
    /// applies: reload
    /// area: Audio/Enhanced
    SEAM_SEARCH_MS: f32 = 60.0;
    /// REMASTER Enhanced engine: time constant with which each engine-family voice glides to a new volume, pan and pitch,
    /// so the per-frame set leaves no steps [design choice].
    /// range: 0..100
    /// unit: ms
    /// applies: reload
    /// area: Audio/Enhanced
    ENGINE_GLIDE_MS: f32 = 10.0;
    /// REMASTER Enhanced engine: how fast the throttle recording (gason) swells in when the pedal goes down [design choice].
    /// range: 1..500
    /// unit: ms
    /// area: Audio/Enhanced
    PEDAL_ATTACK_MS: f32 = 40.0;
    /// REMASTER Enhanced engine: how fast the overrun recordings (gasrele) take over when the pedal is lifted [design choice].
    /// range: 1..1000
    /// unit: ms
    /// area: Audio/Enhanced
    PEDAL_RELEASE_MS: f32 = 120.0;
    /// REMASTER Enhanced engine: smoothing of the echo-zone channel `b` that fades the left/right echo loops in and out [design choice].
    /// range: 1..1000
    /// unit: ms
    /// area: Audio/Enhanced
    ECHO_BLEND_MS: f32 = 150.0;
    /// REMASTER Enhanced engine: how far the engine level dips at a gear change (0 = none, 1 = silent) [design choice].
    /// range: 0..1
    /// area: Audio/Enhanced
    GEAR_DIP: f32 = 0.35;
    /// REMASTER Enhanced engine: how long the gear-change dip takes to fade (time constant) [design choice].
    /// range: 1..500
    /// unit: ms
    /// area: Audio/Enhanced
    GEAR_DIP_MS: f32 = 90.0;
    /// REMASTER Enhanced engine: how much of each car's character (assets/audio/engine_character.cfg) is applied:
    /// 0 = every car as the game's, 1 = the table, 2 = twice its offsets [design choice].
    /// range: 0..2
    /// area: Audio/Enhanced
    CHARACTER: f32 = 1.0;
    /// REMASTER Enhanced engine: corner of the per-car low shelf (the engine's body) [design choice].
    /// range: 40..1000
    /// unit: Hz
    /// area: Audio/Enhanced
    TONE_LOW_HZ: f32 = 250.0;
    /// REMASTER Enhanced engine: corner of the per-car high shelf (the engine's rasp) [design choice].
    /// range: 1000..10000
    /// unit: Hz
    /// area: Audio/Enhanced
    TONE_HIGH_HZ: f32 = 3000.0;
    /// REMASTER Enhanced engine (#494 phase 4): level of the "body" layer, the throttle and overrun recordings played
    /// one octave down under the engine, relative to the recording it doubles (-60 or less = off) [design choice,
    /// chosen by the listening kit: "subtle" ranked first for cars 1 and 8, 4b].
    /// range: -60..12
    /// unit: dB
    /// area: Audio/Enhanced
    BODY_DB: f32 = -9.0;
    /// REMASTER Enhanced engine: the body layer keeps only what lies below this (its low end) [design choice].
    /// range: 60..2000
    /// unit: Hz
    /// area: Audio/Enhanced
    BODY_LP_HZ: f32 = 400.0;
    /// REMASTER Enhanced engine: level of the "air" layer, the throttle recording's own combustion noise (its
    /// harmonics turned to noise, its pulse kept), relative to the noise the recording carries (-60 or less = off)
    /// [design choice, chosen by the listening kit: "subtle" ranked first for cars 1 and 8, 4b].
    /// range: -60..12
    /// unit: dB
    /// area: Audio/Enhanced
    AIR_DB: f32 = -6.0;
    /// REMASTER Enhanced engine: the air layer keeps only what lies above this (its hiss) [design choice].
    /// range: 200..8000
    /// unit: Hz
    /// area: Audio/Enhanced
    AIR_HP_HZ: f32 = 1200.0;
    /// REMASTER Enhanced engine: share of the air layer at 0 rpm; it grows to full at 12 000 rpm [design choice].
    /// range: 0..1
    /// area: Audio/Enhanced
    AIR_IDLE: f32 = 0.3;
    /// REMASTER Enhanced engine: share of the air layer with the pedal released (full with it pressed) [design choice].
    /// range: 0..1
    /// area: Audio/Enhanced
    AIR_OFF: f32 = 0.5;
    /// REMASTER Enhanced engine: what the air layer is built from: the throttle recording above this, in the
    /// recording's own frequencies [design choice].
    /// range: 0..4000
    /// unit: Hz
    /// applies: reload
    /// area: Audio/Enhanced
    AIR_CUT_HZ: f32 = 600.0;
}

/// REMASTER Enhanced engine: the body layer's high-pass, so the octave-down 43 Hz rumble of the recordings does not
/// pump the mix [design choice].
const BODY_HP_HZ: f32 = 30.0;

/// A level in dB as a volume factor; -60 dB or less is silence (the mixer then skips the voice).
fn db_gain(db: f32) -> f32 {
    if db <= -60.0 {
        0.0
    } else {
        10f32.powf(db / 20.0)
    }
}

/// REMASTER Enhanced engine (#494 phase 3): a car's engine character, one line of
/// assets/audio/engine_character.cfg (`carNN pitch low_db high_db level_db body_db air_db`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Character {
    /// factor on the engine's pitch
    pub pitch: f32,
    /// gains of the low / high shelf
    pub low_db: f32,
    pub high_db: f32,
    /// the engine's level
    pub level_db: f32,
    /// added to `BODY_DB` / `AIR_DB` for this car (#496)
    pub body_db: f32,
    pub air_db: f32,
}

impl Character {
    /// the game's engine, unchanged
    pub const NEUTRAL: Character = Character { pitch: 1.0, low_db: 0.0, high_db: 0.0, level_db: 0.0, body_db: 0.0, air_db: 0.0 };

    /// The offsets times `k` (0 = neutral).
    fn scaled(self, k: f32) -> Character {
        Character { pitch: self.pitch.max(0.01).powf(k), low_db: self.low_db * k, high_db: self.high_db * k, level_db: self.level_db * k, body_db: self.body_db * k, air_db: self.air_db * k }
    }

    /// the level as a volume factor
    pub fn level(self) -> f32 {
        10f32.powf(self.level_db / 20.0)
    }

    /// the voice's tone, at the shelf corners of the tunables
    pub fn tone(self) -> Tone {
        Tone { low_hz: TONE_LOW_HZ.get(), low_db: self.low_db, high_hz: TONE_HIGH_HZ.get(), high_db: self.high_db, ..Default::default() }
    }
}

/// The per-car table, built into the game.
const CHARACTER_TABLE: &str = include_str!("../../../assets/audio/engine_character.cfg");

/// `carNN pitch low_db high_db level_db body_db air_db` lines by car number; `//` comments, bad lines skipped.
fn parse_characters(text: &str) -> HashMap<u32, Character> {
    text.lines()
        .filter_map(|l| {
            let l = l.split("//").next().unwrap_or("").trim();
            let mut w = l.split_whitespace();
            let car = w.next()?.strip_prefix("car")?.parse().ok()?;
            let v: Vec<f32> = w.map(str::parse).collect::<Result<_, _>>().ok()?;
            let [pitch, low_db, high_db, level_db, body_db, air_db] = v[..] else { return None };
            Some((car, Character { pitch, low_db, high_db, level_db, body_db, air_db }))
        })
        .collect()
}

/// REMASTER Enhanced engine: the character of car `car_id` (the carNN number), scaled by `CHARACTER`.
pub fn character(car_id: u32) -> Character {
    static TABLE: std::sync::OnceLock<HashMap<u32, Character>> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| parse_characters(CHARACTER_TABLE));
    let c = character_overrides().lock().ok().and_then(|o| o.get(&car_id).copied()).or_else(|| table.get(&car_id).copied());
    c.unwrap_or(Character::NEUTRAL).scaled(CHARACTER.get())
}

/// Character lines set from the command line (`--engine-character`), tried before the built-in table.
fn character_overrides() -> &'static std::sync::Mutex<HashMap<u32, Character>> {
    static O: std::sync::OnceLock<std::sync::Mutex<HashMap<u32, Character>>> = std::sync::OnceLock::new();
    O.get_or_init(Default::default)
}

/// Dev tool (`--engine-character "car10 1.08 1.5 3.5 1.5 3 2"`, repeatable): replace cars' character lines for this run,
/// to try a sound without a rebuild (#515). Unlike the built-in table, a line that does not parse is an error. Returns the
/// number of cars set.
pub fn override_characters(text: &str) -> Result<usize, String> {
    let mut n = 0;
    for l in text.lines().map(|l| l.split("//").next().unwrap_or("").trim()).filter(|l| !l.is_empty()) {
        let one = parse_characters(l);
        let Some((car, c)) = one.into_iter().next() else {
            return Err(format!("--engine-character: `carNN pitch low_db high_db level_db body_db air_db`, not `{l}`"));
        };
        character_overrides().lock().map_err(|e| e.to_string())?.insert(car, c);
        n += 1;
    }
    Ok(n)
}

/// slide1.wav's loop (0x483596: start 9952, end 1 = to the sample's end [I]).
const SLIDE1_LOOP: Option<(usize, usize)> = Some((9952, usize::MAX));
motor_tune::tunable! {
    /// World hit impulse from which SndHardImpulse plays instead of SndWeakImpulse (patch 3.0 0x5140da;
    /// the 1998 game had 16500, 0x4d83e7); the weak sound's volume is `volume x impulse / this x HIT_GAIN`
    /// (0x5140e2) [O].
    /// range: 1000..60000
    /// unit: kg m/s
    /// area: Audio/Hits
    HARD_IMPULSE: f32 = 18500.0;
    /// Level factor of the hit sounds (0x4c4900, 0x4c4904) [O].
    /// range: 0..2
    /// area: Audio/Hits
    HIT_GAIN: f32 = 0.7;
    /// Extra gain of the `ObjectEnvSound` voices over the `EnvSound` points [design choice: at the
    /// .esd volumes the passing aircraft were barely audible next to the engines].
    /// range: 0..4
    /// area: Audio/Hits
    OBJECT_GAIN: f32 = 1.0;
    /// REMASTER (#756): the speed (m/s) from which a skyway train's rumble is at full level; below it the level falls with the
    /// square root of the speed, to nothing while the train stands.
    /// range: 1..60
    /// unit: m/s
    /// area: Audio/Hits
    TRAIN_FULL_SPEED: f32 = 20.0;
    /// REMASTER (#756): the pitch of a skyway train's rumble when it has just started to roll (1 at `TRAIN_FULL_SPEED`).
    /// range: 0.3..1
    /// area: Audio/Hits
    TRAIN_PITCH_MIN: f32 = 0.75;
    /// Stereo offset of a scrape at the left (hull points 0, 3) or right of the car (0x4844f7) [O].
    /// range: 0..1
    /// area: Audio/Hits
    SCRAPE_PAN: f32 = 0.7;
    /// Overall level: the game's sample volumes go up to 1.8, so keep headroom. Read when the
    /// mixer is made.
    /// range: 0..1.5
    /// applies: restart
    /// area: Audio/Engine
    pub MASTER: f32 = 0.45;
    /// REMASTER cine: the car you hear is at full level up to this distance when the camera is
    /// outside it (the other cars: 10..100) [design choice, tuned by ear].
    /// range: 0..100
    /// unit: m
    /// area: Audio/Cine
    FOCUS_NEAR: f32 = 10.0;
    /// REMASTER cine: the car you hear is silent beyond this distance when the camera is outside it
    /// [design choice, tuned by ear].
    /// range: 1..500
    /// unit: m
    /// area: Audio/Cine
    FOCUS_FAR: f32 = 150.0;
    /// REMASTER cine: the level `place` gives a source straight ahead (spread 0.6 / 0.6), so the car
    /// you hear keeps its game level when it is close in front of the camera.
    /// range: 0.05..1
    /// area: Audio/Cine
    AHEAD_LEVEL: f32 = 0.6;
    /// REMASTER cine Doppler: the speed of sound (game units are metres).
    /// range: 50..1000
    /// unit: m/s
    /// area: Audio/Cine
    SOUND_SPEED: f32 = 343.0;
    /// REMASTER cine Doppler: the smoothing time of the approach speed.
    /// range: 0.001..1
    /// unit: s
    /// area: Audio/Cine
    DOPPLER_SMOOTH: f32 = 0.05;
    /// REMASTER cine Doppler: the lowest pitch factor.
    /// range: 0.1..1
    /// area: Audio/Cine
    DOPPLER_MIN: f32 = 0.5;
    /// REMASTER cine Doppler: the highest pitch factor.
    /// range: 1..4
    /// area: Audio/Cine
    DOPPLER_MAX: f32 = 2.0;
}

/// PATCH30 0x4b0a8c: a material sound's clip as the patch 3.0 DirectSound driver loads it (#503: the tyre, wall-hit
/// and bump sounds follow patch 3.0 whatever the install, 07-audio "Patch 3.0 car sound update"). The record's
/// `loopstart loopend` are frames cut from the sample's head and tail (each below 100 counts as 0, both are
/// clamped to the length; when the tail would reach into the head the two swap; when they cover the sample
/// exactly both become 0), and a looping record loops all that is left. Returns the clip and the tail used,
/// or None when the cuts leave nothing (the driver refuses the record).
fn trim_p30(clip: Clip, (ls, le): (usize, usize)) -> Option<(Clip, usize)> {
    let n = clip.data.len();
    let (mut ls, mut le) = (if ls < 100 { 0 } else { ls.min(n) }, if le < 100 { 0 } else { le.min(n) });
    if n - le < ls {
        std::mem::swap(&mut ls, &mut le);
    }
    if n - le == ls {
        (ls, le) = (0, 0);
    }
    if ls + le >= n {
        return None;
    }
    let data = if (ls, le) == (0, 0) { clip.data.clone() } else { std::sync::Arc::new(clip.data[ls..n - le].to_vec()) };
    Some((Clip { data, loop_points: None, ..clip }, le))
}

pub fn engine_pitch(rpm: f32) -> f32 {
    (rpm * PITCH_PER_RPM.get() + PITCH_BASE.get()).max(0.05)
}

/// The engine's on/off levels (0x483f16, 0x484645): only gason while the driving pedal P+0xf0 is
/// down; released, gason fades into gasrele (x 0.9) from 6000 to 12000 rpm. In-car both x 0.9.
// CLASSIC 0x483d4c
fn engine_levels(pedal: f32, rpm: f32, in_car: bool) -> (f32, f32) {
    let (on, off) = if pedal > 0.0 {
        (1.0, 0.0)
    } else if rpm >= 12000.0 {
        (0.0, 0.9)
    } else {
        let x = ((rpm - 6000.0) / 6000.0).max(0.0);
        (1.0 - x, 0.9 * x)
    };
    let k = if in_car { 0.9 } else { 1.0 };
    (on * k, off * k)
}

/// Volumes of `ENGINE_SAMPLES` from the levels and the loop fade `b` (0x483f85..0x48405c).
// CLASSIC 0x483d4c
fn engine_volumes(on: f32, off: f32, b: f32) -> [f32; 6] {
    let b = b.clamp(0.0, 1.0);
    let (lon, loff) = (b * on * LOOP_GAIN.get(), b * off * LOOP_GAIN.get());
    [(1.0 - b) * on, (1.0 - b) * off, lon, lon, loff, loff]
}

/// REMASTER Enhanced engine: the six engine volumes with the hard edges of `engine_levels` / `engine_volumes`
/// smoothed. Steady, it gives what they give (the pitch law and the end states are the game's); between, the pedal
/// gate and the echo channel glide, the two recordings of a fade mix in equal power (no hole in the middle), and a
/// gear change dips the level for a moment (it hides the rpm jump).
#[derive(Clone, Debug, Default)]
pub struct EngineBlend {
    /// 1 = the driving pedal is down (gason), 0 = released (the overrun mix), smoothed
    gate: f32,
    /// the echo channel `b`, smoothed
    echo: f32,
    /// the gear-change dip, 1 at the shift, decaying
    dip: f32,
    gear: usize,
    started: bool,
    /// what the last `step` mixed, for the layers (`levels`)
    out: BlendLevels,
}

/// REMASTER Enhanced engine: the levels of the last `EngineBlend::step`, before the echo split.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BlendLevels {
    /// the throttle (gason) and overrun (gasrele) levels, the in-car and gear-dip factors included
    pub on: f32,
    pub off: f32,
    /// the pedal gate (1 pressed, 0 released, glided)
    pub gate: f32,
    /// the in-car and gear-dip factors alone
    pub scale: f32,
}

/// One-pole step of `x` towards `to` over `dt` seconds with time constant `ms`.
fn glide(x: f32, to: f32, ms: f32, dt: f32) -> f32 {
    let tau = ms * 0.001;
    if tau <= 0.0 || dt <= 0.0 { if dt > 0.0 { to } else { x } } else { x + (to - x) * (1.0 - (-dt / tau).exp()) }
}

impl EngineBlend {
    /// Volumes of `ENGINE_SAMPLES` this frame (`dt` seconds after the last).
    // REMASTER
    pub fn step(&mut self, pedal: f32, rpm: f32, in_car: bool, echo: f32, gear: usize, dt: f32) -> [f32; 6] {
        let pressed = if pedal > 0.0 { 1.0 } else { 0.0 };
        let echo = echo.clamp(0.0, 1.0);
        if !self.started {
            *self = EngineBlend { gate: pressed, echo, dip: 0.0, gear, started: true, out: BlendLevels::default() };
        }
        let ms = if pressed > self.gate { PEDAL_ATTACK_MS.get() } else { PEDAL_RELEASE_MS.get() };
        self.gate = glide(self.gate, pressed, ms, dt);
        self.echo = glide(self.echo, echo, ECHO_BLEND_MS.get(), dt);
        // a shift between two forward gears dips the level; reverse (0) and the first start do not
        if gear != self.gear {
            if gear > 0 && self.gear > 0 {
                self.dip = 1.0;
            }
            self.gear = gear;
        } else {
            self.dip = glide(self.dip, 0.0, GEAR_DIP_MS.get(), dt);
        }
        // the pressed and the released levels mixed in energy
        let ((on_p, off_p), (on_r, off_r)) = (engine_levels(1.0, rpm, in_car), engine_levels(0.0, rpm, in_car));
        let g = self.gate;
        let mix = |p: f32, r: f32| (g * p * p + (1.0 - g) * r * r).sqrt();
        let (on, off) = (mix(on_p, on_r), mix(off_p, off_r));
        // centre loops against the left/right echo loops in equal power
        let (c, e) = ((self.echo * std::f32::consts::FRAC_PI_2).cos(), (self.echo * std::f32::consts::FRAC_PI_2).sin() * LOOP_GAIN.get());
        let k = 1.0 - GEAR_DIP.get().clamp(0.0, 1.0) * self.dip;
        self.out = BlendLevels { on: on * k, off: off * k, gate: g, scale: k * if in_car { 0.9 } else { 1.0 } };
        [c * on * k, c * off * k, e * on * k, e * on * k, e * off * k, e * off * k]
    }

    /// The levels the last `step` mixed (all 0 before the first).
    pub fn levels(&self) -> BlendLevels {
        self.out
    }
}

/// A 3D record's distance gain: 1 inside `min`, 0 beyond `max`, a straight line between
/// (0x484a6b..0x484bf4).
// CLASSIC 0x484a00
fn falloff(d: f32, min: f32, max: f32) -> f32 {
    if d < min {
        1.0
    } else if d > max || max <= min {
        0.0
    } else {
        1.0 - (d - min) / (max - min)
    }
}

/// Left/right levels of a 3D voice from the source's offset in the listener's frame (`x` right,
/// `z` forward; the height is dropped and the rest normalised, 0x42b610): ahead 0.6 / 0.6,
/// behind 0.36 / 0.36, beside 0.8 near and 0.16 far (0x484aae..0x484af0).
// CLASSIC 0x484a00
fn spread(x: f32, z: f32) -> (f32, f32) {
    let n = (x * x + z * z).sqrt();
    // a source at the listener [I: 0x42b610's zero vector untraced]: as if ahead
    let (x, z) = if n > 1e-4 { (x / n, z / n) } else { (0.0, 1.0) };
    let a = 0.8 + 0.2 * z;
    (a * (0.6 - 0.4 * x), a * (0.6 + 0.4 * x))
}

/// A 2D record's linear pan: the far side fades, the near side stays (0x484bfd..0x484c6d).
// CLASSIC 0x484a00
fn pan_2d(pan: f32) -> (f32, f32) {
    (if pan > 0.0 { 1.0 - pan } else { 1.0 }, if pan < 0.0 { 1.0 + pan } else { 1.0 })
}

/// The original sets each channel (clamped to 0..1, 0x484b24); our mixer takes a volume and an
/// equal-power pan. Same left/right ratio, and L = R = v gives volume v at pan 0.
fn to_mixer(l: f32, r: f32) -> (f32, f32) {
    let (l, r) = (l.clamp(0.0, 1.0), r.clamp(0.0, 1.0));
    let volume = (l * l + r * r).sqrt() * std::f32::consts::FRAC_1_SQRT_2;
    let pan = if volume > 0.0 { r.atan2(l) / std::f32::consts::FRAC_PI_4 - 1.0 } else { 0.0 };
    (volume, pan)
}

/// The sound surface: of the wheels' materials the one whose SndContact priority is the
/// highest, the first wheel on a tie (0x484117..0x484140).
// CLASSIC 0x483d4c
fn sound_surface(wheels: &[Option<usize>; 4], mats: &[motor_sim::world::Material]) -> Option<usize> {
    let prio = |m: usize| mats.get(m).and_then(|m| m.sound("contact")).map_or(0.0, |s| s.priority);
    wheels.iter().flatten().copied().fold(None, |best, m| match best {
        Some(b) if prio(m) <= prio(b) => Some(b),
        _ => Some(m),
    })
}

/// Samples under Sounds/, loaded on first use (case-insensitive paths).
pub struct Bank {
    root: PathBuf,
    clips: HashMap<String, Option<Clip>>,
}

/// A sample's key in the `Bank`: its path under Sounds/, lower case with forward slashes.
fn bank_key(rel: &str) -> String {
    rel.to_ascii_lowercase().replace('\\', "/")
}

/// Decode Sounds/`key` (None, with a message, when it is missing or bad).
fn decode_sound(root: &Path, key: &str) -> Option<Clip> {
    motor_data::fs::read(root, &format!("Sounds/{key}")).ok().and_then(|b| match wav::decode(&b) {
        Ok(c) => Some(c),
        Err(e) => {
            log::warn!(target: "audio", "sound {key}: {e}");
            None
        }
    })
}

impl Bank {
    pub fn new(root: &Path) -> Bank {
        Bank { root: root.to_path_buf(), clips: HashMap::new() }
    }

    pub fn get(&mut self, rel: &str) -> Option<Clip> {
        let key = bank_key(rel);
        if let Some(c) = self.clips.get(&key) {
            return c.clone();
        }
        let clip = decode_sound(&self.root, &key);
        self.clips.insert(key, clip.clone());
        clip
    }

    /// REMASTER Enhanced engine: the sample as a seamless loop read with the sinc kernel (built once, kept beside the original).
    pub fn get_enhanced(&mut self, rel: &str) -> Option<Clip> {
        let key = format!("{}#enhanced", bank_key(rel));
        if let Some(c) = self.clips.get(&key) {
            return c.clone();
        }
        let clip = self.get(rel).map(|c| motor_audio::resample::enhanced_loop(&c, SEAM_XFADE_MS.get(), SEAM_SEARCH_MS.get()));
        self.clips.insert(key, clip.clone());
        clip
    }

    /// REMASTER Enhanced engine (#494 phase 4): the air layer of a loop: noise with the colour and pulse of its
    /// enhanced version above `AIR_CUT_HZ`, the same length (so it plays in step with it). Built once.
    pub fn get_air(&mut self, rel: &str) -> Option<Clip> {
        let key = format!("{}#air", bank_key(rel));
        if let Some(c) = self.clips.get(&key) {
            return c.clone();
        }
        let clip = self.get_enhanced(rel).map(|c| Clip { data: std::sync::Arc::new(motor_audio::noise::noise_like(&c.data, c.rate, AIR_CUT_HZ.get(), 1)), ..c });
        self.clips.insert(key, clip.clone());
        clip
    }

    /// Take the samples a loading worker decoded (`race_sounds`); those already here stay.
    fn adopt(&mut self, clips: Vec<(String, Option<Clip>)>) {
        for (key, clip) in clips {
            self.clips.entry(key).or_insert(clip);
        }
    }
}

/// The race's one-shot and loop samples besides the engine's (the names `RaceAudio` plays).
const RACE_SAMPLES: [&str; 14] = [
    "turbo.wav", "inneen.wav", "enemyeng.wav", "eburst1.wav", "eburst2.wav", "gear3.wav", "finish2.wav", "barrel.wav", "crash2.wav", "majcrash.wav", "slide1.wav", "slidee1.wav", "slidee2.wav", "spin.wav",
];

/// #335 a race's sounds, decoded on the loading worker (`race_sounds`); `RaceAudio::adopt`
/// takes them when the race starts, so the first race frame decodes nothing.
pub struct RaceSounds {
    /// bank keys and their clips
    clips: Vec<(String, Option<Clip>)>,
}

/// The track's .esd ambience file (the .trk's EnvSoundName).
/// Music volume of the mixer's music slot (the game's CD music level, a design value shared with motorview).
pub const MUSIC_VOLUME: f32 = 1.15;

/// Index a folder of ripped CD tracks: "04 RedRock.mp3" -> 4. Any format symphonia reads.
pub fn index_music(root: &Path) -> HashMap<u32, PathBuf> {
    let mut map = HashMap::new();
    let Some(dir) = motor_data::fs::find_ci(root, "Music") else { return map };
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        let ok = p.extension().is_some_and(|x| ["mp3", "ogg", "flac", "wav"].iter().any(|k| x.eq_ignore_ascii_case(k)));
        let name = e.file_name().to_string_lossy().to_string();
        let digits: String = name.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let (true, Ok(n)) = (ok, digits.parse::<u32>()) {
            map.insert(n, p);
        }
    }
    map
}

/// The `CDTrack` of .trk `track_n` (the audio CD track its race plays), None when the .trk names none.
pub fn cd_track(root: &Path, track_n: u32) -> Option<u32> {
    let c = motor_data::fs::config(root, &format!("Game/Track{track_n}.trk")).ok()?;
    c.get("CDTrack").and_then(|e| e.f32(0)).map(|n| n as u32).filter(|&n| n > 0)
}

fn track_esd(root: &Path, track_n: u32) -> Option<motor_data::cfg::Config> {
    let esd = motor_data::fs::config(root, &format!("Game/Track{track_n}.trk")).ok().and_then(|c| c.get("EnvSoundName").and_then(|e| e.values.first().cloned()))?;
    motor_data::fs::config(root, &esd).ok()
}

/// #335 decode what a race on .trk `track_n` plays (on the loading worker): the engine (the six original
/// loops), the race samples, the
/// .esd ambience and object sounds, the track materials' sounds. `p` reports the AUDIO stage.
pub fn race_sounds(root: &Path, track_n: u32, materials: &[motor_sim::world::Material], p: &Progress) -> Result<RaceSounds, String> {
    p.set(Stage::Audio, 0.0)?;
    let mut names: Vec<String> = RACE_SAMPLES.iter().map(|s| s.to_string()).collect();
    names.extend(ENGINE_SAMPLES.iter().map(|s| s.0.to_string()));
    if let Some(cfg) = track_esd(root, track_n) {
        names.extend(cfg.all("EnvSound").filter_map(|e| e.values.first().cloned()));
        names.extend(cfg.all("ObjectEnvSound").chain(cfg.all("ObjectColSound")).filter_map(|e| e.values.get(1).cloned()));
    }
    names.extend(materials.iter().flat_map(|m| m.sounds.iter().map(|s| s.1.sample.clone())));
    let mut keys: Vec<String> = names.iter().map(|n| bank_key(n)).collect();
    keys.sort();
    keys.dedup();
    let mut clips = Vec::with_capacity(keys.len());
    for (i, key) in keys.into_iter().enumerate() {
        let clip = decode_sound(root, &key);
        clips.push((key, clip));
        p.set(Stage::Audio, (i + 1) as f32 / clips.capacity() as f32)?;
    }
    Ok(RaceSounds { clips })
}

/// Track ambience line: `EnvSound sample priority volume pitch mindistance maxdistance x y z`,
/// or one object of an `ObjectEnvSound n …` line (`prop` set: the sound follows that scene
/// object, 0x425642 registers one per object with that id).
struct EnvSound {
    voice: VoiceId,
    pos: Vec3,
    /// index into `Props::props` for an object sound
    prop: Option<usize>,
    pitch: f32,
    min: f32,
    max: f32,
    volume: f32,
    /// REMASTER (#756): the object belongs to the track's added scene: its voice follows the World fill switch (`set_extras`),
    /// is muted while the object is hidden and follows its speed (`last`: its position the frame before, `speed`: m/s, eased)
    extra: bool,
    last: Option<Vec3>,
    speed: f32,
    /// the speed level the voice was last set to (before the distance), for `--record-audio`'s report
    level: f32,
}

/// A material sound that loops while its hit lasts and plays out afterwards.
struct HitVoice {
    v: VoiceId,
    sample: String,
    p: Params,
    /// PATCH30 0x4b1921: seconds a released loop keeps looping before it is stopped (the cut tail's
    /// length at the voice's rate), and the countdown once released
    tail: f32,
    stop_in: Option<f32>,
}

/// The race's voices (built by `RaceAudio::start`).
struct Voices {
    engine: Vec<Option<VoiceId>>,
    /// REMASTER Enhanced engine: the smoothed pedal / echo / gear state of the volumes
    blend: EngineBlend,
    turbo: Option<VoiceId>,
    inside: Option<VoiceId>,
    ai: Vec<Option<VoiceId>>,
    /// REMASTER Enhanced engine layers (#494 phase 4): gason and gasrele an octave down, the air noise (Classic: none)
    body: Vec<Option<VoiceId>>,
    air: Option<VoiceId>,
    env: Vec<EnvSound>,
    /// Rain (#201): the rain loop's two voices (left, right) and its level (the track's rain intensity); none in a dry race
    rain: Vec<VoiceId>,
    /// the weather the rain voices were made for (`RaceAudio::update` follows a change: `makeitrain`)
    weather: motor_sim::Weather,
    rain_level: f32,
    /// Rain (#648): how open to the sky the listener is, 1 in the open, 0 under cover, eased; NaN until the first frame
    rain_open: f32,
    /// Thunder (#201 phase 7): the weather look's lightning rate (0 in a dry race and in light rain) and the race clock of the
    /// last frame (NaN until the first), so every clap is played once
    storm_rate: f32,
    thunder_t: f32,
    /// the other cars' slide loops (P+0xa88 of 0x483b41), by racer
    ai_slide: Vec<Option<VoiceId>>,
    /// REMASTER (#776): each racer's water sounds, whether they ran in the last frame, the random numbers of the splash
    /// variants (the car you hear, the others), the others' splash limiter, the report
    water: Vec<CarWater>,
    water_on: bool,
    water_rng: [u32; 2],
    water_limit: SplashLimit,
    water_stats: WaterStats,
    /// the tyre sound surface (a material index) and its SndSpin / SndSlide / SndContact voices
    /// (0x757078 / 0x7577a8 / 0x757a08)
    surface: Option<usize>,
    spin: Option<VoiceId>,
    slide: Option<VoiceId>,
    contact: Option<VoiceId>,
    /// slide1.wav (0x757010) and the slidee1/2 tail (0x7576e0 / 0x757744)
    slide1: Option<VoiceId>,
    tail: Option<VoiceId>,
    /// eburst1/2 (0x757280 / 0x7572e4); REMASTER the sides of a pack's pop
    burst: Vec<VoiceId>,
    /// SndScratch and SndWeakImpulse: shared looping records of 0x483d4c
    scrape: Option<HitVoice>,
    weak: Option<HitVoice>,
    /// the SndHardImpulse voice
    hard: Option<VoiceId>,
    last_gear: usize,
    last_count: i32,
    started: bool,
    last_cp: Option<(u32, u32)>,
    finished: bool,
    /// `ObjectColSound n sample priority volume pitch` of the track's .esd (0x48394c), by n
    body_hits: Vec<Option<(String, f32)>>,
    /// the shared voice of a body hit and the id it plays (0x757b40 / 0x757be8)
    body_hit: Option<(VoiceId, u16)>,
    /// 0x757bec: the alternation of 0x483390 (car-car hit, slide tail, exhaust burst)
    alt: u32,
    /// REMASTER cine Doppler: per source (racers, then `env`) the last distance and the smoothed
    /// approach speed (m/s, positive = moving away); None after a cut
    doppler: Vec<Option<(f32, f32)>>,
}

impl Voices {
    /// 0x483390: the counter steps by 0x139; its low bit picks the second of two samples.
    fn alternate(&mut self) -> bool {
        self.alt = self.alt.wrapping_add(0x139);
        self.alt & 1 == 1
    }
}

/// Where the race is heard from, per frame.
#[derive(Clone, Copy, Debug)]
pub struct Ear {
    /// the listener: the camera (view space, game z negated)
    pub cam: Camera,
    /// the car you hear (its engine, tyres, hits and cues)
    pub focus: usize,
    /// the in-car camera (0x756ce0): the car you hear is inside it
    pub in_car: bool,
    /// Rain (#201): the camera is in or on the car (in-car, bumper), so the rain outside is heard quieter
    pub enclosed: bool,
    /// REMASTER: heard by a cine camera (None: the game)
    pub cine: Option<CineEar>,
}

impl Ear {
    /// A sound at `game_pos` as this listener hears it: (volume, pan) for the mixer, `volume` at most, full up to `min`
    /// metres and silent from `max` (the other players' horns, #560; the race sound places its sources the same way).
    pub fn place(&self, game_pos: Vec3, min: f32, max: f32, volume: f32) -> (f32, f32) {
        let f = self.cam.forward();
        place_at(self.cam.pos, self.cam.right(), Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::NEG_Z), game_pos, min, max, volume)
    }
}

/// CLASSIC 0x484a00: a 3D record's (volume, pan) for our mixer, heard at `lp` (view space) facing `lf` with `lr` to the right.
fn place_at(lp: Vec3, lr: Vec3, lf: Vec3, game_pos: Vec3, min: f32, max: f32, volume: f32) -> (f32, f32) {
    let p = Vec3::new(game_pos.x, game_pos.y, -game_pos.z) - lp;
    let g = falloff(p.length(), min, max);
    let (l, r) = spread(p.dot(lr), p.dot(lf));
    to_mixer(volume * g * l, volume * g * r)
}

/// REMASTER: a cine camera's ear (20-cine "Audio"). The car you hear is placed like the other
/// cars unless the camera is inside it, the player's cues are dropped, and Doppler is optional.
#[derive(Clone, Copy, Debug)]
pub struct CineEar {
    pub doppler: bool,
    /// the camera changed this frame (the Doppler history restarts)
    pub cut: bool,
}

/// The pitch factor of a source approaching at `-v` m/s (`v` > 0: moving away).
pub fn doppler_factor(v: f32) -> f32 {
    // faster than sound towards the ear (a jump): the top of the range, not a negative pitch
    let (lo, hi) = (DOPPLER_MIN.get(), DOPPLER_MAX.get());
    (SOUND_SPEED.get() / (SOUND_SPEED.get() + v).max(1.0)).clamp(lo.min(hi), hi.max(lo))
}

/// REMASTER cine: how the car you hear sounds from the camera, applied to its voices.
#[derive(Clone, Copy, Debug)]
struct FocusMix {
    gain: f32,
    pan: f32,
    pitch: f32,
}

/// The engine-family voices `RaceAudio::engine_family` starts.
struct EngineFamily {
    engine: Vec<Option<VoiceId>>,
    turbo: Option<VoiceId>,
    inside: Option<VoiceId>,
    ai: Vec<Option<VoiceId>>,
    /// REMASTER Enhanced: the body (gason, gasrele) and air layers; none in Classic
    body: Vec<Option<VoiceId>>,
    air: Option<VoiceId>,
}

/// REMASTER/CLASSIC race sound on a mixer: the game plays it live, the cine render offline.
pub struct RaceAudio {
    audio: Audio,
    bank: Bank,
    voices: Option<Voices>,
    install: PathBuf,
    /// REMASTER cine: the car you hear, placed (None in the game: heard as the player)
    focus_mix: Option<FocusMix>,
    /// REMASTER: which engine sound the next `start` builds (the setting; Classic in the cine render)
    pub engine_sound: EngineSound,
    /// user volumes 0..1: effects, track ambience
    pub sfx: f32,
    pub amb: f32,
    /// REMASTER Acoustics (#752): the reverb of the space round the listener is on (`set_acoustics`; off in Classic and
    /// in the Cine preview and render)
    acoustics: bool,
    /// REMASTER (#756): the objects of the track's added scene are drawn (World fill on, Remaster mode), so they are heard
    /// (`set_extras`)
    extras: bool,
    /// the acoustic probe while it runs (`update` with `acoustics` and a world to cast through)
    acoustic: Option<Acoustics>,
    /// the probe's CPU time: microseconds summed and frames, this log period (`PROBE_LOG` frames) and since `new`
    probe_us: (f64, u32),
    probe_total: (f64, u32),
    /// this frame's occlusion time, added to the probe's cost
    occlude_us: f64,
}

/// REMASTER Acoustics: the frames between two lines of the probe's cost in the debug log.
const PROBE_LOG: u32 = 300;

impl RaceAudio {
    /// The default effects and ambience volumes (`sfx`, `amb`).
    pub const VOLUME: f32 = 0.8;

    pub fn new(root: &Path, audio: Audio) -> RaceAudio {
        RaceAudio {
            audio,
            bank: Bank::new(root),
            voices: None,
            install: root.to_path_buf(),
            focus_mix: None,
            engine_sound: EngineSound::Classic,
            sfx: Self::VOLUME,
            amb: Self::VOLUME,
            acoustics: false,
            extras: false,
            acoustic: None,
            probe_us: (0.0, 0),
            probe_total: (0.0, 0),
            occlude_us: 0.0,
        }
    }

    /// Take the sounds a loading worker decoded (`race_sounds`), before `start`.
    pub fn adopt(&mut self, pre: RaceSounds) {
        self.bank.adopt(pre.clips);
    }

    /// The race's voices exist (between `start` and `stop`).
    pub fn active(&self) -> bool {
        self.voices.is_some()
    }

    fn play(&mut self, rel: &str, p: Params) -> Option<VoiceId> {
        let clip = self.bank.get(rel)?;
        Some(self.audio.play(&clip, p))
    }

    /// An engine-family loop (the six engine samples, turbo, interior hum, the other cars' engine): the original
    /// clip (CLASSIC) or, with `EngineSound::Enhanced`, its seamless sinc-read version (REMASTER).
    fn play_engine(&mut self, rel: &str, p: Params) -> Option<VoiceId> {
        let clip = match self.engine_sound {
            EngineSound::Classic => self.bank.get(rel)?,
            // REMASTER: the voice glides to its per-frame volume and pitch
            EngineSound::Enhanced => Clip { glide: ENGINE_GLIDE_MS.get() * 0.001, ..self.bank.get_enhanced(rel)? },
        };
        Some(self.audio.play(&clip, p))
    }

    /// A voice of the car you hear as the camera hears it (unchanged in the game).
    fn focus(&self, p: Params) -> Params {
        match self.focus_mix {
            None => p,
            Some(m) => Params { volume: p.volume * m.gain, pan: (p.pan + m.pan).clamp(-1.0, 1.0), pitch: p.pitch * m.pitch, ..p },
        }
    }

    /// `focus` for a (volume, pan) pair.
    fn focus_vp(&self, (volume, pan): (f32, f32)) -> (f32, f32) {
        let p = self.focus(Params { volume, pan, ..Default::default() });
        (p.volume, p.pan)
    }

    /// REMASTER (#776): the water under every car in hearing: a swish loop in shallow water, a wash loop in deep water, a splash
    /// when a wheel runs into a puddle and a plunge when it runs into deep water (or lands in it). The car you hear (`ear.focus`)
    /// is heard as its engine is; the others are placed by distance and direction like theirs, with their Doppler factor (`dop`)
    /// and occlusion, and share a splash limiter (`WATER_AI_SPLASH_RATE`). The depth is the spray's (`Race::water_depth_at` at
    /// each wheel's ground), so the sound follows the drawn puddles, a replay without water drag too. Only in a wet race in the
    /// Remaster mode (`fx.remaster`, which draws the puddles): otherwise no water voice exists, so Classic and dry races sound as
    /// before, bit for bit.
    fn water_sounds(&mut self, ra: &mut Voices, sess: &Session, ear: &Ear, dop: &[f32], dt: f32) {
        let race = &sess.race;
        if !(sess.fx.remaster && race.world.wet) {
            if std::mem::take(&mut ra.water_on) {
                for w in &mut ra.water {
                    self.stop_water(w);
                }
            }
            return;
        }
        ra.water_on = true;
        let (inside, inside_lp) = if ear.enclosed { (WATER_INSIDE.get(), WATER_INSIDE_LP_HZ.get()) } else { (1.0, 0.0) };
        let cut = ear.cine.is_some_and(|c| c.cut);
        let gap = WATER_SPLASH_GAP.get();
        let set = water_set();
        ra.water_limit.refill(WATER_AI_SPLASH_RATE.get(), dt);
        let mut others: Vec<Splash> = Vec::new();
        let Voices { water, water_rng, water_stats, water_limit, .. } = ra;
        for (i, (rc, w)) in race.racers.iter().zip(water.iter_mut()).enumerate() {
            let focus = i == ear.focus;
            let near = || Vec3::new(rc.car.pos.x, rc.car.pos.y, -rc.car.pos.z).distance(ear.cam.pos) < CAR_FAR;
            if !focus && (rc.absent() || !near()) {
                self.stop_water(w);
                continue;
            }
            let wading = Wading::of(race, &rc.car);
            let fire = w.trigger(wading.shallow, wading.deep, cut, wading.speed > 0.0, gap, dt);
            // a splash's level and pitch from the car's speed
            let hit = fire.map(|(plunge, k)| {
                let level = if plunge { WATER_PLUNGE_LEVEL.get() } else { WATER_SPLASH_LEVEL.get() };
                (plunge, k, level * (0.2 + 0.8 * wading.speed), 0.92 + 0.16 * wading.speed)
            });
            if focus {
                water_stats.deepest = water_stats.deepest.max(wading.depth);
                water_stats.swish_s += if wading.swish.0 > 0.02 { dt } else { 0.0 };
                water_stats.wash_s += if wading.wash.0 > 0.02 { dt } else { 0.0 };
                let tone = (inside_lp > 0.0).then(|| Tone { low_pass: inside_lp, ..Default::default() });
                for (slot, quiet, clip, (volume, pitch)) in [(&mut w.swish, 0, &set.swish, wading.swish), (&mut w.wash, 1, &set.wash, wading.wash)] {
                    let p = self.focus(Params { volume: volume * inside, pitch, pan: 0.0, looping: true });
                    self.water_loop(slot, &mut w.quiet[quiet], clip, p, tone, dt);
                }
                let Some((plunge, k, level, pitch)) = hit else { continue };
                // the wheel's side: FL and BL a little to the left
                let pan = if matches!(k, 0 | 3) { -0.25 } else { 0.25 };
                let p = self.focus(Params { volume: (level * inside).min(1.0), pitch, pan, looping: false });
                self.water_splash(&mut water_rng[0], &Splash { plunge, volume: p.volume, pan: p.pan, pitch: p.pitch, tone, send: 1.0 });
                if plunge {
                    water_stats.plunges += 1;
                } else {
                    water_stats.splashes += 1;
                }
            } else {
                // REMASTER Acoustics (#752): a car the world hides from the ear is quieter and duller; with the bus on the
                // filter is always in, as for its engine
                let (hide, hidden_lp) = self.muffled(i);
                let low_pass = lower_corner(hidden_lp, inside_lp);
                let tone = (self.acoustic.is_some() || low_pass > 0.0).then(|| Tone { low_pass, ..Default::default() });
                let level = WATER_AI_LEVEL.get() * inside;
                let heard = |volume: f32| {
                    let (volume, pan) = ear.place(rc.car.pos, CAR_NEAR, CAR_FAR, volume * level);
                    (volume * hide, pan)
                };
                let mut loudest = 0.0f32;
                for (slot, quiet, clip, (volume, pitch)) in [(&mut w.swish, 0, &set.swish, wading.swish), (&mut w.wash, 1, &set.wash, wading.wash)] {
                    let (volume, pan) = heard(volume);
                    loudest = loudest.max(volume);
                    self.water_loop(slot, &mut w.quiet[quiet], clip, Params { volume, pitch: pitch * dop[i], pan, looping: true }, tone, dt);
                }
                water_stats.other_loop_s += if loudest > 0.02 { dt } else { 0.0 };
                let Some((plunge, _, level, pitch)) = hit else { continue };
                let (volume, pan) = heard(level);
                if volume >= WATER_AI_FLOOR {
                    others.push(Splash { plunge, volume, pan, pitch: pitch * dop[i], tone, send: 1.0 / hide.max(1e-3) });
                }
            }
        }
        others.sort_by(|a, b| b.volume.total_cmp(&a.volume));
        for s in others {
            if !water_limit.take(s.volume) {
                water_stats.other_held += 1;
                continue;
            }
            self.water_splash(&mut water_rng[1], &s);
            if s.plunge {
                water_stats.other_plunges += 1;
            } else {
                water_stats.other_splashes += 1;
            }
        }
    }

    /// Water (#776): play a splash or a plunge: a variant and its own pitch (0.85..1.15) from `rng`.
    fn water_splash(&mut self, rng: &mut u32, s: &Splash) {
        *rng ^= *rng << 13;
        *rng ^= *rng >> 17;
        *rng ^= *rng << 5;
        let r = *rng;
        let set = water_set();
        let clip = if s.plunge { &set.plunge[(r & 1) as usize] } else { &set.splash[(r & 3) as usize] };
        let pitch = s.pitch * (0.85 + 0.3 * ((r >> 8) & 0xff) as f32 / 255.0);
        let v = self.audio.play(clip, Params { volume: s.volume.min(1.0) * self.sfx, pitch, pan: s.pan, looping: false });
        self.audio.set_tone(v, s.tone);
        if self.send_level().is_some() {
            self.audio.set_send(v, s.send);
        }
    }

    /// Water (#776): a car out of hearing (or the water off): its loops stop, its triggers start unprimed.
    fn stop_water(&self, w: &mut CarWater) {
        self.stop_slot(&mut w.swish);
        self.stop_slot(&mut w.wash);
        w.primed = false;
    }

    /// Water (#776): keep a car's water loop at `p` (volume before the effects volume); it starts when it has a level and
    /// stops after `WATER_QUIET_S` without one.
    fn water_loop(&mut self, slot: &mut Option<VoiceId>, quiet: &mut f32, clip: &Clip, p: Params, tone: Option<Tone>, dt: f32) {
        *quiet = if p.volume > 1e-3 { 0.0 } else { *quiet + dt };
        if *quiet > WATER_QUIET_S {
            self.stop_slot(slot);
            return;
        }
        if slot.is_none() && p.volume <= 1e-3 {
            return;
        }
        self.keep_with(slot, |_| Some(clip.clone()), p);
        if let Some(v) = *slot {
            self.audio.set_tone(v, tone);
        }
    }

    /// Keep a material sound looping at `want` = (volume, pan) while its hit lasts; without one
    /// the loop bit is cleared (`and 0xfe` on the record's flags) and the sample plays out.
    /// `looping` false = a one-shot started when not playing, its level followed while it plays
    /// (PATCH30 0x4b6f2b: the weak impulse). PATCH30 0x4b1921: a released loop goes on looping for
    /// its cut tail's length, then stops.
    fn drive_hit_loop(&mut self, slot: &mut Option<HitVoice>, snd: Option<&MatSound>, want: Option<(f32, f32)>, looping: bool, dt: f32) {
        let playing = slot.as_ref().is_some_and(|h| self.audio.with(|m| m.is_playing(h.v)));
        if !playing {
            *slot = None;
        }
        match (want, snd) {
            (Some((volume, pan)), Some(snd)) => {
                let p = Params { volume: volume.min(1.0), pitch: snd.pitch.max(0.1), pan, looping };
                // another material's sample replaces the record's (stopped first, 0x484d78)
                if slot.as_ref().is_some_and(|h| h.sample != snd.sample) {
                    if let Some(h) = slot.take() {
                        self.audio.stop(h.v);
                    }
                }
                if let Some(h) = slot {
                    h.p = p;
                    h.stop_in = None;
                    self.audio.set(h.v, Params { volume: p.volume * self.sfx, ..p });
                } else if let Some((clip, tail)) = self.mat_clip(snd) {
                    let tail = tail as f32 / (clip.rate.max(1) as f32 * p.pitch);
                    let v = self.audio.play(&clip, Params { volume: p.volume * self.sfx, ..p });
                    *slot = Some(HitVoice { v, sample: snd.sample.clone(), p, tail, stop_in: None });
                }
            }
            _ => {
                if let Some(h) = slot {
                    if h.p.looping {
                        let left = h.stop_in.get_or_insert(h.tail);
                        *left -= dt;
                        if *left <= 0.0 {
                            self.audio.stop(h.v);
                            *slot = None;
                        }
                    }
                }
            }
        }
    }

    /// A material record's clip, cut as the patch 3.0 driver loads it (`trim_p30`); the second value is the
    /// cut tail in frames.
    fn mat_clip(&mut self, snd: &MatSound) -> Option<(Clip, usize)> {
        trim_p30(self.bank.get(&snd.sample)?, snd.trim)
    }

    /// Keep a looping record going at `p` (0x484cf0: started when it does not play, else updated),
    /// at the effects volume; volumes above 1 are clamped like the voice update (0x484b24).
    fn keep(&mut self, slot: &mut Option<VoiceId>, rel: &str, loop_points: Option<(usize, usize)>, p: Params) {
        self.keep_with(slot, |a| a.bank.get(rel).map(|clip| Clip { loop_points, ..clip }), p);
    }

    /// `keep` for a material record (`mat_clip`).
    fn keep_mat(&mut self, slot: &mut Option<VoiceId>, snd: &MatSound, p: Params) {
        self.keep_with(slot, |a| a.mat_clip(snd).map(|(clip, _)| clip), p);
    }

    fn keep_with(&mut self, slot: &mut Option<VoiceId>, clip: impl FnOnce(&mut Self) -> Option<Clip>, p: Params) {
        let p = Params { volume: p.volume.min(1.0) * self.sfx, ..p };
        match *slot {
            Some(v) if self.audio.with(|m| m.is_playing(v)) => self.audio.set(v, p),
            _ => *slot = clip(self).map(|clip| self.audio.play(&clip, p)),
        }
    }

    /// Stop a record's voice (0x484d78).
    fn stop_slot(&self, slot: &mut Option<VoiceId>) {
        if let Some(v) = slot.take() {
            self.audio.stop(v);
        }
    }

    /// A sound effect, at the effects volume.
    fn one_shot(&mut self, rel: &str, volume: f32) {
        let volume = volume * self.sfx;
        self.play(rel, Params { volume, ..Default::default() });
    }

    /// Update a sound-effect voice, at the effects volume.
    fn set(&self, v: Option<VoiceId>, p: Params) {
        if let Some(v) = v {
            self.audio.set(v, Params { volume: p.volume * self.sfx, ..p });
        }
    }
    /// The engine's voices: the original six loops (CLASSIC, 0x483630..).
    fn engine_voices(&mut self) -> Vec<Option<VoiceId>> {
        let looped = |pan: f32| Params { volume: 0.0, pitch: 1.0, pan, looping: true };
        ENGINE_SAMPLES.iter().map(|&(n, _, pan)| self.play_engine(n, looped(pan))).collect()
    }

    /// The engine-family voices: the engine's six, turbo, interior hum, an `enemyeng` for each of `n` cars, and with
    /// Enhanced the layers (#494 phase 4).
    fn engine_family(&mut self, n: usize) -> EngineFamily {
        let looped = |pan: f32| Params { volume: 0.0, pitch: 1.0, pan, looping: true };
        let engine = self.engine_voices();
        let turbo = self.play_engine("turbo.wav", looped(0.0));
        let inside = self.play_engine("inneen.wav", looped(0.0));
        // one for every car: the followed one is muted, and F4 changes which that is
        let ai = (0..n).map(|_| self.play_engine("enemyeng.wav", looped(0.0))).collect();
        // REMASTER Enhanced: gason and gasrele again for the octave-down body, and gason's air, started with the
        // engine so the air pulses in step with gason (the same length, start and pitch)
        let (body, air) = match self.engine_sound {
            EngineSound::Classic => (Vec::new(), None),
            EngineSound::Enhanced => {
                let body = ["gason.wav", "gasrele.wav"].iter().map(|n| self.play_engine(n, looped(0.0))).collect();
                let air = self.bank.get_air("gason.wav").map(|clip| self.audio.play(&Clip { glide: ENGINE_GLIDE_MS.get() * 0.001, ..clip }, looped(0.0)));
                (body, air)
            }
        };
        EngineFamily { engine, turbo, inside, ai, body, air }
    }

    /// REMASTER: switch the engine sound (the menu row, F9). During a race the engine-family voices are played
    /// again from the other clips; the race and every other voice go on.
    pub fn set_engine_sound(&mut self, e: EngineSound) {
        if e == self.engine_sound {
            return;
        }
        self.engine_sound = e;
        let Some(mut ra) = self.voices.take() else { return };
        for v in ra.engine.iter().chain(ra.ai.iter()).chain(ra.body.iter()).chain([&ra.turbo, &ra.inside, &ra.air]).flatten() {
            self.audio.stop(*v);
        }
        let f = self.engine_family(ra.ai.len());
        (ra.engine, ra.turbo, ra.inside, ra.ai, ra.body, ra.air) = (f.engine, f.turbo, f.inside, f.ai, f.body, f.air);
        ra.blend = EngineBlend::default();
        self.voices = Some(ra);
    }

    /// REMASTER Acoustics (#752): switch the reverb of the space round the listener (the Sound row, F9: Classic forces it
    /// off). Off, the bus is let go (a ringing tail fades within a block) and no voice is sent to it again, so the mix
    /// is the dry one, bit for bit.
    pub fn set_acoustics(&mut self, on: bool) {
        if on == self.acoustics {
            return;
        }
        self.acoustics = on;
        if !on && self.acoustic.take().is_some() {
            self.audio.set_env(None);
        }
    }

    /// REMASTER (#756): hear the objects of the track's added scene (Atlantika's trains) while they are drawn: the World fill
    /// on in the Remaster mode (as `Scene` gates them). Off by default, so Classic is silent and bit for bit as before.
    pub fn set_extras(&mut self, on: bool) {
        self.extras = on;
    }

    /// REMASTER Acoustics: the send level for a sound started outside `update` (the horns), None while the bus is off.
    pub fn send_level(&self) -> Option<f32> {
        self.acoustic.as_ref().map(|_| 1.0)
    }

    /// REMASTER Acoustics: the space the listener of the last frame was in (None while the bus is off).
    pub fn acoustic_space(&self) -> Option<Space> {
        self.acoustic.as_ref().and_then(|a| a.space().copied())
    }

    /// REMASTER Acoustics (#752): how hidden each racer's car was from the ear of the last frame (0 clear .. 1 behind
    /// the world; None: not heard, as the car you hear). Empty while the bus is off.
    pub fn occlusion(&self) -> &[Option<f32>] {
        self.acoustic.as_ref().map_or(&[], |a| a.occlusion())
    }

    /// REMASTER Acoustics: what the world's occlusion does to racer `i`'s sound, (volume factor, low-pass Hz or 0);
    /// (1, 0) while the bus is off, so every other path is unchanged.
    fn muffled(&self, i: usize) -> (f32, f32) {
        muffle(self.occlusion().get(i).copied().flatten().unwrap_or(0.0))
    }

    /// REMASTER Acoustics (#754): what the world's occlusion does to a horn pressed by racer `i` now, (volume factor,
    /// low-pass Hz), taken at the press. None while the bus is off or for the car you hear, so those paths stay as they were.
    /// A car within the engine's 100 m has its eased occlusion; a horn carries further (`HORN_FAR`), so a car beyond that
    /// gets one cast of its own (the same four rays).
    pub fn horn_muffle(&self, sess: &Session, ear: &Ear, i: usize) -> Option<(f32, f32)> {
        let src = sess.acoustic_source().filter(|_| self.acoustics && self.acoustic.is_some())?;
        let rc = sess.race.racers.get(i).filter(|_| i != ear.focus)?;
        let occ = self.occlusion().get(i).copied().flatten().unwrap_or_else(|| {
            let p = Vec3::new(rc.car.pos.x, rc.car.pos.y + CAR_AIM, -rc.car.pos.z);
            crate::acoustics::blocked(&|o, d, m| src.world.cast_front(o, d, m), ear.cam.pos, p)
        });
        Some(muffle(occ))
    }

    /// REMASTER Acoustics (#752 phase 3): cast the occlusion rays from the ear to every other car within hearing.
    fn occlude(&mut self, sess: &Session, ear: &Ear, dt: f32) {
        self.occlude_us = 0.0;
        let Some(src) = sess.acoustic_source().filter(|_| self.acoustics) else { return };
        let t0 = std::time::Instant::now();
        let cars: Vec<Option<Vec3>> = (sess.race.racers.iter().enumerate())
            .map(|(i, rc)| {
                let p = Vec3::new(rc.car.pos.x, rc.car.pos.y + CAR_AIM, -rc.car.pos.z);
                (i != ear.focus && !rc.absent() && p.distance(ear.cam.pos) < CAR_FAR).then_some(p)
            })
            .collect();
        let cut = ear.cine.is_some_and(|c| c.cut);
        self.acoustic.get_or_insert_with(Acoustics::new).occlude(&|o, d, m| src.world.cast_front(o, d, m), ear.cam.pos, &cars, cut, dt);
        self.occlude_us = t0.elapsed().as_secs_f64() * 1e6;
    }

    /// Rain (#201): a wet race's rain loop, at the track's intensity (`weather.rs`): its voices (none in a dry race), the
    /// level and the lightning rate. Silent until `update` sets them.
    fn rain_voices(&self, track_n: u32, w: motor_sim::Weather) -> (Vec<VoiceId>, f32, f32) {
        let mut rain = Vec::new();
        let look = crate::weather::look(&self.install, track_n, w);
        let rain_level = look.map_or(0.0, |w| w.intensity.clamp(0.0, 1.0));
        let storm_rate = look.map_or(0.0, |w| w.lightning.max(0.0));
        if let Some(clips) = rain_clips().filter(|_| w.wet()) {
            for (clip, side) in clips.iter().zip([-1.0, 1.0]) {
                rain.push(self.audio.play(clip, Params { volume: 0.0, pitch: 1.0, pan: side * RAIN_WIDTH.get(), looping: true }));
            }
        }
        (rain, rain_level, storm_rate)
    }

    /// REMASTER (#756): the voices of the track's added scene (`motor_sim::props::extra_esd`): one per added object whose
    /// `ObjEdgeColor` id an `ObjectEnvSound` line of the added `.esd` names, playing an embedded sound. Made once, silent
    /// until `update` lets them be heard (the World fill switch is `set_extras`, so F9 never makes or drops a voice).
    fn extra_voices(&mut self, track_n: u32, race: &Race, env: &mut Vec<EnvSound>) {
        let Some(text) = motor_sim::props::extra_esd(&format!("Tracks\\Track{track_n}")) else { return };
        let cfg = motor_data::cfg::Config::parse(text.as_bytes());
        for e in cfg.all("ObjectEnvSound") {
            let f = |i: usize| e.f32(i).unwrap_or(0.0);
            let (Some(id), Some(clip)) = (e.f32(0), e.values.get(1).and_then(|n| embedded_sound(n))) else { continue };
            let pitch = if f(4) > 0.0 { f(4) } else { 1.0 };
            let props = &race.props;
            for (i, _) in props.props.iter().enumerate().filter(|(_, p)| props.meshes[p.mesh].extra && p.env_sound != 0 && p.env_sound as f32 == id) {
                let voice = self.audio.play(clip, Params { volume: 0.0, pitch, pan: 0.0, looping: true });
                env.push(EnvSound { voice, pos: Vec3::ZERO, prop: Some(i), pitch, min: f(5), max: f(6).max(f(5) + 1.0), volume: f(3), extra: true, last: None, speed: 0.0, level: 0.0 });
            }
        }
    }

    /// Start the race's voices for .trk `track_n`.
    pub fn start(&mut self, track_n: u32, race: &Race) {
        let n = race.racers.len();
        let EngineFamily { engine, turbo, inside, ai, body, air } = self.engine_family(n);
        // track ambience from the .trk's EnvSoundName file
        let mut env = Vec::new();
        let mut body_hits = vec![None; 16];
        if let Some(cfg) = track_esd(&self.install, track_n) {
            for e in cfg.all("EnvSound") {
                let f = |i: usize| e.f32(i).unwrap_or(0.0);
                let Some(sample) = e.values.first().cloned() else { continue };
                // pitch 0 in the .esd files = the sample's own rate [I: DirectSound frequency 0]
                let pitch = if f(3) > 0.0 { f(3) } else { 1.0 };
                if let Some(voice) = self.play(&sample, Params { volume: 0.0, pitch, pan: 0.0, looping: true }) {
                    env.push(EnvSound { voice, pos: Vec3::new(f(6), f(7), f(8)), prop: None, pitch, min: f(4), max: f(5).max(f(4) + 1.0), volume: f(2), extra: false, last: None, speed: 0.0, level: 0.0 });
                }
            }
            // ObjectEnvSound n sample priority volume pitch mindistance maxdistance: one voice
            // for every scene object whose ObjEdgeColor id is n (aircraft, trains, helicopters)
            let props = &race.props.props[..];
            for e in cfg.all("ObjectEnvSound") {
                let f = |i: usize| e.f32(i).unwrap_or(0.0);
                let (Some(id), Some(sample)) = (e.f32(0), e.values.get(1)) else { continue };
                let pitch = if f(4) > 0.0 { f(4) } else { 1.0 };
                for (i, _) in props.iter().enumerate().filter(|(_, p)| p.env_sound != 0 && p.env_sound as f32 == id && !race.props.meshes[p.mesh].extra) {
                    if let Some(voice) = self.play(sample, Params { volume: 0.0, pitch, pan: 0.0, looping: true }) {
                        env.push(EnvSound { voice, pos: Vec3::ZERO, prop: Some(i), pitch, min: f(5), max: f(6).max(f(5) + 1.0), volume: f(3), extra: false, last: None, speed: 0.0, level: 0.0 });
                    }
                }
            }
            for e in cfg.all("ObjectColSound") {
                let slot = e.f32(0).map_or(16, |n| n as usize);
                if let (Some(sample), Some(entry)) = (e.values.get(1), body_hits.get_mut(slot)) {
                    *entry = Some((sample.clone(), e.f32(4).unwrap_or(0.0)));
                }
            }
        }
        self.extra_voices(track_n, race, &mut env);
        let (rain, rain_level, storm_rate) = self.rain_voices(track_n, race.weather());
        self.voices = Some(Voices {
            engine,
            blend: EngineBlend::default(),
            turbo,
            inside,
            ai,
            body,
            air,
            env,
            rain,
            weather: race.weather(),
            rain_level,
            rain_open: f32::NAN,
            storm_rate,
            thunder_t: f32::NAN,
            ai_slide: vec![None; n],
            water: (0..n).map(|_| CarWater::default()).collect(),
            water_on: false,
            water_rng: [0x7a7e_2776, 0x5ea5_2776],
            water_limit: SplashLimit(WATER_AI_BURST),
            water_stats: WaterStats::default(),
            surface: None,
            spin: None,
            slide: None,
            contact: None,
            slide1: None,
            tail: None,
            burst: Vec::new(),
            scrape: None,
            weak: None,
            hard: None,
            last_gear: 1,
            last_count: 4,
            started: false,
            last_cp: None,
            finished: false,
            body_hits,
            body_hit: None,
            alt: 0,
            doppler: Vec::new(),
        });
    }

    /// Stop every voice of the mixer (music too) and forget the race.
    pub fn stop(&mut self) {
        self.audio.with(|m| m.stop_all());
        self.voices = None;
        if self.acoustic.take().is_some() {
            self.audio.set_env(None);
        }
    }

    /// Rain (#648): how open to the sky the listener of the last frame was (1 in the open, 0 under cover); None without a rain loop
    pub fn rain_open(&self) -> Option<f32> {
        self.voices.as_ref().filter(|v| !v.rain.is_empty() && !v.rain_open.is_nan()).map(|v| v.rain_open)
    }

    /// REMASTER (#776): what the water sounds did since `start`, for `--record-audio`; None without a race.
    pub fn water_stats(&self) -> Option<WaterStats> {
        self.voices.as_ref().map(|v| v.water_stats)
    }

    /// REMASTER (#756): the speed level (0..1) each added object's voice (a skyway train) was set to in the last frame, for
    /// `--record-audio`'s report; empty without such voices.
    pub fn extra_levels(&self) -> Vec<f32> {
        self.voices.as_ref().map_or_else(Vec::new, |v| v.env.iter().filter(|e| e.extra).map(|e| e.level).collect())
    }

    /// Mute the race (paused, frozen) without losing its voices.
    pub fn silence(&self) {
        let Some(ra) = &self.voices else { return };
        let mute = Params { volume: 0.0, looping: true, ..Default::default() };
        for v in ra.engine.iter().chain(ra.ai.iter()).chain(ra.body.iter()).chain([&ra.turbo, &ra.inside, &ra.air, &ra.scrape.as_ref().map(|h| h.v), &ra.weak.as_ref().map(|h| h.v), &ra.hard]).flatten() {
            self.audio.set(*v, mute);
        }
        for e in &ra.env {
            self.audio.set(e.voice, mute);
        }
        for v in &ra.rain {
            self.audio.set(*v, mute);
        }
        let tyres = [ra.spin, ra.slide, ra.contact, ra.slide1, ra.tail];
        for v in ra.ai_slide.iter().chain(tyres.iter()).flatten().chain(&ra.burst) {
            self.audio.set(*v, mute);
        }
        for v in ra.water.iter().flat_map(|w| [w.swish, w.wash]).flatten() {
            self.audio.set(v, mute);
        }
    }

    /// Per frame, after the race stepped `dt`.
    pub fn update(&mut self, sess: &Session, ear: &Ear, dt: f32) {
        let Some(mut ra) = self.voices.take() else { return };
        let race = &sess.race;
        // the weather changed in a running race (the cheat `makeitrain`): the rain loop and the thunder follow it
        if race.weather() != ra.weather {
            for v in std::mem::take(&mut ra.rain) {
                self.audio.stop(v);
            }
            (ra.rain, ra.rain_level, ra.storm_rate) = self.rain_voices(race.track, race.weather());
            (ra.weather, ra.rain_open, ra.thunder_t) = (race.weather(), f32::NAN, f32::NAN);
        }
        let me = &race.racers[ear.focus];
        let t = &me.telemetry;
        // listener: the camera (view space; game positions convert with z negated, 0x485168)
        let (lp, lr) = (ear.cam.pos, ear.cam.right());
        let lf = {
            let f = ear.cam.forward();
            Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::NEG_Z)
        };
        let place = |game_pos: Vec3, min: f32, max: f32, volume: f32| -> (f32, f32) { place_at(lp, lr, lf, game_pos, min, max, volume) };
        // 0x756ce0: the in-car camera (0x4b7b10, set with the listener at 0x483b20)
        let in_car = ear.in_car;
        // REMASTER cine: Doppler factors per source (racers, then env) from the change of distance
        let n_src = race.racers.len() + ra.env.len();
        let dop: Vec<f32> = match ear.cine {
            Some(c) if c.doppler => {
                if c.cut || ra.doppler.len() != n_src {
                    ra.doppler = vec![None; n_src];
                }
                let k = 1.0 - (-dt.max(1e-6) / DOPPLER_SMOOTH.get().max(1e-4)).exp();
                let racers = race.racers.iter().map(|rc| rc.car.pos);
                let env = ra.env.iter().map(|e| e.prop.and_then(|i| race.props.props.get(i)).map_or(e.pos, |p| p.pose.pos));
                racers.chain(env).zip(ra.doppler.iter_mut()).map(|(pos, h)| {
                    let d = (Vec3::new(pos.x, pos.y, -pos.z) - lp).length();
                    let v = match *h {
                        Some((d0, v0)) if dt > 0.0 => v0 + ((d - d0) / dt - v0) * k,
                        Some((_, v0)) => v0,
                        None => 0.0,
                    };
                    *h = Some((d, v));
                    doppler_factor(v)
                }).collect()
            }
            _ => vec![1.0; n_src],
        };
        self.focus_mix = match ear.cine {
            None => None,
            Some(_) => {
                let (gain, pan) = if in_car { (1.0, 0.0) } else { place(me.car.pos, FOCUS_NEAR.get(), FOCUS_FAR.get(), 1.0) };
                let gain = if in_car { 1.0 } else { gain / AHEAD_LEVEL.get().max(0.01) };
                Some(FocusMix { gain, pan, pitch: if in_car { 1.0 } else { dop[ear.focus] } })
            }
        };

        // ---- engine: six samples at one rpm pitch (0x483efe..0x48405c) [CLASSIC]
        // `b` = the echo channel of the centreline at the heard car's arc (0x425bab -> P+0xc28, 07-audio 7.2) [O]
        // REMASTER Acoustics (#752): with `ECHO_LOOPS_WITH_REVERB` off the reverb alone makes the tunnel sound
        let reverb_only = self.acoustics && sess.acoustic_source().is_some() && !ECHO_LOOPS_WITH_REVERB.get();
        let echo = if reverb_only { 0.0 } else { race.line.echo_at(me.progress.s) };
        let pitch = engine_pitch(t.rpm);
        let vols = match self.engine_sound {
            EngineSound::Classic => {
                let (on, off) = engine_levels(me.car.pedal, t.rpm, in_car);
                engine_volumes(on, off, echo)
            }
            // REMASTER: the same levels, glided (#494 phase 2)
            EngineSound::Enhanced => ra.blend.step(me.car.pedal, t.rpm, in_car, echo, t.gear, dt),
        };
        // REMASTER Enhanced: the heard car's character (pitch, level, tone); CLASSIC: x 1 changes nothing
        let ch = match self.engine_sound {
            EngineSound::Classic => None,
            EngineSound::Enhanced => Some(character(me.car_id)),
        };
        let (cp, cl) = ch.map_or((1.0, 1.0), |c| (c.pitch, c.level()));
        for (k, v) in ra.engine.iter().enumerate() {
            let (_, base, pan) = ENGINE_SAMPLES[k];
            self.set(*v, self.focus(Params { volume: vols[k] * base * 0.5 * cl, pitch: pitch * cp, pan, looping: true }));
            if let (Some(c), Some(v)) = (ch, v) {
                self.audio.set_tone(*v, Some(c.tone()));
            }
        }
        // REMASTER Enhanced (#494 phase 4): the layers under the engine of the car you hear, with its character. The
        // body is the throttle / overrun recording an octave down at its level (before the echo split, so it stays in
        // the echo zones); the air is gason's noise at gason's pitch, louder with the revs and the pedal
        if let Some(c) = ch {
            let lv = ra.blend.levels();
            let ep = pitch * cp;
            let (bg, body_tone) = (db_gain(BODY_DB.get() + c.body_db), Tone { low_pass: BODY_LP_HZ.get(), high_pass: BODY_HP_HZ, ..c.tone() });
            for (k, v) in ra.body.iter().enumerate() {
                let level = if k == 0 { lv.on } else { lv.off };
                self.set(*v, self.focus(Params { volume: level * ENGINE_SAMPLES[k].1 * 0.5 * cl * bg, pitch: ep * 0.5, pan: 0.0, looping: true }));
                if let Some(v) = v {
                    self.audio.set_tone(*v, Some(body_tone));
                }
            }
            let (idle, off) = (AIR_IDLE.get().clamp(0.0, 1.0), AIR_OFF.get().clamp(0.0, 1.0));
            let revs = idle + (1.0 - idle) * (t.rpm / 12000.0).clamp(0.0, 1.0);
            let pedal = off + (1.0 - off) * lv.gate;
            let volume = db_gain(AIR_DB.get() + c.air_db) * revs * pedal * lv.scale * ENGINE_SAMPLES[0].1 * 0.5 * cl;
            self.set(ra.air, self.focus(Params { volume, pitch: ep, pan: 0.0, looping: true }));
            if let Some(v) = ra.air {
                // the car's rasp shelf colours its air, its body shelf does not
                self.audio.set_tone(v, Some(Tone { high_pass: AIR_HP_HZ.get(), low_db: 0.0, ..c.tone() }));
            }
        }
        let rpm = t.rpm;
        // turbo whine: volume rpm*5.3e-5 - 0.3, pitch rpm*1.1e-4 + 0.1 (0x484063)
        self.set(ra.turbo, self.focus(Params { volume: (rpm * 5.3e-5 - 0.3).clamp(0.0, 1.0) * 0.6, pitch: rpm * 1.1e-4 + 0.1, pan: 0.0, looping: true }));
        // interior hum, in-car only: volume 0.25 * (1 - 0.3 b), pitch rpm * 2.628e-5 + 0.9 (0x4840b0)
        let hum = if in_car { 0.25 * (1.0 - 0.3 * echo) } else { 0.0 };
        self.set(ra.inside, Params { volume: hum, pitch: rpm * 2.628e-5 + 0.9, pan: 0.0, looping: true });
        // overrun backfire: one of eburst1/2 (0.9, 0x4837b0) while P+0xb0 is set and neither plays (0x4840f6)
        if me.car.overrun && !ra.burst.iter().any(|&v| self.audio.with(|m| m.is_playing(v))) {
            let name = if ra.alternate() { "eburst2.wav" } else { "eburst1.wav" };
            ra.burst = self.play(name, self.focus(Params { volume: 0.9 * self.sfx, ..Default::default() })).into_iter().collect();
        }

        // ---- other cars (0x4845e5): enemyeng and the slide loop, both 3D records of 0x483b41
        // Every racer but the followed one, a network car too (#7 decision 11, design choice: the original silences its
        // remote cars, 0x483dd1, 07-audio 7.2): a network car's rpm comes from its owner's samples, the other drivers of a
        // weekly run too (#578, decided with the user 2026-11-20), but not its empty seats (`Racer::absent`). Ghost cars
        // (and a run's best-lap ghosts) are not racers here, so they stay out of this loop
        // REMASTER Acoustics (#752 phase 3): a car the world hides from the ear is quieter and duller
        self.occlude(sess, ear, dt);
        for (i, rc) in race.racers.iter().enumerate() {
            let silent = i == ear.focus || rc.absent();
            let (volume, pan) = if silent { (0.0, 0.0) } else { place(rc.car.pos, CAR_NEAR, CAR_FAR, 0.6) };
            let (hide, low_pass) = self.muffled(i);
            // the occlusion's low-pass on top of the voice's own tone; with the bus on the filter is always in (flat
            // when clear, which passes the signal bit for bit), so it never switches in or out under a playing voice
            let dull = |tone: Option<Tone>| if self.acoustic.is_some() { Some(Tone { low_pass, ..tone.unwrap_or_default() }) } else { tone };
            if let Some(v) = ra.ai.get(i).copied().flatten() {
                // REMASTER Enhanced: each car's own character
                let ch = (self.engine_sound == EngineSound::Enhanced).then(|| character(rc.car_id));
                let (cp, cl) = ch.map_or((1.0, 1.0), |c| (c.pitch, c.level()));
                self.audio.set(v, Params { volume: volume * self.sfx * cl * hide, pitch: (rc.telemetry.rpm * AI_PITCH_PER_RPM.get() + PITCH_BASE.get()).max(0.05) * dop[i] * cp, pan, looping: true });
                self.audio.set_tone(v, dull(ch.map(|c| c.tone())));
            }
            let slide_tone = dull(None);
            // spin.wav from 36102, pitch 0.93, (slide * 0.15 + 0.1) * 0.7 while sliding (0x4845fd)
            let c = &rc.car;
            let want = (!silent && c.sliding && !c.wheelspin && !c.brake_locked).then(|| place(c.pos, CAR_NEAR, CAR_FAR, (c.slide * 0.15 + 0.1) * 0.7));
            let mut slot = ra.ai_slide.get_mut(i).and_then(Option::take);
            match want {
                Some((volume, pan)) => self.keep(&mut slot, "spin.wav", Some((36102, usize::MAX)), Params { volume: volume * hide, pitch: 0.93 * dop[i], pan, looping: true }),
                None => self.stop_slot(&mut slot),
            }
            if let Some(v) = slot {
                self.audio.set_tone(v, slide_tone);
            }
            if let Some(s) = ra.ai_slide.get_mut(i) {
                *s = slot;
            }
        }

        // ---- ambience
        for (k, e) in ra.env.iter_mut().enumerate() {
            let pos = e.prop.and_then(|i| race.props.props.get(i)).map_or(e.pos, |p| p.pose.pos);
            let boost = if e.prop.is_some() { OBJECT_GAIN.get() } else { 1.0 };
            let (volume, pan) = place(pos, e.min, e.max, e.volume * 0.5 * boost);
            // REMASTER (#756): an added object (a skyway train) is heard while it is drawn and not hidden underground, with
            // the level and pitch of its speed: nothing standing, full from `TRAIN_FULL_SPEED`
            let (mut level, mut shift) = (1.0, 1.0);
            if e.extra {
                if let Some(last) = e.last.filter(|l| dt > 0.0 && (pos - *l).length() < TRAIN_CUT_M) {
                    let v = (pos - last).length() / dt;
                    e.speed += (v - e.speed) * (1.0 - (-dt / TRAIN_SPEED_EASE_S).exp());
                }
                e.last = Some(pos);
                let r = train_ratio(e.speed);
                level = if self.extras && pos.y > HIDDEN_BELOW_Y { r } else { 0.0 };
                e.level = level;
                shift = TRAIN_PITCH_MIN.get() + (1.0 - TRAIN_PITCH_MIN.get()) * r;
            }
            self.audio.set(e.voice, Params { volume: volume * self.amb * level, pitch: e.pitch * shift * dop[race.racers.len() + k], pan, looping: true });
        }
        // Rain (#201): everywhere at once, quieter from inside or on the car
        // #648: under cover (a tunnel, a roof: the cast of the camera's shelter, #641) it is quieter and duller, eased about a
        // second; the open road (and a session without the cast) is exactly the loop as before
        if !ra.rain.is_empty() {
            let target = sess.shelter_at(ear.cam.pos);
            ra.rain_open = if ra.rain_open.is_nan() || ear.cine.is_some_and(|c| c.cut) {
                target
            } else {
                let d = crate::drive::SHELTER_EASE * dt;
                ra.rain_open + (target - ra.rain_open).clamp(-d, d)
            };
        }
        let (cover, tone) = rain_cover(ra.rain_open);
        let rain = ra.rain_level * RAIN_LEVEL.get() * self.amb * if ear.enclosed { RAIN_INSIDE.get() } else { 1.0 } * cover;
        for (v, side) in ra.rain.iter().zip([-1.0, 1.0]) {
            self.audio.set(*v, Params { volume: rain, pitch: 1.0, pan: side * RAIN_WIDTH.get(), looping: true });
            self.audio.set_tone(*v, tone);
        }
        // Thunder (#201 phase 7, `lightning.rs`): every strike whose clap reaches the camera since the last frame. The strikes are a
        // function of the race clock, so a replay, a seek and a restart hear the same ones; a jump of the clock plays none
        if ra.storm_rate > 0.0 {
            if let Some(c) = sess.storm_clock() {
                let last = std::mem::replace(&mut ra.thunder_t, c.t);
                if c.t > last && c.t - last <= THUNDER_JUMP {
                    let (inside, yaw) = (if ear.enclosed { RAIN_INSIDE.get() } else { 1.0 }, ear.cam.yaw);
                    for k in c.storm(ra.storm_rate).thunder_between(last, c.t) {
                        let Some(clip) = thunder_clips().map(|cl| &cl[k.clip.min(2)]) else { break };
                        // by distance, quieter for sheet lightning (#810)
                        let volume = THUNDER_LEVEL.get() * k.thunder_gain() * self.amb * inside;
                        // from the strike's bearing against the camera's (a forced strike is straight ahead); a little pitch variety
                        let pan = if k.forced { 0.0 } else { (k.az - yaw).sin() * THUNDER_WIDTH.get() };
                        let pitch = 0.9 + 0.2 * (k.seed & 0xff) as f32 / 255.0;
                        self.audio.play(clip, Params { volume, pitch, pan, looping: false });
                    }
                }
            }
        }

        // ---- tyres (0x484117..0x484339): the surface is the wheel material with the highest
        // SndContact priority; a new surface stops its three records (they are reloaded from it)
        let car = &me.car;
        let surface = sound_surface(&car.wheel_mat, &race.world.materials);
        if surface != ra.surface {
            ra.surface = surface;
            for s in [&mut ra.spin, &mut ra.slide, &mut ra.contact] {
                self.stop_slot(s);
            }
        }
        match surface.and_then(|m| race.world.materials.get(m)) {
            None => {
                // no wheel on a material (0x4848ae)
                for s in [&mut ra.spin, &mut ra.slide, &mut ra.slide1, &mut ra.contact] {
                    self.stop_slot(s);
                }
            }
            Some(mat) => {
                // SndSpin: locked brakes at pitch 1.08, wheelspin at 1.0 (0x48420d, 0x4847b3)
                let spin = if car.brake_locked { Some(1.08) } else if car.wheelspin { Some(1.0) } else { None };
                match (spin, mat.sound("spin")) {
                    (Some(pitch), Some(snd)) => {
                        // PATCH30 0x4b6b94: x 1.0 (0x501a54; 1998 x 0.4)
                        let volume = car.slide * 0.3 * snd.volume;
                        self.keep_mat(&mut ra.spin, snd, self.focus(Params { volume, pitch, pan: 0.0, looping: snd.looping }));
                    }
                    _ => self.stop_slot(&mut ra.spin),
                }
                // the slide (0x484263, 0x484809): slide1 on a SlideType 1 surface, else SndSlide
                if car.sliding && !car.wheelspin && !car.brake_locked {
                    if mat.slide_type == 1 {
                        for s in [&mut ra.slide, &mut ra.tail] {
                            self.stop_slot(s);
                        }
                        // PATCH30 0x4b6c7a: (slide x 0.9 + 0.4) x 0.9 (1998 (slide x 0.35 + 0.3) x 0.7)
                        let volume = (car.slide * 0.9 + 0.4) * 0.9;
                        self.keep(&mut ra.slide1, "slide1.wav", SLIDE1_LOOP, self.focus(Params { volume, pitch: 1.0, pan: 0.0, looping: true }));
                    } else if let Some(snd) = mat.sound("slide") {
                        self.stop_slot(&mut ra.slide1);
                        // PATCH30 0x4b6cc1: x 0.9 (0x501a50; 1998 x 0.7)
                        let volume = (car.slide * 0.035 + 0.3) * 0.9;
                        self.keep_mat(&mut ra.slide, snd, self.focus(Params { volume, pitch: snd.pitch.max(0.1), pan: 0.0, looping: snd.looping }));
                    }
                } else {
                    // the squeal's tail: slidee1 or slidee2 at 0.5 (0x484282)
                    if mat.slide_type == 1 && ra.slide1.is_some_and(|v| self.audio.with(|m| m.is_playing(v))) {
                        self.stop_slot(&mut ra.slide1);
                        let name = if ra.alternate() { "slidee2.wav" } else { "slidee1.wav" };
                        ra.tail = self.play(name, self.focus(Params { volume: 0.5 * self.sfx, ..Default::default() }));
                    }
                    self.stop_slot(&mut ra.slide);
                }
                // SndContact: the rolling tyres, by the forward speed rb+0x50 (0x4842cc)
                if let Some(snd) = mat.sound("contact") {
                    let k = if in_car { 1.0 } else { 1.2 };
                    let volume = (car.vel.z.abs() * 0.2 * k * 0.1).min(1.0) * snd.volume;
                    self.keep_mat(&mut ra.contact, snd, self.focus(Params { volume, pitch: snd.pitch.max(0.1), pan: 0.0, looping: snd.looping }));
                }
            }
        }

        // ---- REMASTER (#776): the water under the cars in hearing (after `occlude`)
        self.water_sounds(&mut ra, sess, ear, &dop, dt);

        // ---- hits against the world (0x483d4c at 0x484339..0x484511): the frame's strongest hull
        // hit (car+0xd0) picks SndWeakImpulse (looping, louder with the impulse) or, from
        // HARD_IMPULSE, SndHardImpulse (one shot) of the hit's material (car+0x154); SndScratch
        // loops while that hit's material throws sparks (car+0x168), scaled by how fast the car
        // rubs along it (car+0x178)
        let mat = me.car.hit_material.and_then(|m| race.world.materials.get(m));
        let hit = me.car.world_hits[0];
        let impulse = hit.map_or(0.0, |h| h.impulse);
        // PATCH30 0x4b6eab, 0x4b6f17: 18500 and 1 / 18500 (1998: 16500)
        let hard_from = HARD_IMPULSE.get();
        let weak = (impulse > 0.0 && impulse < hard_from).then(|| mat.and_then(|m| m.sound("weakimpulse")).map(|s| ((s.volume * impulse / hard_from.max(1.0) * HIT_GAIN.get()).min(1.0), 0.0)));
        let weak = weak.flatten().map(|w| self.focus_vp(w));
        // PATCH30 0x4b6f2b: the weak impulse's loop bit is cleared, a one-shot (1998 0x48447d sets it)
        self.drive_hit_loop(&mut ra.weak, mat.and_then(|m| m.sound("weakimpulse")), weak, false, dt);
        // #374: a one-shot fires on a frame that ran a tick only (between ticks the flags are the last tick's)
        let fresh = race.ticks_last_frame() > 0;
        if fresh && impulse >= hard_from {
            // 0x484d78 stops the previous one, then it starts again at volume * 0.7 (0x484906)
            if let Some(v) = ra.hard.take() {
                self.audio.stop(v);
            }
            if let Some(snd) = mat.and_then(|m| m.sound("hardimpulse")) {
                let p = self.focus(Params { volume: (snd.volume * HIT_GAIN.get()).min(1.0) * self.sfx, pitch: snd.pitch.max(0.1), ..Default::default() });
                // PATCH30 0x4b6f53: the same stop and restart, the sample cut by the 3.0 driver
                ra.hard = self.mat_clip(snd).map(|(clip, _)| self.audio.play(&clip, p));
            }
        }
        let scratch = hit.filter(|h| h.spark_anim(&race.world.materials) != 0).and_then(|h| {
            let vol = mat.and_then(|m| m.sound("scratch"))?.volume;
            let pan = if matches!(h.point, 0 | 3) { -SCRAPE_PAN.get() } else { SCRAPE_PAN.get() };
            let (l, r) = pan_2d(pan);
            // PATCH30 0x4b6fa2: x 1.2
            let vol = vol * 1.2;
            Some(to_mixer(h.strength() * vol * l, h.strength() * vol * r))
        });
        let scratch = scratch.map(|w| self.focus_vp(w));
        self.drive_hit_loop(&mut ra.scrape, mat.and_then(|m| m.sound("scratch")), scratch, true, dt);

        // ---- hits against props and cars (0x483d4c at 0x48451e): one shared voice
        if let Some(b) = me.car.bump.filter(|_| fresh) {
            let playing = ra.body_hit.is_some_and(|(v, id)| id == b.id && self.audio.with(|m| m.is_playing(v)));
            if !playing {
                // PATCH30 0x4b7129: v / 30 * 0.9 + 0.1 (1998 0.5 + 0.5 * v / 30); the .esd volume is not used
                let volume = (b.impact / 30.0 * 0.9 + 0.1).min(1.0);
                // REMASTER (#674): a fill solid (a lamp post) sounds like a car hit; no `.esd` sound has its id
                let carlike = b.id == 0 || b.id == motor_sim::solids::BUMP_ID;
                let (sample, pitch, volume) = match ra.body_hits.get(b.id as usize).and_then(Option::as_ref) {
                    Some((sample, pitch)) if !carlike => (Some(sample.clone()), *pitch, volume),
                    None if !carlike => (None, 0.0, volume),
                    // a car (id 0) or a solid: majcrash from 30 m/s, else barrel / crash2 (pitch 0.8) alternating
                    _ => {
                        match (b.impact >= 30.0, ra.alternate()) {
                            (true, _) => (Some("majcrash.wav".to_string()), 0.0, 1.0),
                            // PATCH30 0x4b5f4d: barrel at pitch 0.8 too
                            (false, false) => (Some("barrel.wav".to_string()), 0.8, volume),
                            (false, true) => (Some("crash2.wav".to_string()), 0.8, volume),
                        }
                    }
                };
                if let Some((v, _)) = ra.body_hit.take() {
                    self.audio.stop(v);
                }
                // pitch 0 in the .esd files = the sample's own rate [I: DirectSound frequency 0]
                let pitch = if pitch > 0.0 { pitch } else { 1.0 };
                let p = self.focus(Params { volume: volume * self.sfx, pitch, ..Default::default() });
                ra.body_hit = sample.and_then(|s| self.play(&s, p)).map(|v| (v, b.id));
            }
        }

        // ---- gearbox: gear3 (0.7, 0x483601) on every gear change, manual gearbox only (0x48410d)
        if t.gear != ra.last_gear {
            if me.car.manual {
                self.one_shot("gear3.wav", 0.7);
            }
            ra.last_gear = t.gear;
        }

        // ---- race cues (starten\*.wav, finish2.wav)
        if !race.started() {
            // one beep as each digit lights (2 s windows from the "3" at +6 s, 0x45e3c7..0x45e64f)
            let n = race.count_digit().map_or(0, |d| d.0 as i32);
            if n != ra.last_count && (1..=3).contains(&n) {
                self.one_shot("starten/!32.wav", 0.9);
            }
            ra.last_count = n;
        } else if !ra.started {
            ra.started = true;
            self.one_shot("starten/go!.wav", 1.0);
        }
        let p = &me.progress;
        // REMASTER cine: the checkpoint and finish cues are the player's, not the camera's
        let cues = ear.cine.is_none();
        if p.last_checkpoint != ra.last_cp {
            if p.last_checkpoint.is_some() && cues {
                self.one_shot("starten/checkpoint.wav", 0.9);
            }
            ra.last_cp = p.last_checkpoint;
        }
        if p.finished_ms.is_some() && !ra.finished {
            ra.finished = true;
            if cues {
                self.one_shot("finish2.wav", 1.0);
            }
        }
        self.acoustic_step(sess, ear, &ra, dt);
        self.voices = Some(ra);
    }

    /// REMASTER Acoustics (#752): cast the probe from the ear, set the reverb's space and send the car sounds to it: the
    /// car you hear (engine and its layers, turbo, tyres, hits), the other cars and their slides. The cabin hum, the
    /// track ambience, the rain, the thunder and the cues stay dry. A hidden car's send makes up the level its occlusion
    /// took from the voice, so its reverb is as loud as in the open (duller: the send is after the voice's low-pass).
    /// Nothing happens with the bus off (Classic).
    fn acoustic_step(&mut self, sess: &Session, ear: &Ear, ra: &Voices, dt: f32) {
        let Some(src) = sess.acoustic_source().filter(|_| self.acoustics) else {
            if self.acoustic.take().is_some() {
                self.audio.set_env(None);
            }
            return;
        };
        let t0 = std::time::Instant::now();
        let probe = self.acoustic.get_or_insert_with(Acoustics::new);
        let cut = ear.cine.is_some_and(|c| c.cut);
        let env = probe.step(&|o, d, m| src.world.cast_front(o, d, m), ear.cam.pos, ear.cam.right(), ear.in_car, cut, dt);
        self.audio.set_env(Some(env));
        let us = t0.elapsed().as_secs_f64() * 1e6 + self.occlude_us;
        self.probe_us = (self.probe_us.0 + us, self.probe_us.1 + 1);
        self.probe_total = (self.probe_total.0 + us, self.probe_total.1 + 1);
        if self.probe_us.1 >= PROBE_LOG {
            log::debug!(target: "audio", "acoustics: probe {:.0} us a frame", self.probe_us.0 / self.probe_us.1 as f64);
            self.probe_us = (0.0, 0);
        }
        let hits = [ra.scrape.as_ref().map(|h| h.v), ra.weak.as_ref().map(|h| h.v), ra.hard, ra.body_hit.map(|(v, _)| v)];
        let tyres = [ra.spin, ra.slide, ra.contact, ra.slide1, ra.tail, ra.turbo, ra.air];
        let voices = ra.engine.iter().chain(ra.body.iter()).chain(tyres.iter()).chain(hits.iter()).flatten().chain(ra.burst.iter());
        for v in voices {
            self.audio.set_send(*v, 1.0);
        }
        for (i, others) in ra.ai.iter().zip(&ra.ai_slide).enumerate() {
            let send = 1.0 / self.muffled(i).0.max(1e-3);
            for v in [others.0, others.1].into_iter().flatten() {
                self.audio.set_send(*v, send);
            }
        }
        // (the car you hear is never occluded: its water goes at 1)
        for (i, w) in ra.water.iter().enumerate() {
            let send = 1.0 / self.muffled(i).0.max(1e-3);
            for v in [w.swish, w.wash].into_iter().flatten() {
                self.audio.set_send(v, send);
            }
        }
    }

    /// REMASTER Acoustics: the probe's mean cost since `new`, in microseconds a frame (0 before a frame).
    pub fn probe_us(&self) -> f64 {
        if self.probe_total.1 == 0 { 0.0 } else { self.probe_total.0 / self.probe_total.1 as f64 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    /// #776: a wheel splashes once as it runs into a puddle, not while it stays; deep water plunges; a standing car and the
    /// first frame are silent.
    #[test]
    fn water_triggers_fire_on_entry() {
        let (dry, wet) = ([0.0; 4], [1.0, 0.0, 0.0, 0.0]);
        let mut w = CarWater::default();
        assert_eq!(w.trigger(wet, dry, false, true, 0.1, 0.5), None, "primed in the water");
        assert_eq!(w.trigger(wet, dry, false, true, 0.1, 0.5), None, "still in it");
        assert_eq!(w.trigger(dry, dry, false, true, 0.1, 0.5), None);
        assert_eq!(w.trigger(wet, dry, false, true, 0.1, 0.5), Some((false, 0)));
        assert_eq!(w.trigger([1.0, 1.0, 0.0, 0.0], dry, false, true, 0.1, 0.05), None, "the second wheel within the gap");
        assert_eq!(w.trigger(wet, wet, false, true, 0.1, 0.01), Some((true, 0)), "a plunge does not wait");
        assert_eq!(w.trigger(dry, dry, false, true, 0.1, 0.5), None);
        assert_eq!(w.trigger(wet, dry, false, false, 0.1, 0.5), None, "not moving");
        assert_eq!(w.trigger(dry, dry, false, true, 0.1, 0.5), None);
        assert_eq!(w.trigger(wet, dry, true, true, 0.1, 0.5), None, "a cut only sets the triggers");
    }

    /// #776: the other cars' splashes never beat the limiter's rate, whatever they ask for.
    #[test]
    fn water_limiter_holds_the_rate() {
        let (rate, dt) = (5.0, 1.0 / 60.0);
        let mut limit = SplashLimit(WATER_AI_BURST);
        let mut played = 0;
        for _ in 0..600 {
            limit.refill(rate, dt);
            played += (0..4).filter(|_| limit.take(1.0)).count();
        }
        assert!((49..=52).contains(&played), "{played} in 10 s");
        // a faint splash waits for a full bucket, a loud one for one place
        let mut limit = SplashLimit(1.5);
        assert!(!limit.take(0.03) && limit.take(WATER_AI_LOUD) && !limit.take(1.0));
        assert_eq!(lower_corner(0.0, 0.0), 0.0);
        assert_eq!(lower_corner(900.0, 0.0), 900.0);
        assert_eq!(lower_corner(0.0, 2500.0), 2500.0);
        assert_eq!(lower_corner(900.0, 2500.0), 900.0);
    }

    /// #756: the embedded train loop decodes, is a mono loop of about 6 s, and its seam is no rougher than the loop itself.
    #[test]
    fn train_loop_is_seamless() {
        let c = train_clip().expect("the embedded loop decodes");
        assert!((5.5..6.5).contains(&c.seconds()), "{} s", c.seconds());
        let d = &c.data;
        let mean_step = d.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / (d.len() - 1) as f32;
        let seam = (d[0] - d[d.len() - 1]).abs();
        assert!(seam < 4.0 * mean_step, "seam step {seam} vs mean step {mean_step}");
        assert!(d.iter().all(|s| s.abs() <= 1.0));
    }

    /// #756: the added `.esd` of Atlantika names the embedded loop for the wagons' id, and the scene gives the id to the wagons only.
    #[test]
    fn added_esd_names_the_embedded_loop() {
        let esd = motor_sim::props::extra_esd("Tracks\\Track4").expect("track 4 adds an .esd");
        let cfg = motor_data::cfg::Config::parse(esd.as_bytes());
        let line = cfg.all("ObjectEnvSound").next().expect("a line");
        assert_eq!(line.f32(0), Some(18.0));
        assert!(embedded_sound(line.values.get(1).unwrap()).is_some());
        assert!(motor_sim::props::extra_esd("Tracks\\Track3").is_none());
        let scene = motor_data::cfg::parse_lwsc(motor_sim::props::extra_scene("Tracks\\Track4").unwrap().as_bytes()).unwrap();
        let wagons: Vec<_> = scene.objects.iter().filter(|o| o.name.eq_ignore_ascii_case("hs_wagon")).collect();
        assert_eq!(wagons.len(), 2);
        assert!(scene.objects.iter().all(|o| (o.env_sound == 18) == o.name.eq_ignore_ascii_case("hs_wagon")));
    }

    /// #756: a train's level is nothing standing, full from `TRAIN_FULL_SPEED`, and rises monotonically between.
    #[test]
    fn train_level_follows_speed() {
        assert_eq!(train_ratio(0.0), 0.0);
        assert!(close(train_ratio(TRAIN_FULL_SPEED.get()), 1.0));
        assert!(close(train_ratio(3.0 * TRAIN_FULL_SPEED.get()), 1.0));
        assert!(train_ratio(5.0) > 0.0 && train_ratio(5.0) < train_ratio(10.0) && train_ratio(10.0) < 1.0);
    }

    #[test]
    fn doppler_rises_coming_and_drops_going() {
        assert_eq!(doppler_factor(0.0), 1.0);
        assert!(close(doppler_factor(-30.0), 343.0 / 313.0));
        assert!(close(doppler_factor(48.8), 343.0 / 391.8));
        // a jump (a cut not caught) stays within the range
        assert_eq!(doppler_factor(-1.0e4), DOPPLER_MAX.get());
        assert_eq!(doppler_factor(1.0e4), DOPPLER_MIN.get());
    }

    /// #648: the open road is the plain loop; cover turns it down and dull, and the cut-off rises with the sky
    #[test]
    fn rain_cover_dulls_and_dims_the_loop_under_a_roof() {
        // the open road is the loop with the rain tone (None while every tone value is flat)
        assert_eq!(rain_cover(1.0), (1.0, rain_tone()));
        assert_eq!(rain_cover(f32::NAN), (1.0, rain_tone()));
        let (g0, t0) = rain_cover(0.0);
        assert!(close(g0, RAIN_COVER.get()));
        assert!(close(t0.expect("tone").low_pass, RAIN_COVER_LP_HZ.get()));
        let (g5, t5) = rain_cover(0.5);
        assert!(g5 > g0 && g5 < 1.0 && t5.expect("tone").low_pass > t0.expect("tone").low_pass);
    }

    #[test]
    fn falloff_is_a_line_from_min_to_max() {
        assert_eq!(falloff(5.0, 10.0, 100.0), 1.0);
        assert!(close(falloff(55.0, 10.0, 100.0), 0.5));
        assert_eq!(falloff(101.0, 10.0, 100.0), 0.0);
    }

    #[test]
    fn spread_quieter_behind_and_on_the_far_side() {
        let (l, r) = spread(0.0, 5.0);
        assert!(close(l, 0.6) && close(r, 0.6));
        let (l, r) = spread(0.0, -5.0);
        assert!(close(l, 0.36) && close(r, 0.36));
        let (l, r) = spread(3.0, 0.0);
        assert!(close(l, 0.16) && close(r, 0.8));
    }

    #[test]
    fn mixer_keeps_ratio_and_centre_level() {
        let (v, p) = to_mixer(0.7, 0.7);
        assert!(close(v, 0.7) && close(p, 0.0));
        // equal-power gains of the mixer: cos / sin of (pan + 1) * pi / 4, times the volume
        let (v, p) = to_mixer(0.2, 0.8);
        let a = (p + 1.0) * std::f32::consts::FRAC_PI_4;
        assert!(close(a.cos() * v, 0.2 * std::f32::consts::FRAC_1_SQRT_2));
        assert!(close(a.sin() * v, 0.8 * std::f32::consts::FRAC_1_SQRT_2));
        let (l, r) = pan_2d(-0.7);
        assert!(close(l, 1.0) && close(r, 0.3));
    }

    #[test]
    fn engine_levels_follow_pedal_and_rpm() {
        assert_eq!(engine_levels(0.5, 9000.0, false), (1.0, 0.0));
        assert_eq!(engine_levels(0.0, 5000.0, false), (1.0, 0.0));
        let (on, off) = engine_levels(0.0, 9000.0, false);
        assert!(close(on, 0.5) && close(off, 0.45));
        assert_eq!(engine_levels(0.0, 13000.0, false), (0.0, 0.9));
        // b = 0: the four L/R loops stay silent
        assert_eq!(&engine_volumes(1.0, 0.0, 0.0)[2..], &[0.0; 4]);
        // b = 0.5: gason halves, the left/right on-throttle loops come in at b * on * 1.8
        let v = engine_volumes(1.0, 0.0, 0.5);
        assert!(close(v[0], 0.5) && close(v[2], 0.5 * LOOP_GAIN.get()) && close(v[2], v[3]) && v[4] == 0.0);
    }

    /// run `n` frames of 1/60 s of the blend with fixed inputs
    fn run(b: &mut EngineBlend, n: usize, pedal: f32, rpm: f32, in_car: bool, echo: f32, gear: usize) -> [f32; 6] {
        let mut v = [0.0; 6];
        for _ in 0..n {
            v = b.step(pedal, rpm, in_car, echo, gear, 1.0 / 60.0);
        }
        v
    }

    #[test]
    fn engine_blend_settles_to_the_game_levels() {
        for &(pedal, rpm, in_car, echo) in &[(1.0f32, 4000.0f32, false, 0.0f32), (0.0, 9000.0, false, 0.0), (0.0, 13000.0, true, 1.0), (0.7, 9000.0, true, 1.0), (0.0, 5000.0, false, 0.0)] {
            let mut b = EngineBlend::default();
            // start from the opposite pedal so there is something to settle
            run(&mut b, 3, 1.0 - pedal.min(1.0), rpm, in_car, 1.0 - echo, 3);
            let got = run(&mut b, 240, pedal, rpm, in_car, echo, 3);
            let (on, off) = engine_levels(pedal, rpm, in_car);
            let want = engine_volumes(on, off, echo);
            for k in 0..6 {
                assert!(close(got[k], want[k]), "pedal {pedal} rpm {rpm} echo {echo} #{k}: {} vs {}", got[k], want[k]);
            }
        }
    }

    #[test]
    fn engine_blend_lift_off_is_not_a_step() {
        let mut b = EngineBlend::default();
        run(&mut b, 120, 1.0, 9000.0, false, 0.0, 3);
        let mut last = 1.0;
        let mut biggest: f32 = 0.0;
        for _ in 0..120 {
            let v = b.step(0.0, 9000.0, false, 0.0, 3, 1.0 / 60.0);
            biggest = biggest.max((v[0] - last).abs());
            last = v[0];
        }
        // gason goes 1 -> 0.5 (the game's level at 9000 rpm); the game does it in one frame, here no frame moves it by 0.2
        assert!(biggest < 0.2 && close(last, 0.5), "step {biggest}, end {last}");
        // and the pedal comes in as fast as it was set: gason within 3 % after 5 attack times
        let up = run(&mut b, (5.0 * PEDAL_ATTACK_MS.get() / 1000.0 * 60.0).ceil() as usize + 1, 1.0, 9000.0, false, 0.0, 3);
        assert!(up[0] > 0.97, "gason {}", up[0]);
    }

    #[test]
    fn engine_blend_echo_fade_keeps_its_level() {
        // the original's linear fade of two different recordings dips to -3 dB at b = 0.5; the blend does not
        let (c, e) = (|v: &[f32; 6]| v[0], |v: &[f32; 6]| v[2] / LOOP_GAIN.get());
        for echo in [0.1f32, 0.3, 0.5, 0.7, 0.9] {
            let mut b = EngineBlend::default();
            run(&mut b, 1, 1.0, 6000.0, false, echo, 2);
            let v = run(&mut b, 600, 1.0, 6000.0, false, echo, 2);
            let energy = c(&v).powi(2) + e(&v).powi(2);
            assert!((energy - 1.0).abs() < 1e-3, "b {echo}: energy {energy}");
        }
    }

    #[test]
    fn engine_blend_dips_at_a_shift_but_not_into_reverse() {
        let mut b = EngineBlend::default();
        let steady = run(&mut b, 120, 1.0, 7000.0, false, 0.0, 2)[0];
        let dip = b.step(1.0, 5000.0, false, 0.0, 3, 1.0 / 60.0)[0];
        assert!(close(dip, steady * (1.0 - GEAR_DIP.get())), "dip {dip}");
        let after = run(&mut b, (5.0 * GEAR_DIP_MS.get() / 1000.0 * 60.0).ceil() as usize, 1.0, 5000.0, false, 0.0, 3)[0];
        assert!(after > 0.98 * steady, "after {after}");
        // 1 -> 0 (reverse) and the start itself: no dip
        let mut b = EngineBlend::default();
        run(&mut b, 120, 1.0, 3000.0, false, 0.0, 1);
        assert!(close(b.step(1.0, 3000.0, false, 0.0, 0, 1.0 / 60.0)[0], steady.min(1.0)));
    }

    #[test]
    fn engine_blend_levels_feed_the_layers() {
        for &(pedal, in_car) in &[(1.0f32, false), (0.0, false), (1.0, true), (0.0, true)] {
            let mut b = EngineBlend::default();
            let lv = { run(&mut b, 240, pedal, 9000.0, in_car, 0.6, 3); b.levels() };
            let (on, off) = engine_levels(pedal, 9000.0, in_car);
            assert!(close(lv.on, on) && close(lv.off, off), "pedal {pedal} in-car {in_car}: {lv:?}");
            assert!(close(lv.gate, pedal.min(1.0)) && close(lv.scale, if in_car { 0.9 } else { 1.0 }), "{lv:?}");
        }
        assert_eq!(db_gain(-60.0), 0.0);
        assert_eq!(db_gain(0.0), 1.0);
        assert!(close(db_gain(-6.0), 0.501_187));
    }

    #[test]
    fn layers_only_with_enhanced() {
        let mut ra = RaceAudio::new(Path::new("/nonexistent"), Audio::silent());
        let f = ra.engine_family(3);
        assert!(f.body.is_empty() && f.air.is_none() && f.engine.len() == 6 && f.ai.len() == 3);
        ra.engine_sound = EngineSound::Enhanced;
        let f = ra.engine_family(3);
        // no samples here: the slots exist, empty
        assert_eq!(f.body.len(), 2);
        assert!(f.air.is_none());
    }

    #[test]
    fn engine_sound_words() {
        assert_eq!(EngineSound::parse("Enhanced"), Some(EngineSound::Enhanced));
        for v in ["baked", "Live", "simulated", "classic"] {
            assert_eq!(EngineSound::parse(v), Some(EngineSound::Classic), "{v}");
        }
        assert_eq!(EngineSound::parse("nonsense"), None);
        for e in EngineSound::ALL {
            assert_eq!(EngineSound::parse(e.key()), Some(e));
        }
    }

    #[test]
    fn character_table() {
        let t = parse_characters(CHARACTER_TABLE);
        assert_eq!(t.len(), 14, "one line per car, the ten of the original and the four of patch 3.0");
        for (car, c) in &t {
            assert!((1..=14).contains(car));
            assert!((0.85..=1.15).contains(&c.pitch), "car {car} pitch {}", c.pitch);
            assert!(c.low_db.abs() <= 6.0 && c.high_db.abs() <= 6.0 && c.level_db.abs() <= 3.0, "car {car} {c:?}");
            assert!((-15.0..=6.0).contains(&c.body_db) && (-8.0..=6.0).contains(&c.air_db), "car {car} {c:?}");
        }
        // the weakest engine (Resonic) is quieter, thinner and has less body than the Titan and the Serpent (#496)
        for strong in [10, 4] {
            assert!(t[&8].level_db < t[&strong].level_db && t[&8].low_db < t[&strong].low_db && t[&8].body_db < t[&strong].body_db);
        }
        // the heavy cars are lower than the screamers; the Titan is a high-revving V12 since #515
        assert!(t[&6].pitch < t[&3].pitch && t[&14].pitch < t[&4].pitch && t[&10].pitch > t[&3].pitch);
        assert_eq!(character(99), Character::NEUTRAL);
        assert_eq!(t[&6].scaled(0.0), Character::NEUTRAL);
        assert_eq!(parse_characters("car01 1 2 3 4\ncar01 1 2 3\n// car02 1 1 1 1\ncarx 1 1 1 1\n").len(), 0);
    }

    #[test]
    fn character_override() {
        // car 13's line is overridden here; no other test reads car 13 through `character()` with a different expectation
        let before = character(13);
        assert!(override_characters("car13 1.234 1 2 3 4 5 // a comment\n").is_ok());
        let c = character(13);
        assert!((c.pitch - 1.234).abs() < 1e-3 && c.air_db == 5.0 * CHARACTER.get(), "{c:?}");
        assert_ne!(c, before);
        assert_eq!(character(14), parse_characters(CHARACTER_TABLE)[&14].scaled(CHARACTER.get()), "other cars stay on the table");
        assert!(override_characters("car13 1 2 3").is_err() && override_characters("hello").is_err());
    }

    #[test]
    fn engine_sound_switch_without_a_race() {
        let mut ra = RaceAudio::new(Path::new("/nonexistent"), Audio::silent());
        ra.set_engine_sound(EngineSound::Enhanced);
        assert_eq!(ra.engine_sound, EngineSound::Enhanced);
        assert!(!ra.active());
    }

    /// the Enhanced engine's loops wrap without a click, on the install's own samples (skipped without one)
    #[test]
    fn enhanced_engine_loops_wrap_smoothly() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.join("motor.exe").exists() {
            return;
        }
        let mut bank = Bank::new(&root);
        for n in ["gason", "gasrele", "gasotl", "gasotr", "gasrtl", "gasrtr", "enemyeng", "turbo", "inneen"] {
            let rel = format!("{n}.wav");
            // the 99th-percentile step of the recording itself: a wrap inside it is an ordinary sample step, not a click
            let step = |d: &[f32]| {
                let mut v: Vec<f32> = d.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
                v.sort_by(|a, b| a.total_cmp(b));
                v[v.len() * 99 / 100]
            };
            let jump = |d: &[f32]| (d[d.len() - 1] - d[0]).abs();
            let (orig, enh) = (bank.get(&rel).unwrap(), bank.get_enhanced(&rel).unwrap());
            println!("{n:9} wrap jump {:6.0} -> {:6.0}  (p99 step {:6.0}), length {} -> {}", jump(&orig.data) * 32768.0, jump(&enh.data) * 32768.0, step(&enh.data) * 32768.0, orig.data.len(), enh.data.len());
            // the wrap is no bigger than the steps the recording itself takes
            assert!(jump(&enh.data) <= step(&enh.data), "{n}");
            assert!(enh.data.len() >= orig.data.len() * 9 / 10, "{n}: the seam search ate the loop");
        }
    }

    /// the air layer is noise of gason's length that loops, not a copy of gason (skipped without an install)
    #[test]
    fn air_layer_loops_and_is_noise() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.join("motor.exe").exists() {
            return;
        }
        let mut bank = Bank::new(&root);
        let (enh, air) = (bank.get_enhanced("gason.wav").unwrap(), bank.get_air("gason.wav").unwrap());
        assert_eq!(air.data.len(), enh.data.len(), "same length: it plays in step with gason");
        assert_eq!(air.interp, motor_audio::Interp::Sinc);
        let mut st: Vec<f32> = air.data.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
        st.sort_by(|a, b| a.total_cmp(b));
        let wrap = (air.data[air.data.len() - 1] - air.data[0]).abs();
        assert!(wrap <= st[st.len() * 99 / 100], "wrap {wrap}");
        let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(x, y)| *x as f64 * *y as f64).sum::<f64>();
        let corr = dot(&air.data, &enh.data) / (dot(&air.data, &air.data) * dot(&enh.data, &enh.data)).sqrt();
        let rms = |x: &[f32]| (dot(x, x) / x.len() as f64).sqrt();
        println!("air: rms {:.4} (gason {:.4}), correlation with gason {corr:.3}", rms(&air.data), rms(&enh.data));
        assert!(corr.abs() < 0.2, "correlation {corr}");
        assert!(rms(&air.data) > 0.01);
    }

    /// #495: a race track's CD track from its .trk, and the CD tracks of `Music/` (both skip without the install)
    #[test]
    fn cd_track_of_a_race_track() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../installed_game");
        if !root.join("motor.exe").exists() {
            return;
        }
        let n = cd_track(&root, 2).expect("Track2.trk names a CDTrack");
        assert!(n >= 4, "race tracks play from CD track 4 on, got {n}");
        if motor_data::fs::find_ci(&root, "Music").is_some() {
            assert!(index_music(&root).contains_key(&n), "Music/ holds CD track {n}");
        }
    }
}
