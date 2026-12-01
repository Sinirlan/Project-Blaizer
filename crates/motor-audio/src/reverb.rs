//! REMASTER (#752): the mixer's send/return reverb. Voices send a mono mix (`Mixer::set_send`) into one shared
//! reverb; its stereo return is added to the output ahead of the music. The shape of the space comes from `Env`
//! (phase 2 derives it from rays through the world around the listener):
//! - a pre-delay before the late tail;
//! - 8 early-reflection taps on the send, each with its own delay and left / right gain (the walls beside you);
//! - an 8-line feedback delay network for the late tail: a Householder mix, line lengths of distinct primes from
//!   about 29 to 97 ms, a one-pole high-frequency damping filter and a gain `10^(-3·len/(RT60·fs))` per line, so
//!   every path through the network falls 60 dB in RT60 seconds; decorrelated left / right output taps.
//!
//! [design choice] The late tail carries about the energy of what was sent, whatever its RT60 (`Set::norm`), so
//! `Env::wet` alone sets how loud the reverb is. Parameter changes ramp linearly across the next rendered block
//! (no zipper noise). A reverb with no `Env`, or one nobody sends to and whose tail has died, does not run at all:
//! the mixer's output is then bit for bit what it was without the bus (every CLASSIC sound).

motor_tune::tunable! {
    /// Acoustics (#752) [design choice]: trim of the reverb return, on top of each `Env::wet`.
    /// range: -24..12
    /// unit: dB
    /// area: Audio/Acoustics
    pub WET_TRIM_DB: f32 = 0.0;
    /// Acoustics (#752) [design choice]: the corner of the late tail's high-frequency damping that `Env::default`
    /// starts from (walls soak up the highs first, so a tail darkens as it dies).
    /// range: 1000..16000
    /// unit: Hz
    /// area: Audio/Acoustics
    pub DAMP_HZ: f32 = 6000.0;
}

/// Early-reflection taps of an `Env`.
pub const TAPS: usize = 8;
/// Delay lines of the late tail.
const LINES: usize = 8;
/// The longest pre-delay or early-tap delay, in seconds (a wall 80 m away answers after 0.47 s).
pub const MAX_DELAY_S: f32 = 0.5;
/// The shortest and the longest delay line, in milliseconds (spaced evenly in log between them).
const LINE_MS: (f32, f32) = (29.0, 97.0);
/// RT60s outside this range are clamped (seconds).
const RT60_RANGE: (f32, f32) = (0.05, 10.0);
/// A tail whose lines all stay below this for a block (-120 dB) is over: the reverb stops and clears.
const IDLE: f32 = 1e-6;
/// How the predelayed send enters each line (a Hadamard row, unit energy across the lines).
const IN: [f32; LINES] = [1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0, -1.0];
/// 1 / sqrt(LINES): `IN` carries the send's energy once
const IN_SCALE: f32 = 0.353_553_38;
/// Left and right output taps over the lines: two orthogonal Hadamard rows, so the two sides are decorrelated.
const OUT_L: [f32; LINES] = [1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0];
const OUT_R: [f32; LINES] = [1.0, 1.0, -1.0, -1.0, 1.0, 1.0, -1.0, -1.0];

/// The acoustic space around the listener.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Env {
    /// level of the return, linear (0 = dry); applies to the early taps and the late tail alike
    pub wet: f32,
    /// level of the late tail under `wet`, linear (1 = as loud as the send; 0 = the early taps only): a street with walls
    /// and no roof answers with its taps and little tail, a tunnel with both (#752 phase 2)
    pub late: f32,
    /// seconds for the late tail to fall by 60 dB (clamped to 0.05..10)
    pub rt60: f32,
    /// seconds from the send to the start of the late tail (0..`MAX_DELAY_S`)
    pub predelay: f32,
    /// corner of the late tail's high-frequency damping in Hz; 0 (or past Nyquist) = undamped
    pub damp_hz: f32,
    /// early reflections: (delay in seconds 0..`MAX_DELAY_S`, left gain, right gain)
    pub taps: [(f32, f32, f32); TAPS],
}

impl Default for Env {
    fn default() -> Self {
        Env { wet: 0.0, late: 1.0, rt60: 1.0, predelay: 0.02, damp_hz: DAMP_HZ.get(), taps: [(0.0, 0.0, 0.0); TAPS] }
    }
}

/// An `Env` in the reverb's own units at one rate: what ramps from block to block.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Set {
    wet: f32,
    late: f32,
    /// pre-delay in samples
    pre: f32,
    /// one-pole damping coefficient (0 = off)
    damp: f32,
    /// the late tail's energy normalisation
    norm: f32,
    gain: [f32; LINES],
    /// (delay in samples, left gain, right gain)
    tap: [(f32, f32, f32); TAPS],
}

impl Set {
    fn new(e: &Env, rate: u32, len: &[usize; LINES], max_delay: f32, trim: f32) -> Set {
        let fs = rate.max(1) as f32;
        let rt60 = if e.rt60.is_finite() { e.rt60.clamp(RT60_RANGE.0, RT60_RANGE.1) } else { RT60_RANGE.1 };
        let delay = |s: f32| if s.is_finite() { (s * fs).clamp(0.0, max_delay) } else { 0.0 };
        let finite = |g: f32| if g.is_finite() { g } else { 0.0 };
        let gain = len.map(|n| 10f32.powf(-3.0 * n as f32 / (rt60 * fs)));
        // energy normalisation of an impulse's tail: the first pass leaves the mean of the g², every later pass about
        // the g² of an average line, so the whole tail holds first / (1 - g²); `norm` scales that to 1
        let first = gain.iter().map(|g| g * g).sum::<f32>() / LINES as f32;
        let mean = len.iter().sum::<usize>() as f32 / LINES as f32;
        let g2 = 10f32.powf(-6.0 * mean / (rt60 * fs));
        let norm = ((1.0 - g2).max(0.0) / first.max(1e-12)).sqrt();
        let damp = if e.damp_hz > 0.0 && e.damp_hz < 0.49 * fs { (-std::f32::consts::TAU * e.damp_hz / fs).exp() } else { 0.0 };
        Set { wet: finite(e.wet).max(0.0) * trim, late: finite(e.late).max(0.0), pre: delay(e.predelay), damp, norm, gain, tap: e.taps.map(|(d, l, r)| (delay(d), finite(l), finite(r))) }
    }

    fn lerp(&self, b: &Set, t: f32) -> Set {
        let m = |x: f32, y: f32| x + (y - x) * t;
        Set {
            wet: m(self.wet, b.wet),
            late: m(self.late, b.late),
            pre: m(self.pre, b.pre),
            damp: m(self.damp, b.damp),
            norm: m(self.norm, b.norm),
            gain: std::array::from_fn(|i| m(self.gain[i], b.gain[i])),
            tap: std::array::from_fn(|i| (m(self.tap[i].0, b.tap[i].0), m(self.tap[i].1, b.tap[i].1), m(self.tap[i].2, b.tap[i].2))),
        }
    }
}

fn is_prime(n: usize) -> bool {
    n >= 2 && (2..).take_while(|d| d * d <= n).all(|d| !n.is_multiple_of(d))
}

/// The delay lines' lengths at `rate`: distinct primes (so no two lines share a period) near `LINE_MS`.
fn line_lengths(rate: u32) -> [usize; LINES] {
    let step = (LINE_MS.1 / LINE_MS.0).powf(1.0 / (LINES - 1) as f32);
    let mut out = [0; LINES];
    let mut prev = 1;
    for (i, o) in out.iter_mut().enumerate() {
        let mut n = ((LINE_MS.0 * step.powi(i as i32) * rate as f32 / 1000.0).round() as usize).max(prev + 1);
        while !is_prime(n) {
            n += 1;
        }
        *o = n;
        prev = n;
    }
    out
}

/// The reverb bus (see the module doc). Owned by the `Mixer`.
#[derive(Default)]
pub struct Reverb {
    /// the space asked for; None = the bus is off (a running tail fades out over one block, then stops)
    target: Option<Env>,
    /// the rate the buffers are laid out for (0 = not yet)
    rate: u32,
    /// the parameters the last block ended on
    cur: Set,
    /// the send's history, read by the pre-delay and the early taps
    input: Vec<f32>,
    wpos: usize,
    len: [usize; LINES],
    lines: [Vec<f32>; LINES],
    idx: [usize; LINES],
    /// the damping filters' state
    lp: [f32; LINES],
    running: bool,
    /// samples since the send was last non-zero
    quiet: usize,
}

impl Reverb {
    pub fn set_env(&mut self, env: Option<Env>) {
        self.target = env;
    }

    pub fn env(&self) -> Option<Env> {
        self.target
    }

    /// Voices may send (an `Env` is set).
    pub fn accepts(&self) -> bool {
        self.target.is_some()
    }

    /// A tail is playing (it may still be heard after the sends stopped or the `Env` went away).
    pub fn running(&self) -> bool {
        self.running
    }

    /// Lay the buffers out for `rate` (a new output device can bring a new rate); the tail starts over.
    fn alloc(&mut self, rate: u32) {
        self.rate = rate;
        self.len = line_lengths(rate);
        self.input = vec![0.0; (MAX_DELAY_S * rate as f32).ceil() as usize + 2];
        self.lines = self.len.map(|n| vec![0.0; n]);
        self.reset();
    }

    fn reset(&mut self) {
        self.input.iter_mut().for_each(|s| *s = 0.0);
        self.lines.iter_mut().for_each(|l| l.iter_mut().for_each(|s| *s = 0.0));
        (self.wpos, self.idx, self.lp, self.running, self.quiet) = (0, [0; LINES], [0.0; LINES], false, 0);
    }

    fn set_for(&self, e: &Env) -> Set {
        Set::new(e, self.rate, &self.len, (self.input.len() - 2) as f32, 10f32.powf(WET_TRIM_DB.get() / 20.0))
    }

    /// The send's value `d` samples ago (linear interpolation between samples; 0 = the one just written).
    #[inline]
    fn read(&self, d: f32) -> f32 {
        let n = self.input.len();
        let i = d as usize;
        let t = d - i as f32;
        let a = self.input[(self.wpos + n - i) % n];
        let b = self.input[(self.wpos + 2 * n - i - 1) % n];
        a + (b - a) * t
    }

    /// Add the return of `send` (mono, one sample per frame; None = nothing sent) to `out` (interleaved,
    /// `channels` per frame) at `rate`. Does nothing, not even a float operation on `out`, while no tail plays and
    /// nothing is sent.
    pub fn process(&mut self, send: Option<&[f32]>, out: &mut [f32], channels: usize, rate: u32) {
        let channels = channels.max(1);
        let frames = out.len() / channels;
        let send = send.filter(|_| self.target.is_some()).map(|s| &s[..frames.min(s.len())]);
        let fed = send.is_some_and(|s| s.iter().any(|&x| x != 0.0));
        if rate != self.rate {
            if !self.running && !fed {
                return;
            }
            self.alloc(rate);
        }
        if !self.running {
            let Some(e) = self.target.filter(|_| fed) else { return };
            self.cur = self.set_for(&e);
            self.running = true;
        }
        let to = match self.target {
            Some(e) => self.set_for(&e),
            None => Set { wet: 0.0, ..self.cur },
        };
        let ramp = to != self.cur;
        let inv = 1.0 / frames.max(1) as f32;
        let n_in = self.input.len();
        let mut peak = 0.0f32;
        for f in 0..frames {
            let p = if ramp { self.cur.lerp(&to, (f + 1) as f32 * inv) } else { to };
            let x = send.and_then(|s| s.get(f)).copied().unwrap_or(0.0);
            self.quiet = if x != 0.0 { 0 } else { self.quiet.saturating_add(1) };
            self.wpos = (self.wpos + 1) % n_in;
            self.input[self.wpos] = x;
            // early reflections
            let (mut el, mut er) = (0.0, 0.0);
            for &(d, gl, gr) in &p.tap {
                if gl != 0.0 || gr != 0.0 {
                    let s = self.read(d);
                    el += s * gl;
                    er += s * gr;
                }
            }
            // late tail: line outputs, damped and attenuated, Householder-mixed back in with the pre-delayed send
            let pd = self.read(p.pre) * IN_SCALE;
            let mut y = [0.0f32; LINES];
            for (i, yi) in y.iter_mut().enumerate() {
                let o = self.lines[i][self.idx[i]];
                self.lp[i] = o + (self.lp[i] - o) * p.damp;
                *yi = self.lp[i] * p.gain[i];
                peak = peak.max(yi.abs());
            }
            let h = y.iter().sum::<f32>() * (2.0 / LINES as f32);
            let (mut ll, mut lr) = (0.0, 0.0);
            for (i, &yi) in y.iter().enumerate() {
                self.lines[i][self.idx[i]] = yi - h + IN[i] * pd;
                self.idx[i] = (self.idx[i] + 1) % self.len[i];
                ll += OUT_L[i] * yi;
                lr += OUT_R[i] * yi;
            }
            let l = p.wet * (el + p.late * p.norm * ll);
            let r = p.wet * (er + p.late * p.norm * lr);
            if channels == 1 {
                out[f] += (l + r) * std::f32::consts::FRAC_1_SQRT_2;
            } else {
                out[f * channels] += l;
                out[f * channels + 1] += r;
            }
        }
        self.cur = to;
        // off and faded, or nothing sent for longer than the longest tap and the tail is below hearing: stop paying
        if self.target.is_none() || (self.quiet > n_in && peak < IDLE) {
            self.reset();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FS: u32 = 44100;

    fn env(rt60: f32, damp_hz: f32) -> Env {
        Env { wet: 1.0, late: 1.0, rt60, predelay: 0.0, damp_hz, taps: [(0.0, 0.0, 0.0); TAPS] }
    }

    /// The stereo response of `e` to a unit impulse, `secs` long, rendered in blocks of 512 frames.
    fn impulse(e: Env, secs: f32) -> Vec<f32> {
        let mut r = Reverb::default();
        r.set_env(Some(e));
        let frames = (secs * FS as f32) as usize;
        let mut out = vec![0.0; 2 * frames];
        let mut send = vec![0.0; 512];
        send[0] = 1.0;
        for (b, chunk) in out.chunks_mut(2 * 512).enumerate() {
            r.process(Some(&send[..chunk.len() / 2]), chunk, 2, FS);
            if b == 0 {
                send[0] = 0.0;
            }
        }
        out
    }

    /// RT60 from the Schroeder decay curve of `x` (a mono signal), fitted between -5 and -25 dB (T20).
    fn rt60_of(x: &[f32]) -> f32 {
        let mut edc: Vec<f64> = x.iter().map(|&s| (s as f64) * (s as f64)).collect();
        for i in (0..edc.len() - 1).rev() {
            edc[i] += edc[i + 1];
        }
        let total = edc[0];
        let at = |db: f64| edc.iter().position(|&e| 10.0 * (e / total).log10() < db).expect("decays that far") as f32;
        3.0 * (at(-25.0) - at(-5.0)) / FS as f32
    }

    fn left(x: &[f32]) -> Vec<f32> {
        x.iter().step_by(2).copied().collect()
    }

    fn one_pole(x: &[f32], hz: f32, high: bool) -> Vec<f32> {
        let a = (-std::f32::consts::TAU * hz / FS as f32).exp();
        let mut z = 0.0;
        x.iter().map(|&s| {
            z = s + (z - s) * a;
            if high { s - z } else { z }
        }).collect()
    }

    #[test]
    fn line_lengths_are_distinct_primes_in_range() {
        let l = line_lengths(FS);
        assert!(l.windows(2).all(|w| w[0] < w[1]) && l.iter().all(|&n| is_prime(n)), "{l:?}");
        assert!((l[0] as f32 / FS as f32 - 0.029).abs() < 0.001 && (l[7] as f32 / FS as f32 - 0.097).abs() < 0.001, "{l:?}");
        // tiny rates still give distinct primes
        let l = line_lengths(100);
        assert!(l.windows(2).all(|w| w[0] < w[1]) && l.iter().all(|&n| is_prime(n)), "{l:?}");
    }

    #[test]
    fn impulse_decays_at_the_target_rt60() {
        for rt in [0.5, 1.5, 3.0] {
            let out = impulse(env(rt, 0.0), 1.6 * rt);
            for (side, x) in [("left", left(&out)), ("right", out.iter().skip(1).step_by(2).copied().collect())] {
                let got = rt60_of(&x);
                assert!((got / rt - 1.0).abs() < 0.1, "RT60 {rt} s undamped, {side}: {got} s");
            }
            // damped: the lows still decay at the target, the highs faster
            let out = left(&impulse(env(rt, DAMP_HZ.get()), 1.6 * rt));
            let low = rt60_of(&one_pole(&out, 150.0, false));
            assert!((low / rt - 1.0).abs() < 0.1, "RT60 {rt} s damped, below 150 Hz: {low} s");
            let high = rt60_of(&one_pole(&out, 8000.0, true));
            assert!(high < 0.8 * rt, "RT60 {rt} s damped, above 8 kHz: {high} s");
        }
    }

    #[test]
    fn tail_energy_does_not_follow_the_rt60() {
        let energy = |rt: f32| left(&impulse(env(rt, 0.0), 2.0 * rt)).iter().map(|&s| (s * s) as f64).sum::<f64>();
        let (short, long) = (energy(0.3), energy(3.0));
        let db = 10.0 * (long / short).log10();
        assert!(db.abs() < 3.0, "a 3 s tail is {db} dB louder than a 0.3 s one");
        assert!((10.0 * short.log10()).abs() < 3.0, "a unit impulse's tail holds {short}");
    }

    #[test]
    fn long_full_wet_tail_stays_bounded() {
        let mut r = Reverb::default();
        r.set_env(Some(env(3.5, 0.0)));
        let mut seed = 7u32;
        let mut noise = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 8) as f32 / (1 << 24) as f32 - 0.5) * 1.0
        };
        let (mut peak, mut first, mut last) = (0.0f32, 0.0f64, 0.0f64);
        let block = 441;
        for b in 0..12 * 100 {
            let send: Vec<f32> = (0..block).map(|_| if b < 200 { noise() } else { 0.0 }).collect();
            let mut out = vec![0.0; 2 * block];
            r.process(Some(&send), &mut out, 2, FS);
            assert!(out.iter().all(|s| s.is_finite()), "block {b}");
            peak = out.iter().fold(peak, |a, s| a.max(s.abs()));
            let e: f64 = out.iter().map(|&s| (s * s) as f64).sum();
            if (200..300).contains(&b) {
                first += e;
            }
            if b >= 1100 {
                last += e;
            }
        }
        // 2 s of noise at peak 0.5 (RMS 0.29), then 10 s of tail
        assert!(peak < 2.0, "peak {peak}");
        // the last second, 9 s after the send stopped, is about 9 / 3.5 x 60 dB down
        assert!(10.0 * (last / first).log10() < -120.0, "tail fell {} dB", 10.0 * (last / first).log10());
    }

    #[test]
    fn early_tap_lands_on_its_side_at_its_delay() {
        let mut e = env(0.2, 0.0);
        e.predelay = MAX_DELAY_S;
        e.taps[3] = (0.010, 0.8, 0.0);
        e.taps[5] = (0.0205, 0.0, 0.5);
        let out = impulse(e, 0.1);
        let (l, r) = (left(&out), out.iter().skip(1).step_by(2).copied().collect::<Vec<f32>>());
        assert!((l[441] - 0.8).abs() < 1e-6 && r[441].abs() < 1e-6, "10 ms: {} {}", l[441], r[441]);
        // 20.5 ms = 904.05 samples: split between two samples
        assert!((r[904] + r[905] - 0.5).abs() < 1e-5 && l[904].abs() < 1e-6, "20.5 ms: {} {}", r[904], r[905]);
        // nothing else before the pre-delay
        let other: f32 = l.iter().chain(r.iter()).map(|s| s.abs()).sum::<f32>() - 0.8 - 0.5;
        assert!(other.abs() < 1e-4, "{other}");
    }

    #[test]
    fn late_zero_leaves_the_taps_only() {
        let mut e = env(1.0, 0.0);
        e.taps[0] = (0.010, 0.8, 0.8);
        let full = impulse(e, 1.0);
        e.late = 0.0;
        let taps = impulse(e, 1.0);
        let energy = |x: &[f32]| x.iter().map(|s| s * s).sum::<f32>();
        // the taps alone: the one tap on both sides; with the tail: that plus the tail's energy (about the impulse's)
        assert!((energy(&taps) - 2.0 * 0.64).abs() < 1e-4, "taps only: {}", energy(&taps));
        assert!(energy(&full) > energy(&taps) + 0.5, "with the tail: {}", energy(&full));
    }

    #[test]
    fn a_wet_change_ramps_across_the_block() {
        let mut r = Reverb::default();
        let mut e = env(0.2, 0.0);
        e.predelay = MAX_DELAY_S;
        e.taps[0] = (0.0, 1.0, 1.0);
        e.wet = 0.5;
        r.set_env(Some(e));
        let send = vec![1.0; 100];
        let mut out = vec![0.0; 200];
        r.process(Some(&send), &mut out, 2, FS);
        assert!(out.iter().all(|&s| (s - 0.5).abs() < 1e-6));
        e.wet = 1.0;
        r.set_env(Some(e));
        let mut out = vec![0.0; 200];
        r.process(Some(&send), &mut out, 2, FS);
        assert!((out[0] - 0.505).abs() < 1e-5 && (out[198] - 1.0).abs() < 1e-6, "{} .. {}", out[0], out[198]);
        let step = out.iter().step_by(2).collect::<Vec<_>>().windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0f32, f32::max);
        assert!(step < 0.006, "{step}");
    }

    #[test]
    fn rate_change_reallocates_and_stays_finite() {
        let mut r = Reverb::default();
        let mut e = env(2.0, 5000.0);
        e.predelay = 0.03;
        e.taps[0] = (0.012, 0.5, 0.2);
        r.set_env(Some(e));
        for rate in [44100, 48000, 22050, 96000] {
            // 0.1 s: past the pre-delay and the tap
            let n = rate as usize / 10;
            let send: Vec<f32> = (0..n).map(|i| (i as f32 * 0.05).sin()).collect();
            let mut out = vec![0.0; 2 * n];
            r.process(Some(&send), &mut out, 2, rate);
            assert_eq!(r.rate, rate);
            assert_eq!(r.len, line_lengths(rate));
            assert_eq!(r.input.len(), (MAX_DELAY_S * rate as f32).ceil() as usize + 2);
            assert!(r.lines.iter().zip(r.len).all(|(l, n)| l.len() == n));
            assert!(out.iter().all(|s| s.is_finite()) && out.iter().any(|&s| s != 0.0), "{rate}");
        }
    }

    #[test]
    fn junk_env_values_stay_finite() {
        let mut r = Reverb::default();
        r.set_env(Some(Env { wet: f32::NAN, late: f32::NAN, rt60: f32::INFINITY, predelay: -1.0, damp_hz: f32::NAN, taps: [(f32::NAN, f32::INFINITY, 1.0); TAPS] }));
        let mut out = vec![0.0; 200];
        r.process(Some(&[1.0; 100]), &mut out, 2, FS);
        assert!(out.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn tail_stops_when_it_dies_or_the_env_goes() {
        let mut r = Reverb::default();
        r.set_env(Some(env(0.3, 0.0)));
        let mut out = vec![0.0; 2 * 512];
        r.process(Some(&[1.0; 512]), &mut out, 2, FS);
        assert!(r.running());
        // nothing sent: it rings out, then stops (well before 2 s: 0.3 s per 60 dB, 120 dB + the 0.5 s tap line)
        for _ in 0..(2 * FS as usize / 512) {
            r.process(Some(&[0.0; 512]), &mut out, 2, FS);
        }
        assert!(!r.running());
        // 0.2 s of send: the tail is in every line
        for _ in 0..17 {
            r.process(Some(&[1.0; 512]), &mut out, 2, FS);
        }
        assert!(r.running());
        // the env goes: one more block fades it out to nothing
        r.set_env(None);
        let mut out = vec![0.0; 2 * 512];
        r.process(Some(&[1.0; 512]), &mut out, 2, FS);
        assert!(!r.running());
        let peak = out.iter().fold(0.0f32, |a, s| a.max(s.abs()));
        assert!(peak > 0.01 && out[out.len() - 2] == 0.0 && out[out.len() - 1] == 0.0, "peak {peak}, end {}", out[out.len() - 2]);
        assert!(r.lines.iter().all(|l| l.iter().all(|&s| s == 0.0)), "cleared");
    }
}
