//! REMASTER (#776): water sounds made in code, no recordings: the swish of a tyre in a shallow puddle, the wash of one in deep
//! water, and the splash and plunge of a wheel running into them. All clips are deterministic (seeded), mono at `RATE`, peaking
//! at `PEAK`.
//!
//! Each clip is a noise bed shaped by state-variable filters, plus the bubbles that make water sound like water. The bubbles use
//! K. van den Doel's model ("Physically-based models for liquid sounds", ACM TAP 2005; also in A. Farnell, *Designing Sound*):
//! `a * sin(2pi * integral f) * exp(-d t)`, where `f(t) = f0 * (1 + XI * d t)` (the pitch rises as the bubble settles) and
//! `d = 0.13 f0 + 0.0072 f0^1.5`. A big bubble is low and rings longer; a small one is a short high click.
//! [design choice]: the bands, rates and envelopes below are tuned by measurement (spectral centroid, level) and by ear.

use std::f32::consts::{PI, TAU};

/// The clips' sample rate (Hz).
pub const RATE: u32 = 32_000;
/// Peak of every clip.
const PEAK: f32 = 0.7;
/// van den Doel's rise factor of the bubble pitch.
const XI: f32 = 0.1;
/// A loop's crossfade, the end over the start (s).
const LOOP_FADE_S: f32 = 0.5;

/// Swish loop (a tyre in a shallow puddle): its length (s), noise band (Hz), and bubbles per second with their pitch range (Hz).
const SWISH_S: f32 = 3.0;
const SWISH_BAND: (f32, f32) = (900.0, 6500.0);
const SWISH_BUBBLES: (f32, f32, f32) = (60.0, 1800.0, 4500.0);
/// Wash loop (a tyre ploughing deep water): length, noise band, the low body's corner (Hz), bubbles per second and range.
const WASH_S: f32 = 4.0;
const WASH_BAND: (f32, f32) = (140.0, 2200.0);
const WASH_BODY_HZ: f32 = 320.0;
const WASH_BUBBLES: (f32, f32, f32) = (260.0, 280.0, 1400.0);
/// Splash (a wheel into a puddle): length (s), the burst's decay (s) and low-pass sweep (Hz, from, to), droplets and range.
const SPLASH_S: f32 = 0.5;
const SPLASH_DECAY_S: f32 = 0.07;
const SPLASH_SWEEP: (f32, f32) = (9000.0, 1600.0);
const SPLASH_DROPS: (usize, f32, f32) = (34, 1100.0, 4200.0);
/// Plunge (a wheel into deep water): length (s), the thump's pitch (Hz), burst decay (s) and sweep, gulps and droplets.
const PLUNGE_S: f32 = 0.85;
const PLUNGE_THUMP_HZ: (f32, f32) = (80.0, 120.0);
const PLUNGE_DECAY_S: f32 = 0.16;
const PLUNGE_SWEEP: (f32, f32) = (4500.0, 500.0);
const PLUNGE_DROPS: (usize, f32, f32) = (70, 500.0, 2600.0);

/// The water clips: mono samples at `RATE`.
pub struct WaterClips {
    /// shallow-puddle loop (seamless)
    pub swish: Vec<f32>,
    /// deep-water loop (seamless)
    pub wash: Vec<f32>,
    /// a wheel into a puddle, four variants
    pub splash: [Vec<f32>; 4],
    /// a wheel into deep water, two variants
    pub plunge: [Vec<f32>; 2],
}

impl WaterClips {
    /// Build every clip (a few milliseconds).
    pub fn make() -> WaterClips {
        WaterClips {
            swish: swish(0x5157_1001),
            wash: wash(0x3a5e_2002),
            splash: [0, 1, 2, 3].map(|k| splash(0x5b1a_0300 + k)),
            plunge: [0, 1].map(|k| plunge(0x9b07_0400 + k)),
        }
    }
}

/// xorshift32: the clips' random numbers.
struct Rng(u32);

impl Rng {
    fn new(seed: u32) -> Rng {
        Rng(seed.max(1))
    }
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    /// 0..1
    fn f(&mut self) -> f32 {
        (self.next() >> 8) as f32 / (1u32 << 24) as f32
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.f()
    }
    /// log-uniform in a..b (pitches)
    fn log_range(&mut self, a: f32, b: f32) -> f32 {
        a * (b / a).powf(self.f())
    }
    /// white noise -1..1
    fn noise(&mut self) -> f32 {
        self.f() * 2.0 - 1.0
    }
}

/// A TPT state-variable filter (Zavalishin, "The Art of VA Filter Design"): stable when its corner moves every sample.
#[derive(Default)]
struct Svf {
    s1: f32,
    s2: f32,
}

impl Svf {
    /// (low-pass, band-pass, high-pass) of `x` at corner `hz`, resonance `q`.
    fn run(&mut self, x: f32, hz: f32, q: f32) -> (f32, f32, f32) {
        let g = (PI * (hz / RATE as f32).clamp(1e-5, 0.49)).tan();
        let k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let (a2, a3) = (g * a1, g * g * a1);
        let v3 = x - self.s2;
        let v1 = a1 * self.s1 + a2 * v3;
        let v2 = self.s2 + a2 * self.s1 + a3 * v3;
        self.s1 = 2.0 * v1 - self.s1;
        self.s2 = 2.0 * v2 - self.s2;
        (v2, v1, x - k * v1 - v2)
    }
}

/// Butterworth Q.
const BW: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// White noise through a 12 dB/oct high-pass at `lo` and a low-pass at `hi` (Hz), `n` samples.
fn band_noise(rng: &mut Rng, n: usize, lo: f32, hi: f32) -> Vec<f32> {
    let (mut h, mut l) = (Svf::default(), Svf::default());
    (0..n).map(|_| l.run(h.run(rng.noise(), lo, BW).2, hi, BW).0).collect()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

fn scale(x: &mut [f32], k: f32) {
    x.iter_mut().for_each(|v| *v *= k);
}

/// Scale to the peak `PEAK`.
fn normalise(mut x: Vec<f32>) -> Vec<f32> {
    let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak > 0.0 {
        scale(&mut x, PEAK / peak);
    }
    x
}

/// Add one bubble of pitch `f0` (Hz) and amplitude `amp` at sample `at`; `wrap` folds it round the end (a loop).
fn bubble(buf: &mut [f32], at: usize, f0: f32, amp: f32, wrap: bool) {
    let d = 0.13 * f0 + 0.0072 * f0.powf(1.5);
    // until exp(-d t) is under 1 %
    let len = ((4.6 / d) * RATE as f32) as usize + 1;
    let n = buf.len();
    let dt = 1.0 / RATE as f32;
    let mut phase = 0.0f32;
    for i in 0..len {
        let t = i as f32 * dt;
        let j = at + i;
        let j = if j < n {
            j
        } else if wrap {
            j % n
        } else {
            break;
        };
        // a short attack (a quarter of a period) so the bubble does not click in
        let attack = (t * f0 * 4.0).min(1.0);
        buf[j] += amp * attack * phase.sin() * (-d * t).exp();
        phase += TAU * f0 * (1.0 + XI * d * t) * dt;
    }
}

/// A smooth random curve with period `n` samples: a sum of sines with whole cycles per period, between `lo` and `hi` Hz,
/// scaled to -1..1. Seamless over a loop of `n` samples.
fn periodic_wobble(rng: &mut Rng, n: usize, lo: f32, hi: f32, parts: usize) -> Vec<f32> {
    let secs = n as f32 / RATE as f32;
    let waves: Vec<(f32, f32, f32)> = (0..parts)
        .map(|_| {
            let cycles = (rng.log_range(lo, hi) * secs).round().max(1.0);
            (TAU * cycles / n as f32, rng.range(0.0, TAU), rng.range(0.4, 1.0))
        })
        .collect();
    let mut w: Vec<f32> = (0..n).map(|i| waves.iter().map(|(k, p, a)| a * (k * i as f32 + p).sin()).sum()).collect();
    let peak = w.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
    scale(&mut w, 1.0 / peak);
    w
}

/// Fold a bed of `n + fade` samples into a seamless loop of `n`: the extra tail crossfades (equal power) over the start.
fn fold_loop(mut x: Vec<f32>, n: usize) -> Vec<f32> {
    let fade = x.len() - n;
    for i in 0..fade {
        let t = (i as f32 + 0.5) / fade as f32;
        let (a, b) = ((t * PI * 0.5).sin(), (t * PI * 0.5).cos());
        x[i] = x[i] * a + x[n + i] * b;
    }
    x.truncate(n);
    x
}

/// A loop: band noise at RMS 0.25, amplitude-moved by `wobble` (0..1 depth), bubbles at `rate`/s in `lo..hi` Hz at `amp`.
#[allow(clippy::too_many_arguments)]
fn water_loop(rng: &mut Rng, secs: f32, band: (f32, f32), slow: (f32, f32, f32), fast: (f32, f32, f32), bubbles: (f32, f32, f32), amp: (f32, f32)) -> Vec<f32> {
    let n = (secs * RATE as f32) as usize;
    let fade = (LOOP_FADE_S * RATE as f32) as usize;
    let mut bed = band_noise(rng, n + fade, band.0, band.1);
    let r = rms(&bed).max(1e-6);
    scale(&mut bed, 0.25 / r);
    let mut x = fold_loop(bed, n);
    // the level moves: a slow sway (the water sheet thickens and thins) and a fast flutter (turbulence)
    let sway = periodic_wobble(rng, n, slow.0, slow.1, 6);
    let flutter = periodic_wobble(rng, n, fast.0, fast.1, 8);
    for (i, v) in x.iter_mut().enumerate() {
        let m = 1.0 - slow.2 * 0.5 * (1.0 - sway[i]) - fast.2 * 0.5 * (1.0 - flutter[i]);
        *v *= m.max(0.0);
    }
    let count = (bubbles.0 * secs) as usize;
    for _ in 0..count {
        let at = rng.next() as usize % n;
        let f0 = rng.log_range(bubbles.1, bubbles.2);
        bubble(&mut x, at, f0, rng.range(amp.0, amp.1), true);
    }
    normalise(x)
}

/// The shallow-puddle loop: a bright hiss of thin water torn off the tread, small high bubbles.
fn swish(seed: u32) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    water_loop(&mut rng, SWISH_S, SWISH_BAND, (0.4, 2.0, 0.45), (9.0, 22.0, 0.25), SWISH_BUBBLES, (0.08, 0.3))
}

/// The deep-water loop: a darker roar with a low body, a strong turbulent flutter and a dense field of big bubbles (gurgle).
fn wash(seed: u32) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let mut x = water_loop(&mut rng, WASH_S, WASH_BAND, (0.5, 2.0, 0.35), (4.0, 12.0, 0.5), WASH_BUBBLES, (0.15, 0.6));
    // the low body: the mass of water shoved aside, its own slow sway
    let n = x.len();
    let fade = (LOOP_FADE_S * RATE as f32) as usize;
    let mut l = Svf::default();
    let mut body: Vec<f32> = (0..n + fade).map(|_| l.run(rng.noise(), WASH_BODY_HZ, 0.9).0).collect();
    let r = rms(&body).max(1e-6);
    scale(&mut body, 0.22 / r);
    let body = fold_loop(body, n);
    let sway = periodic_wobble(&mut rng, n, 1.0, 5.0, 6);
    for i in 0..n {
        x[i] += body[i] * (0.7 + 0.3 * sway[i]);
    }
    normalise(x)
}

/// A one-shot: a noise burst (3 ms attack, `decay` s) through a low-pass that sweeps `sweep.0` -> `sweep.1` Hz, then droplets
/// falling back (count, pitch range) thinning out over the clip; `secs` long, a 20 ms fade at the end.
fn burst(rng: &mut Rng, secs: f32, decay: f32, sweep: (f32, f32), hp: f32, drops: (usize, f32, f32), drop_amp: f32) -> Vec<f32> {
    let n = (secs * RATE as f32) as usize;
    let (mut h, mut l, mut sheet_h, mut sheet_l) = (Svf::default(), Svf::default(), Svf::default(), Svf::default());
    let sweep_tau = decay * 1.6;
    let mut x: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let env = (t / 0.003).min(1.0) * (-t / decay).exp();
            let hz = sweep.1 + (sweep.0 - sweep.1) * (-t / sweep_tau).exp();
            let core = l.run(h.run(rng.noise(), hp, BW).2, hz, 0.9).0;
            // the spray sheet: a thin high hiss that outlasts the burst a little, from 15 ms
            let sheet_env = if t < 0.015 { 0.0 } else { 0.3 * (-(t - 0.015) / (decay * 2.2)).exp() };
            let sheet = sheet_l.run(sheet_h.run(rng.noise(), 2200.0, BW).2, 7500.0, BW).0;
            core * env + sheet * sheet_env
        })
        .collect();
    // droplets landing: an exponential spread of times after the burst, quieter as they come later
    let spread = secs * 0.3;
    for _ in 0..drops.0 {
        let t = 0.02 + -spread * (1.0 - rng.f() * 0.97).ln();
        if t > secs - 0.03 {
            continue;
        }
        let at = (t * RATE as f32) as usize;
        let f0 = rng.log_range(drops.1, drops.2);
        let amp = drop_amp * rng.range(0.4, 1.0) * (-t / (secs * 0.45)).exp();
        bubble(&mut x, at, f0, amp, false);
    }
    let fade = (0.02 * RATE as f32) as usize;
    for i in 0..fade.min(n) {
        x[n - 1 - i] *= i as f32 / fade as f32;
    }
    x
}

/// A wheel into a puddle: a bright slap and spray, a patter of drops.
fn splash(seed: u32) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let decay = SPLASH_DECAY_S * rng.range(0.8, 1.25);
    let x = burst(&mut rng, SPLASH_S, decay, SPLASH_SWEEP, 250.0, SPLASH_DROPS, 0.35);
    normalise(x)
}

/// A wheel into deep water: a low thump, a heavy darker slap, big gulping bubbles, a long fall of drops.
fn plunge(seed: u32) -> Vec<f32> {
    let mut rng = Rng::new(seed);
    let decay = PLUNGE_DECAY_S * rng.range(0.85, 1.2);
    let mut x = burst(&mut rng, PLUNGE_S, decay, PLUNGE_SWEEP, 70.0, PLUNGE_DROPS, 0.3);
    // the thump: a sine falling to 70 % of its pitch, 5 ms attack
    let f0 = rng.range(PLUNGE_THUMP_HZ.0, PLUNGE_THUMP_HZ.1);
    let mut phase = 0.0f32;
    for (i, v) in x.iter_mut().enumerate() {
        let t = i as f32 / RATE as f32;
        let env = (t / 0.005).min(1.0) * (-t / 0.09).exp();
        if env < 1e-4 && t > 0.01 {
            break;
        }
        *v += 0.9 * env * phase.sin();
        phase += TAU * f0 * (0.7 + 0.3 * (-t / 0.06).exp()) / RATE as f32;
    }
    // gulps: a few big bubbles as the water closes in
    for _ in 0..7 {
        let at = (rng.range(0.02, 0.22) * RATE as f32) as usize;
        bubble(&mut x, at, rng.log_range(160.0, 520.0), rng.range(0.3, 0.7), false);
    }
    normalise(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A brightness measure in Hz: sum |x'| / sum |x| scaled so a sine of f Hz gives f (order-preserving, cheap).
    fn centroid(x: &[f32]) -> f32 {
        let d: f32 = x.windows(2).map(|w| (w[1] - w[0]).abs()).sum();
        let a: f32 = x.iter().map(|v| v.abs()).sum();
        d / a.max(1e-9) * RATE as f32 / TAU
    }

    fn all(c: &WaterClips) -> Vec<&Vec<f32>> {
        let mut v = vec![&c.swish, &c.wash];
        v.extend(c.splash.iter());
        v.extend(c.plunge.iter());
        v
    }

    #[test]
    fn clips_are_deterministic_finite_and_at_peak() {
        let (a, b) = (WaterClips::make(), WaterClips::make());
        for (x, y) in all(&a).into_iter().zip(all(&b)) {
            assert_eq!(x, y);
            assert!(x.iter().all(|v| v.is_finite()));
            let peak = x.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!((peak - PEAK).abs() < 1e-4, "peak {peak}");
        }
    }

    #[test]
    fn loops_are_seamless() {
        let c = WaterClips::make();
        for x in [&c.swish, &c.wash] {
            let mut steps: Vec<f32> = x.windows(2).map(|w| (w[1] - w[0]).abs()).collect();
            let seam = (x[0] - x[x.len() - 1]).abs();
            steps.sort_by(f32::total_cmp);
            let p99 = steps[steps.len() * 99 / 100];
            assert!(seam <= p99, "seam {seam} p99 {p99}");
        }
    }

    #[test]
    fn shallow_is_brighter_than_deep() {
        // the puddle sounds are bright, the deep ones dark; a plunge's spray tail keeps it brighter than the steady wash
        let c = WaterClips::make();
        let mean = |v: &[Vec<f32>]| v.iter().map(|x| centroid(x)).sum::<f32>() / v.len() as f32;
        let (s, sp, w, p) = (centroid(&c.swish), mean(&c.splash), centroid(&c.wash), mean(&c.plunge));
        assert!(s > 2.0 * w && sp > 1.5 * p && w < 1500.0, "swish {s} splash {sp} wash {w} plunge {p}");
    }
}
