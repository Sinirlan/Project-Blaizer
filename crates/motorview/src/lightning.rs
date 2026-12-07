//! REMASTER rain (#201 phase 7) [design choice, not in the original]: lightning and thunder in a heavy-rain race.
//!
//! Stateless, like `cheats::hell_flash` (#316): the strikes are a hash of the race clock, so a shot, a replay, a seek
//! and the sound all agree and nothing is stored or recorded. The race clock is `Race::since_init_s`, the countdown
//! included. Time is cut into slots of `LIGHTNING_MEAN / rate` seconds; slot i holds one strike somewhere in its middle
//! two thirds, so the gaps run from a third of a slot to one and two thirds (8 to 40 s at the default).
//!
//! A strike has a main stroke at `t`, a flash envelope round it (the pulse pattern of `re-notes/tools/storm_fx.py`, #611),
//! a bolt (`Bolt`: a jagged channel with branches, made from the strike's seed), a bearing and a distance. #810: a faint
//! leader grows down the bolt before the stroke (`leader`), and the channel is wider as it touches down (`contact_width`). The thunder is
//! heard `km * 1000 / SOUND_SPEED` seconds after the stroke (`race_audio.rs`). The picture is `render.rs`
//! (`Frame::storm`, `Globals::gain.w`, the bolt in the halo batch, the flash terms in shader.wgsl).
//!
//! #810 phase 2: a strike is a `Kind`: a bolt to the ground, or sheet lightning (`Cloud`, a share `LIGHTNING_CLOUD_SHARE`
//! by a die of its own, so the ground strikes keep their times, bearings and distances): longer, weaker flickers with no
//! bolt, a glow that jumps to a new spot in the clouds with every flicker (`Flash::wander`) and a quieter rumble
//! (`Strike::thunder_gain`). Every flash lights the clouds round the bolt's top (`Flash::glow`, `Globals::storm_glow`).
//! Ideas after alro's Shadertoy WscyWB (CC BY-NC-SA 4.0): techniques only, no code taken.

motor_tune::tunable! {
    /// Rain: the mean time between lightning strikes in heavy rain (the gaps run from a third of it to one and two thirds) [design choice].
    /// range: 6..120
    /// unit: s
    /// area: Graphics/Rain
    pub LIGHTNING_MEAN: f32 = 24.0;
    /// Rain: the distance of a strike that flashes at full strength (farther ones flash less, down to 30 %) [I].
    /// range: 0.5..6
    /// unit: km
    /// area: Graphics/Rain
    pub LIGHTNING_NEAR_KM: f32 = 1.5;
    /// Rain: how much a full flash raises the exposure of the picture (the post pass, HDR only) [I].
    /// range: 0..2
    /// area: Graphics/Rain
    pub LIGHTNING_EXPOSURE: f32 = 0.3;
    /// Rain: the brightness of the bolt in the sky (linear, over the bloom threshold so it glows) [I].
    /// range: 0..40
    /// area: Graphics/Rain
    pub LIGHTNING_BOLT_GAIN: f32 = 14.0;
    /// Rain: the bolt's distance from the camera, as a share of the far plane [design choice].
    /// range: 0.1..1
    /// area: Graphics/Rain
    pub LIGHTNING_BOLT_R: f32 = 0.85;
    /// Rain: the bolt's width, in metres at the bolt's distance per unit of its width factor [I].
    /// range: 0.5..20
    /// unit: m
    /// area: Graphics/Rain
    pub LIGHTNING_BOLT_WIDTH: f32 = 9.0;
    /// Rain: how high the bolt reaches, as an angle over the horizon (the cloud deck's underside) [I].
    /// range: 5..60
    /// unit: deg
    /// area: Graphics/Rain
    pub LIGHTNING_BOLT_TOP: f32 = 24.0;
    /// Rain: how much a full flash brightens the haze (its colour times 1 + this) [I].
    /// range: 0..4
    /// area: Graphics/Rain
    pub LIGHTNING_HAZE: f32 = 0.5;
    /// Rain: how long the faint leader takes to grow from the cloud to the ground before the main stroke (#810) [design choice].
    /// range: 0..0.5
    /// unit: s
    /// area: Graphics/Rain
    pub LIGHTNING_LEADER: f32 = 0.15;
    /// Rain: the leader's brightness, as a share of a full bolt (#810) [design choice].
    /// range: 0..1
    /// area: Graphics/Rain
    pub LIGHTNING_LEADER_GAIN: f32 = 0.04;
    /// Rain: how much wider the channel is in the moment the leader touches the ground (#810) [design choice].
    /// range: 1..6
    /// area: Graphics/Rain
    pub LIGHTNING_CONTACT_WIDTH: f32 = 1.6;
    /// Rain: the share of the strikes that are sheet lightning inside the clouds, with no bolt (#810) [design choice].
    /// range: 0..1
    /// area: Graphics/Rain
    pub LIGHTNING_CLOUD_SHARE: f32 = 0.35;
    /// Rain: how loud the rumble of sheet lightning is against a ground strike's at the same distance (#810) [design choice].
    /// range: 0..1
    /// area: Graphics/Rain
    pub LIGHTNING_CLOUD_THUNDER: f32 = 0.5;
    /// Rain: how much of a ground strike's light a sheet lightning flicker gives the sky, the ambient and the exposure (#810)
    /// [design choice]; its glow in the clouds is full.
    /// range: 0..1
    /// area: Graphics/Rain
    pub LIGHTNING_CLOUD_LIGHT: f32 = 0.5;
    /// Rain: the strength of the glow in the clouds round the bolt's top (shader.wgsl `storm_glow_at`, #810) [design choice].
    /// range: 0..4
    /// area: Graphics/Rain
    pub LIGHTNING_GLOW: f32 = 1.0;
    /// Rain: how far sheet lightning's glow wanders from flicker to flicker, in heights of the bolt's sheet (#810) [design choice].
    /// range: 0..2
    /// area: Graphics/Rain
    pub LIGHTNING_WANDER: f32 = 0.7;
}

/// Metres per second, for the delay of the thunder.
pub const SOUND_SPEED: f32 = 343.0;
/// How long before the main stroke the first faint pulse comes, and how long after it the flash and the bolt are gone (s).
/// The leader may start earlier (`pre`).
pub const PRE: f32 = 5.0 / 60.0;
pub const TAIL: f32 = 0.9;
/// The leader's width factor: a thinner channel than the stroke's.
const LEADER_WIDTH: f32 = 0.6;
/// Seconds the contact width takes to fall back after its first frame.
const CONTACT_DECAY: f32 = 0.025;

/// How long before the main stroke a strike begins: the first pulse (of either kind) or the leader, whichever is earliest (s).
pub fn pre() -> f32 {
    PRE.max(LIGHTNING_LEADER.get()).max(-CLOUD_PULSES[0].0 as f32 / 60.0)
}
/// Share of a full strike the farthest one flashes with.
const FAR_FLOOR: f32 = 0.3;

/// The flash pulses of one strike (frames at 60 fps from the main stroke, strength, whether the bolt shows), after
/// `storm_fx.py` `PULSES` (#611): a faint pre-flash, the main stroke, and a few flickering re-strikes.
const PULSES: [(i32, f32, bool); 9] =
    [(-5, 0.25, false), (-4, 0.15, false), (0, 1.0, true), (1, 0.7, true), (2, 0.2, true), (4, 0.75, true), (5, 0.35, true), (8, 0.55, true), (9, 0.3, true)];
/// #810: sheet lightning's pulses (as `PULSES`): flickers that come and go for half a second, none with a bolt.
const CLOUD_PULSES: [(i32, f32, bool); 9] =
    [(-6, 0.3, false), (-2, 0.55, false), (0, 1.0, false), (3, 0.45, false), (7, 0.8, false), (12, 0.35, false), (17, 0.65, false), (23, 0.3, false), (29, 0.5, false)];
/// Seconds of the exponential tail after each pulse.
const DECAY: f32 = 0.12;

/// #810: what a strike is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Kind {
    /// a bolt from the cloud to the ground
    #[default]
    Ground,
    /// sheet lightning: flickers inside the clouds, no bolt
    Cloud,
}

/// The forced strike of `--lightning T[,cloud]`: its race time and kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Force {
    pub t: f32,
    pub kind: Kind,
}

impl Force {
    /// A ground strike at `t`.
    pub fn at(t: f32) -> Force {
        Force { t, kind: Kind::Ground }
    }

    /// The value of `--lightning`: `T`, `T,ground` or `T,cloud` (T clamped to 0 and up).
    pub fn parse(s: &str) -> Option<Force> {
        let (t, k) = s.split_once(',').map_or((s, None), |(a, b)| (a, Some(b.trim())));
        let t = t.trim().parse::<f32>().ok().filter(|t| t.is_finite())?.max(0.0);
        let kind = match k {
            None | Some("ground") => Kind::Ground,
            Some("cloud") => Kind::Cloud,
            _ => return None,
        };
        Some(Force { t, kind })
    }
}

/// One lightning strike.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strike {
    /// race clock of the main stroke (s)
    pub t: f32,
    /// bearing in view space (radians, as `Camera::yaw`); a forced strike has none and shows straight ahead
    pub az: f32,
    /// distance (km)
    pub km: f32,
    /// the bolt's seed (`Bolt::new`)
    pub seed: u32,
    /// which of the thunder clips (0 a crack, 1 a roll, 2 a rumble)
    pub clip: usize,
    /// made by `--lightning` / `Storm::force`: straight ahead of the camera
    pub forced: bool,
    /// a bolt to the ground or sheet lightning (#810)
    pub kind: Kind,
}

impl Strike {
    /// When the thunder reaches the camera (race clock, s).
    pub fn thunder_t(&self) -> f32 {
        self.t + self.km * 1000.0 / SOUND_SPEED
    }

    /// How much of a full strike its flash and thunder carry (distance: 1 at `LIGHTNING_NEAR_KM`, down to `FAR_FLOOR`).
    pub fn strength(&self) -> f32 {
        (LIGHTNING_NEAR_KM.get().max(0.1) / self.km.max(0.1)).clamp(FAR_FLOOR, 1.0)
    }

    /// The thunder's loudness (0..1, before the level and the shelter): by distance (1 at `LIGHTNING_NEAR_KM`, down to
    /// 0.15), times `LIGHTNING_CLOUD_THUNDER` for sheet lightning (#810).
    pub fn thunder_gain(&self) -> f32 {
        let k = (LIGHTNING_NEAR_KM.get().max(0.1) / self.km.max(0.1)).clamp(0.15, 1.0);
        match self.kind {
            Kind::Ground => k,
            Kind::Cloud => k * LIGHTNING_CLOUD_THUNDER.get(),
        }
    }
}

/// The flash at one moment: `light` (0..1, the sky, ambient and exposure) and `bolt` (0..1, the channel), of `strike`;
/// `leader` how much of the main channel is drawn, from the cloud down (0..1, 1 from the stroke on); `width` the channel's
/// width factor (`LIGHTNING_CONTACT_WIDTH` as the leader touches down, 1 otherwise) (#810). Phase 2: `glow` the glow in the
/// clouds round the bolt's top (0..1, before `LIGHTNING_GLOW`); `wander` where that glow stands from the top, in the bolt's
/// frame (x across, y up, heights of its sheet): 0 for a ground strike, a new spot with every flicker of sheet lightning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flash {
    pub light: f32,
    pub bolt: f32,
    pub leader: f32,
    pub width: f32,
    pub glow: f32,
    pub wander: [f32; 2],
    pub strike: Strike,
}

/// The storm of one race: where its strikes fall in time. `rate` is strikes per mean slot (`WeatherLook::lightning`; 0 =
/// none), `force` one extra strike straight ahead (`--lightning`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Storm {
    pub seed: u32,
    pub rate: f32,
    pub force: Option<Force>,
}

/// What a frame (or the audio) needs to know about the storm: the race's seed, its clock and the forced strike.
/// `Session::storm_clock`; the rate comes from the weather look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    pub seed: u32,
    pub t: f32,
    pub force: Option<Force>,
}

impl Clock {
    pub fn storm(&self, rate: f32) -> Storm {
        Storm { seed: self.seed, rate, force: self.force }
    }
}

/// A well-mixed u32 of (seed, slot, die): the strike's dice. Not cryptographic (the roll number
/// is called `die`, not salt, so CodeQL's hard-coded-cryptographic-value query stays quiet, #766).
fn mix(seed: u32, i: i64, die: u32) -> u32 {
    let mut h = seed ^ (i as u32).wrapping_mul(0x9e37_79b1) ^ die.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^ (h >> 16)
}

fn unit(h: u32) -> f32 {
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// The seed of a race: its track and the player's car (both are in every recording's header).
pub fn seed_of(track: u32, car: u32) -> u32 {
    mix(0x5107_f00d, track as i64, car.wrapping_add(1))
}

impl Storm {
    pub fn new(seed: u32, rate: f32, force: Option<Force>) -> Storm {
        Storm { seed, rate, force }
    }

    /// The slot length (s), None when there is no storm.
    fn slot(&self) -> Option<f32> {
        (self.rate > 0.0 && self.rate.is_finite()).then(|| LIGHTNING_MEAN.get().max(1.0) / self.rate.min(10.0))
    }

    /// The strike of slot `i`. #810: die 5 makes it sheet lightning (the rumble clip); dice 1-4 are as before.
    fn strike(&self, i: i64, slot: f32) -> Strike {
        let u = |die| unit(mix(self.seed, i, die));
        let km = 1.0 + 5.0 * u(3).powf(1.5);
        let kind = if u(5) < LIGHTNING_CLOUD_SHARE.get() { Kind::Cloud } else { Kind::Ground };
        Strike {
            t: slot * (i as f32 + 1.0 / 6.0 + u(1) * 2.0 / 3.0),
            az: u(2) * std::f32::consts::TAU,
            km,
            seed: mix(self.seed, i, 4),
            clip: if kind == Kind::Cloud || km >= 4.0 { 2 } else if km < 2.2 { 0 } else { 1 },
            forced: false,
            kind,
        }
    }

    /// The forced strike: 2 km ahead, at a fixed bolt.
    fn forced(&self) -> Option<Strike> {
        self.force.map(|f| Strike { t: f.t, az: 0.0, km: 2.0, seed: 0x1234_5678, clip: if f.kind == Kind::Cloud { 2 } else { 0 }, forced: true, kind: f.kind })
    }

    /// Every strike whose main stroke falls in `[t0, t1]`, in order of time.
    pub fn strikes_in(&self, t0: f32, t1: f32) -> Vec<Strike> {
        let mut v = Vec::new();
        if let Some(slot) = self.slot() {
            let (i0, i1) = ((t0 / slot).floor() as i64, (t1 / slot).floor() as i64);
            v.extend((i0..=i1).filter(|&i| i >= 0).map(|i| self.strike(i, slot)).filter(|s| s.t >= t0 && s.t <= t1));
        }
        v.extend(self.forced().filter(|s| s.t >= t0 && s.t <= t1));
        v.sort_by(|a, b| a.t.total_cmp(&b.t));
        v
    }

    /// The strikes whose thunder reaches the camera in `(t0, t1]` (the sound's window: each strike is heard once while
    /// the clock runs on).
    pub fn thunder_between(&self, t0: f32, t1: f32) -> Vec<Strike> {
        // the farthest thunder is 6 km / 343 m/s behind its stroke
        let lag = 6.0 * 1000.0 / SOUND_SPEED + 0.1;
        self.strikes_in(t0 - lag, t1).into_iter().filter(|s| s.thunder_t() > t0 && s.thunder_t() <= t1).collect()
    }

    /// The flash at race time `t`, None between strikes. Where two strikes overlap the brighter one counts.
    pub fn flash_at(&self, t: f32) -> Option<Flash> {
        let mut best: Option<Flash> = None;
        for s in self.strikes_in(t - TAIL - 0.01, t + pre() + 0.01) {
            let (dt, k) = (t - s.t, s.strength());
            let fl = match s.kind {
                Kind::Ground => {
                    let (light, bolt, _) = shape(&PULSES, dt);
                    let bolt = bolt.max(leader_glow(dt));
                    Flash { light: light * k, bolt: bolt * k, leader: leader(dt), width: contact_width(dt), glow: light.max(bolt) * k, wander: [0.0; 2], strike: s }
                }
                Kind::Cloud => {
                    let (light, _, pulse) = shape(&CLOUD_PULSES, dt);
                    Flash { light: light * k * LIGHTNING_CLOUD_LIGHT.get(), bolt: 0.0, leader: 1.0, width: 1.0, glow: light * k, wander: wander(s.seed, pulse), strike: s }
                }
            };
            let sum = |f: &Flash| f.light + f.bolt + f.glow;
            if (fl.light > 0.001 || fl.bolt > 0.001 || fl.glow > 0.001) && best.is_none_or(|b| sum(&fl) > sum(&b)) {
                best = Some(fl);
            }
        }
        best
    }
}

/// #810: where sheet lightning's glow stands during its pulse `pulse`, from the bolt's top (bolt frame, heights of the
/// sheet): anywhere across `LIGHTNING_WANDER` to each side, a little under or over the cloud base.
fn wander(seed: u32, pulse: usize) -> [f32; 2] {
    let w = LIGHTNING_WANDER.get();
    let u = |die| unit(mix(seed, pulse as i64, die));
    [(u(6) * 2.0 - 1.0) * w, (u(7) - 0.35) * 0.3 * w]
}

/// Light and bolt strength `dt` seconds from the main stroke (both 0..1; after `storm_fx.py` `envelope`): each pulse
/// holds its strength for one 60 Hz frame, then decays; the bolt decays faster than the light.
pub fn envelope(dt: f32) -> (f32, f32) {
    let (light, bolt, _) = shape(&PULSES, dt);
    (light, bolt)
}

/// `envelope` of any pulse pattern, and which of its pulses gives the light (#810: the flicker sheet lightning's glow
/// wanders with).
fn shape(pulses: &[(i32, f32, bool)], dt: f32) -> (f32, f32, usize) {
    let (mut light, mut bolt, mut which) = (0.0f32, 0.0f32, 0);
    for (k, &(f, a, visible)) in pulses.iter().enumerate() {
        let d = dt - f as f32 / 60.0;
        if d < 0.0 {
            continue;
        }
        let hold = d <= 1.0 / 60.0;
        let l = if hold { a } else { a * (-d / DECAY).exp() };
        if l > light {
            (light, which) = (l, k);
        }
        if visible {
            bolt = bolt.max(if hold { a } else { a * (-d / (DECAY * 0.6)).exp() });
        }
    }
    // the decays have run out by TAIL
    if dt > TAIL {
        return (0.0, 0.0, which);
    }
    (light, bolt, which)
}

/// How much of the main channel the leader has drawn `dt` seconds from the main stroke (0..1, from the cloud down; 1 from
/// the stroke on, 0 before the leader starts) (#810) [design choice: the stepped leader of a real strike, smoothed].
pub fn leader(dt: f32) -> f32 {
    let l = LIGHTNING_LEADER.get();
    if dt >= 0.0 || l <= 0.0 {
        return 1.0;
    }
    ((dt + l) / l).clamp(0.0, 1.0)
}

/// The leader's own brightness `dt` seconds from the stroke (0 outside the leader): faint, brighter as it nears the ground.
fn leader_glow(dt: f32) -> f32 {
    let l = LIGHTNING_LEADER.get();
    if dt >= 0.0 || l <= 0.0 || dt < -l {
        return 0.0;
    }
    LIGHTNING_LEADER_GAIN.get() * (0.6 + 0.4 * leader(dt))
}

/// The channel's width factor `dt` seconds from the stroke: `LEADER_WIDTH` for the leader, `LIGHTNING_CONTACT_WIDTH` for
/// the stroke's first 60 Hz frame, then back to 1 within a few frames (#810).
pub fn contact_width(dt: f32) -> f32 {
    let k = LIGHTNING_CONTACT_WIDTH.get().max(1.0);
    if dt < 0.0 {
        LEADER_WIDTH
    } else if dt <= 1.0 / 60.0 {
        k
    } else {
        1.0 + (k - 1.0) * (-(dt - 1.0 / 60.0) / CONTACT_DECAY).exp()
    }
}

/// A channel of a bolt: points in the bolt's own frame (x across, y up; the main channel runs from (≈0, 1) to (0, 0),
/// height 1), a width factor and an intensity.
#[derive(Clone, Debug, PartialEq)]
pub struct BoltPath {
    pub pts: Vec<[f32; 2]>,
    pub width: f32,
    pub intensity: f32,
}

/// A bolt: the main channel and its branches (after `storm_fx.py` `bolt_paths`).
#[derive(Clone, Debug, PartialEq)]
pub struct Bolt {
    pub paths: Vec<BoltPath>,
}

/// Watcom's LCG (as `grime::Lens`, `fx.rs`): the same bolt every time for one seed.
struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12345);
        ((self.0 >> 16) & 0x7fff) as f32 / 32768.0
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.next()
    }
    /// about N(0, 1) (the sum of three uniforms)
    fn normal(&mut self) -> f32 {
        (self.next() + self.next() + self.next() - 1.5) * 2.0
    }
    fn int(&mut self, a: usize, b: usize) -> usize {
        a + ((self.next() * (b - a + 1) as f32) as usize).min(b - a)
    }
}

/// Midpoint displacement from `p0` to `p1`, `depth` times: a jagged channel of `2^depth + 1` points.
fn channel(p0: [f32; 2], p1: [f32; 2], rng: &mut Rng, rough: f32, depth: u32) -> Vec<[f32; 2]> {
    let mut pts = vec![p0, p1];
    for _ in 0..depth {
        let mut out = vec![pts[0]];
        for w in pts.windows(2) {
            let (a, b) = (w[0], w[1]);
            let d = [b[0] - a[0], b[1] - a[1]];
            let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
            let n = [-d[1] / (len + 1e-9), d[0] / (len + 1e-9)];
            let off = rng.normal() * rough * len;
            out.push([(a[0] + b[0]) / 2.0 + n[0] * off, (a[1] + b[1]) / 2.0 + n[1] * off]);
            out.push(b);
        }
        pts = out;
    }
    pts
}

impl Bolt {
    /// Where the bolt of `seed` leaves the cloud (its main channel's first point; `Bolt::new` begins with the same draw).
    pub fn top(seed: u32) -> [f32; 2] {
        Self::start(&mut Rng(seed | 1))
    }

    fn start(rng: &mut Rng) -> [f32; 2] {
        [rng.normal() * 0.12, 1.0]
    }

    /// The bolt of `seed`: a main channel from the cloud (y 1) to the ground (y 0) with 2-4 branches, some with a sub-branch.
    pub fn new(seed: u32) -> Bolt {
        let mut rng = Rng(seed | 1);
        let start = Self::start(&mut rng);
        let main = channel(start, [0.0, 0.0], &mut rng, 0.16, 6);
        let mut paths = vec![BoltPath { pts: main.clone(), width: 1.0, intensity: 1.0 }];
        for _ in 0..rng.int(2, 4) {
            let i = rng.int(main.len() / 8, main.len() * 7 / 10);
            let p = main[i];
            let ang = if rng.next() < 0.5 { -1.0 } else { 1.0 } * rng.range(20.0, 55.0).to_radians();
            let len = rng.range(0.12, 0.35);
            let q = [p[0] + len * ang.sin(), (p[1] - len * ang.cos()).max(0.03)];
            let br = channel(p, q, &mut rng, 0.2, 4);
            let sub = rng.next() < 0.5;
            paths.push(BoltPath { pts: br.clone(), width: 0.55, intensity: rng.range(0.35, 0.6) });
            if sub {
                let j = rng.int(br.len() / 4, br.len() - 2);
                let a2 = ang + if rng.next() < 0.5 { -1.0 } else { 1.0 } * rng.range(15.0, 35.0).to_radians();
                let q2 = [br[j][0] + len * 0.4 * a2.sin(), (br[j][1] - len * 0.4 * a2.cos()).max(0.03)];
                paths.push(BoltPath { pts: channel(br[j], q2, &mut rng, 0.22, 3), width: 0.35, intensity: 0.3 });
            }
        }
        Bolt { paths }
    }

    /// #810: the height (bolt frame, 1 = the cloud, 0 = the ground) the leader has reached when `leader` (0..1) of the main
    /// channel `main` is drawn, by its length from the top; None = the whole bolt.
    pub fn front(main: &[[f32; 2]], leader: f32) -> Option<f32> {
        if leader >= 1.0 || main.len() < 2 {
            return None;
        }
        let seg = |w: &[[f32; 2]]| ((w[1][0] - w[0][0]).powi(2) + (w[1][1] - w[0][1]).powi(2)).sqrt();
        let mut left = leader.max(0.0) * main.windows(2).map(seg).sum::<f32>();
        for w in main.windows(2) {
            let l = seg(w);
            if left <= l {
                return Some(w[0][1] + (w[1][1] - w[0][1]) * (left / l.max(1e-9)));
            }
            left -= l;
        }
        Some(main[main.len() - 1][1])
    }

    /// #810: the part of a channel from its start down to the height `front` (cut where it first goes under), the whole of
    /// it with no front; empty when it starts under the front (a branch the leader has not reached).
    pub fn cut(pts: &[[f32; 2]], front: Option<f32>) -> Vec<[f32; 2]> {
        let Some(f) = front else { return pts.to_vec() };
        let mut out = Vec::new();
        for (k, &p) in pts.iter().enumerate() {
            if p[1] >= f {
                out.push(p);
                continue;
            }
            if k > 0 {
                let a = pts[k - 1];
                let s = (a[1] - f) / (a[1] - p[1]).max(1e-9);
                // a cut on the last point would leave a zero-length segment (a mitre of twice the width at the tip)
                if s > 1e-3 {
                    out.push([a[0] + (p[0] - a[0]) * s, f]);
                }
            }
            break;
        }
        out
    }

    /// The number of segments (each is a quad in the halo batch).
    pub fn segments(&self) -> usize {
        self.paths.iter().map(|p| p.pts.len().saturating_sub(1)).sum()
    }
}

#[cfg(test)]
mod tests;
