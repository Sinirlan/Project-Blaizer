//! REMASTER rain (#201 phase 7) [design choice, not in the original]: lightning and thunder in a heavy-rain race.
//!
//! Stateless, like `cheats::hell_flash` (#316): the strikes are a hash of the race clock, so a shot, a replay, a seek
//! and the sound all agree and nothing is stored or recorded. The race clock is `Race::since_init_s`, the countdown
//! included. Time is cut into slots of `LIGHTNING_MEAN / rate` seconds; slot i holds one strike somewhere in its middle
//! two thirds, so the gaps run from a third of a slot to one and two thirds (8 to 40 s at the default).
//!
//! A strike has a main stroke at `t`, a flash envelope round it (the pulse pattern of `re-notes/tools/storm_fx.py`, #611),
//! a bolt (`Bolt`: a jagged channel with branches, made from the strike's seed), a bearing and a distance. The thunder is
//! heard `km * 1000 / SOUND_SPEED` seconds after the stroke (`race_audio.rs`). The picture is `render.rs`
//! (`Frame::storm`, `Globals::gain.w`, the bolt in the halo batch, the flash terms in shader.wgsl).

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
}

/// Metres per second, for the delay of the thunder.
pub const SOUND_SPEED: f32 = 343.0;
/// How long before the main stroke the first faint pulse comes, and how long after it the flash and the bolt are gone (s).
pub const PRE: f32 = 5.0 / 60.0;
pub const TAIL: f32 = 0.9;
/// Share of a full strike the farthest one flashes with.
const FAR_FLOOR: f32 = 0.3;

/// The flash pulses of one strike (frames at 60 fps from the main stroke, strength, whether the bolt shows), after
/// `storm_fx.py` `PULSES` (#611): a faint pre-flash, the main stroke, and a few flickering re-strikes.
const PULSES: [(i32, f32, bool); 9] =
    [(-5, 0.25, false), (-4, 0.15, false), (0, 1.0, true), (1, 0.7, true), (2, 0.2, true), (4, 0.75, true), (5, 0.35, true), (8, 0.55, true), (9, 0.3, true)];
/// Seconds of the exponential tail after each pulse.
const DECAY: f32 = 0.12;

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
}

/// The flash at one moment: `light` (0..1, the sky, ambient and exposure) and `bolt` (0..1, the channel), of `strike`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flash {
    pub light: f32,
    pub bolt: f32,
    pub strike: Strike,
}

/// The storm of one race: where its strikes fall in time. `rate` is strikes per mean slot (`WeatherLook::lightning`; 0 =
/// none), `force` a race time for one extra strike straight ahead (`--lightning`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Storm {
    pub seed: u32,
    pub rate: f32,
    pub force: Option<f32>,
}

/// What a frame (or the audio) needs to know about the storm: the race's seed, its clock and the forced strike.
/// `Session::storm_clock`; the rate comes from the weather look.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    pub seed: u32,
    pub t: f32,
    pub force: Option<f32>,
}

impl Clock {
    pub fn storm(&self, rate: f32) -> Storm {
        Storm { seed: self.seed, rate, force: self.force }
    }
}

/// A well-mixed u32 of (seed, slot, salt): the strike's dice.
fn mix(seed: u32, i: i64, salt: u32) -> u32 {
    let mut h = seed ^ (i as u32).wrapping_mul(0x9e37_79b1) ^ salt.wrapping_mul(0x85eb_ca6b);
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
    pub fn new(seed: u32, rate: f32, force: Option<f32>) -> Storm {
        Storm { seed, rate, force }
    }

    /// The slot length (s), None when there is no storm.
    fn slot(&self) -> Option<f32> {
        (self.rate > 0.0 && self.rate.is_finite()).then(|| LIGHTNING_MEAN.get().max(1.0) / self.rate.min(10.0))
    }

    /// The strike of slot `i`.
    fn strike(&self, i: i64, slot: f32) -> Strike {
        let u = |salt| unit(mix(self.seed, i, salt));
        let km = 1.0 + 5.0 * u(3).powf(1.5);
        Strike {
            t: slot * (i as f32 + 1.0 / 6.0 + u(1) * 2.0 / 3.0),
            az: u(2) * std::f32::consts::TAU,
            km,
            seed: mix(self.seed, i, 4),
            clip: if km < 2.2 { 0 } else if km < 4.0 { 1 } else { 2 },
            forced: false,
        }
    }

    /// The forced strike: 2 km ahead, at a fixed bolt.
    fn forced(&self) -> Option<Strike> {
        self.force.map(|t| Strike { t, az: 0.0, km: 2.0, seed: 0x1234_5678, clip: 0, forced: true })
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
        for s in self.strikes_in(t - TAIL - 0.01, t + PRE + 0.01) {
            let (light, bolt) = envelope(t - s.t);
            let light = light * s.strength();
            if light > 0.001 && best.is_none_or(|b| light > b.light) {
                best = Some(Flash { light, bolt: bolt * s.strength(), strike: s });
            }
        }
        best
    }
}

/// Light and bolt strength `dt` seconds from the main stroke (both 0..1; after `storm_fx.py` `envelope`): each pulse
/// holds its strength for one 60 Hz frame, then decays; the bolt decays faster than the light.
pub fn envelope(dt: f32) -> (f32, f32) {
    let (mut light, mut bolt) = (0.0f32, 0.0f32);
    for (f, a, visible) in PULSES {
        let d = dt - f as f32 / 60.0;
        if d < 0.0 {
            continue;
        }
        let hold = d <= 1.0 / 60.0;
        light = light.max(if hold { a } else { a * (-d / DECAY).exp() });
        if visible {
            bolt = bolt.max(if hold { a } else { a * (-d / (DECAY * 0.6)).exp() });
        }
    }
    // the decays have run out by TAIL
    if dt > TAIL {
        return (0.0, 0.0);
    }
    (light, bolt)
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
    /// The bolt of `seed`: a main channel from the cloud (y 1) to the ground (y 0) with 2-4 branches, some with a sub-branch.
    pub fn new(seed: u32) -> Bolt {
        let mut rng = Rng(seed | 1);
        let start = [rng.normal() * 0.12, 1.0];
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

    /// The number of segments (each is a quad in the halo batch).
    pub fn segments(&self) -> usize {
        self.paths.iter().map(|p| p.pts.len().saturating_sub(1)).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(s: &Storm, until: f32) -> Vec<Strike> {
        s.strikes_in(0.0, until)
    }

    #[test]
    fn gaps_run_from_8_to_40_seconds_and_repeat() {
        for seed in [1, 7, seed_of(2, 3), seed_of(8, 10)] {
            let s = Storm::new(seed, 1.0, None);
            let v = all(&s, 3600.0);
            assert!(v.len() > 100, "{} strikes in an hour", v.len());
            for w in v.windows(2) {
                let gap = w[1].t - w[0].t;
                assert!((7.99..=40.01).contains(&gap), "gap {gap}");
            }
            assert_eq!(v, all(&s, 3600.0));
            assert!(v.iter().all(|k| (1.0..=6.0).contains(&k.km) && (0.0..std::f32::consts::TAU).contains(&k.az)));
        }
        // other races have other strikes
        assert_ne!(all(&Storm::new(1, 1.0, None), 600.0), all(&Storm::new(2, 1.0, None), 600.0));
    }

    #[test]
    fn no_rate_no_storm_but_a_forced_strike_still_comes() {
        let s = Storm::new(5, 0.0, None);
        assert!(all(&s, 3600.0).is_empty() && s.flash_at(30.0).is_none());
        assert!(Storm::new(5, f32::NAN, None).flash_at(30.0).is_none());
        let f = Storm::new(5, 0.0, Some(12.0));
        assert_eq!(all(&f, 100.0).len(), 1);
        let fl = f.flash_at(12.0).expect("flash at the stroke");
        assert!(fl.strike.forced && fl.light > 0.0 && fl.bolt > 0.99 * fl.strike.strength());
        assert!(f.flash_at(11.0).is_none() && f.flash_at(14.0).is_none());
    }

    #[test]
    fn the_flash_follows_the_pulse_pattern() {
        let s = Storm::new(5, 0.0, Some(20.0));
        // a faint pre-flash with no bolt, the peak at the stroke, a re-strike, nothing after TAIL
        let pre = s.flash_at(20.0 - 5.0 / 60.0 + 0.004).expect("pre-flash");
        assert!(pre.light > 0.0 && pre.bolt == 0.0);
        let peak = s.flash_at(20.0).unwrap();
        let after = s.flash_at(20.0 + 3.0 / 60.0).unwrap();
        assert!(peak.light > after.light && after.light > 0.0);
        assert!(s.flash_at(20.0 + TAIL + 0.01).is_none());
        // the light never exceeds 1 and the bolt fades before the light
        for k in 0..100 {
            let (l, b) = envelope(k as f32 * 0.01 - 0.1);
            assert!((0.0..=1.0).contains(&l) && (0.0..=1.0).contains(&b));
        }
        assert!(envelope(0.5).1 < envelope(0.5).0);
    }

    #[test]
    fn farther_strikes_flash_weaker() {
        let near = Strike { t: 0.0, az: 0.0, km: 1.0, seed: 1, clip: 0, forced: false };
        let far = Strike { km: 6.0, ..near };
        assert_eq!(near.strength(), 1.0);
        assert!((far.strength() - FAR_FLOOR).abs() < 1e-6);
        assert!((far.thunder_t() - 17.49).abs() < 0.05);
    }

    #[test]
    fn each_clap_is_heard_once_whatever_the_frame_rate() {
        let s = Storm::new(seed_of(2, 3), 1.0, Some(50.0));
        let truth: Vec<f32> = {
            let mut v: Vec<f32> = all(&s, 400.0).iter().map(Strike::thunder_t).filter(|&t| t > 0.0 && t <= 300.0).collect();
            v.sort_by(f32::total_cmp);
            v
        };
        assert!(truth.len() > 8);
        for dt in [1.0 / 60.0, 1.0 / 30.0, 0.5, 2.0] {
            let (mut t, mut heard) = (0.0f32, Vec::new());
            while t < 300.0 {
                let n = t + dt;
                heard.extend(s.thunder_between(t, n).iter().map(Strike::thunder_t));
                t = n;
            }
            heard.retain(|&h| h <= t);
            let want: Vec<f32> = truth.iter().copied().filter(|&h| h <= t).collect();
            assert_eq!(heard.len(), want.len(), "dt {dt}");
        }
    }

    #[test]
    fn a_bolt_is_a_branched_channel_that_is_always_the_same() {
        let b = Bolt::new(0xdead_beef);
        assert_eq!(b, Bolt::new(0xdead_beef));
        assert_ne!(b, Bolt::new(0xdead_bee0));
        assert!((3..=9).contains(&b.paths.len()), "{} paths", b.paths.len());
        assert!(b.segments() <= 200, "{} segments", b.segments());
        let main = &b.paths[0];
        assert_eq!((main.pts.first().unwrap()[1], main.pts.last().unwrap()), (1.0, &[0.0, 0.0]));
        for p in &b.paths {
            assert!(p.pts.iter().all(|q| q[0].abs() < 1.5 && q[1] > -0.1 && q[1] < 1.2), "path escapes its sheet");
        }
    }
}
