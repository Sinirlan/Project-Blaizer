//! The numbers of the FPS counter (#545): the original's hidden debug overlay (race HUD 0x45c7c4,
//! 0x45cb06..0x45cfd1; re-notes/02-architecture "Debug FPS overlay").

/// Frame times kept for a graph (about 4 s at 60 fps).
pub const RING: usize = 240;
/// CLASSIC 0x45a273..0x45a29b: the frame time is clamped to this range [O].
const DT_MIN: f32 = 1e-5;
const DT_MAX: f32 = 1.0;
/// How often `sampled_fps` takes a new value, seconds (design choice).
const SAMPLE_S: f64 = 0.5;
/// REMASTER Modern counter (design choices, mockup `perf-overhaul/B-scope.html`): the graph's tops in ms, the share
/// of the ring that is slower than the 1 % low, and how many medians make a frame a slow one.
pub const SCALES_MS: [f32; 4] = [16.7, 33.3, 50.0, 100.0];
const LOW_SHARE: f32 = 0.01;
const SPIKE: f32 = 1.8;

/// CLASSIC `(int)(v * 100.0f)` (0x45cd0c, constant 0x4d518a): truncated in the x87's wider precision, so a
/// brake of 0.7 reads 69 [O].
pub fn percent(v: f32) -> i32 {
    (v as f64 * 100.0) as i32
}

#[derive(Clone, Debug)]
pub struct FrameStats {
    /// the latest frame time, clamped
    last: f32,
    /// frames and seconds since the reset, unpaused only (CLASSIC doubles 0x74efb0 / 0x74efb8)
    frames: f64,
    time: f64,
    ring: [f32; RING],
    /// the ring's next slot and how many of its slots hold a frame
    head: usize,
    len: usize,
    /// the running `SAMPLE_S` window, and the rate of the last full one
    window: (f64, u32),
    sampled: f32,
    /// the 1 % low rate, taken with `sampled`
    sampled_low: f32,
}

impl Default for FrameStats {
    fn default() -> FrameStats {
        FrameStats { last: DT_MAX, frames: 0.0, time: 0.0, ring: [0.0; RING], head: 0, len: 0, window: (0.0, 0), sampled: 0.0, sampled_low: 0.0 }
    }
}

impl FrameStats {
    /// One rendered frame of `dt` real seconds (the game's step clamp not applied). A paused frame counts for the
    /// current rate but not for the mean (CLASSIC 0x45baa9).
    pub fn push(&mut self, dt: f32, paused: bool) {
        self.last = if dt.is_nan() { DT_MAX } else { dt.clamp(DT_MIN, DT_MAX) };
        if !paused {
            self.frames += 1.0;
            self.time += self.last as f64;
        }
        self.ring[self.head] = self.last;
        self.head = (self.head + 1) % RING;
        self.len = (self.len + 1).min(RING);
        self.window = (self.window.0 + self.last as f64, self.window.1 + 1);
        if self.window.0 >= SAMPLE_S || self.sampled == 0.0 {
            self.sampled = (self.window.1 as f64 / self.window.0) as f32;
            self.sampled_low = self.low_fps();
            if self.window.0 >= SAMPLE_S {
                self.window = (0.0, 0);
            }
        }
    }

    /// CLASSIC `(int)(1.0f / dt)` of the latest frame [O]. Design choice: while paused it keeps reading the real
    /// rate (the original sets dt to 1e-5 there and shows 100000 [D]).
    pub fn fps(&self) -> i32 {
        (1.0 / self.last as f64) as i32
    }

    /// CLASSIC `(int)(1 / (time / frames))`: the mean since the reset; 0 before the first unpaused frame.
    /// Design choice: a restart resets it too (the original only at race start, 0x45804c [D]).
    pub fn afps(&self) -> i32 {
        if self.frames == 0.0 {
            return 0;
        }
        (1.0 / (self.time / self.frames)) as i32
    }

    /// The rate averaged over the last full half second (a steadier reading for a Modern counter).
    pub fn sampled_fps(&self) -> f32 {
        self.sampled
    }

    /// REMASTER: the 1 % low, taken with `sampled_fps`: the rate of the ring's 99th percentile frame.
    pub fn sampled_low_fps(&self) -> f32 {
        self.sampled_low
    }

    fn low_fps(&self) -> f32 {
        let mut v: Vec<f32> = self.frame_times().collect();
        if v.is_empty() {
            return 0.0;
        }
        v.sort_by(|a, b| b.total_cmp(a));
        1.0 / v[(v.len() as f32 * LOW_SHARE) as usize]
    }

    /// The kept frame times in seconds, oldest first.
    pub fn frame_times(&self) -> impl Iterator<Item = f32> + '_ {
        (0..self.len).map(move |i| self.ring[(self.head + RING - self.len + i) % RING])
    }

    pub fn reset(&mut self) {
        *self = FrameStats::default();
    }
}

/// REMASTER Modern counter: the graph's top for frames of `ms` milliseconds, the smallest of `SCALES_MS` that holds the
/// slowest (the last one when none does).
pub fn graph_scale_ms(ms: &[f32]) -> f32 {
    let worst = ms.iter().copied().fold(0.0, f32::max);
    SCALES_MS.into_iter().find(|&s| s >= worst).unwrap_or(SCALES_MS[SCALES_MS.len() - 1])
}

/// REMASTER Modern counter: the frame time above which a frame of this ring counts as slow (drawn orange).
pub fn spike_ms(ms: &[f32]) -> f32 {
    let mut v = ms.to_vec();
    v.sort_by(f32::total_cmp);
    v.get(v.len() / 2).map_or(f32::MAX, |m| m * SPIKE)
}

/// Made-up frames for headless shots (`--perf-frames`): the mockup's profiles (`perf-overhaul/assets/perf.js`
/// `PROFILES`), seeded, so a picture repeats and compares with the mockup's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Hz60,
    Hz144,
    Stutter,
    Low,
}

impl Profile {
    pub fn parse(s: &str) -> Option<Profile> {
        Some(match s {
            "60" => Profile::Hz60,
            "144" => Profile::Hz144,
            "stutter" => Profile::Stutter,
            "low" => Profile::Low,
            _ => return None,
        })
    }

    /// The base frame time and its jitter (ms), the slow frames (every n-th, in turn) and the mean rate.
    fn spec(self) -> (f64, f64, Option<(u32, [f64; 4])>, u32) {
        match self {
            Profile::Hz60 => (1000.0 / 60.0, 0.32, None, 59),
            Profile::Hz144 => (1000.0 / 144.0, 0.45, None, 141),
            Profile::Stutter => (1000.0 / 144.0, 0.55, Some((61, [22.4, 38.1, 46.7, 29.5])), 127),
            Profile::Low => (39.0, 4.2, None, 24),
        }
    }
}

/// The mockup's generator (mulberry32), 0..1.
fn mulberry32(s: &mut u32) -> f64 {
    *s = s.wrapping_add(0x6d2b_79f5);
    let mut t = *s;
    t = (t ^ (t >> 15)).wrapping_mul(t | 1);
    t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
    (t ^ (t >> 14)) as f64 / 4_294_967_296.0
}

impl FrameStats {
    /// A full ring of `profile`'s frames, its readouts taken as the mockup takes them (the newest half second).
    pub fn demo(profile: Profile) -> FrameStats {
        let (base, jitter, slow, mean) = profile.spec();
        let (mut seed, mut n) = (545u32, 23u32);
        let mut out = FrameStats::default();
        for slot in &mut out.ring {
            n += 1;
            let ms = match slow {
                Some((every, list)) if n % every == 0 => list[(n / every) as usize % list.len()],
                _ => (base + (mulberry32(&mut seed) * 2.0 - 1.0) * jitter).max(1.0),
            };
            *slot = (ms / 1000.0) as f32;
        }
        out.len = RING;
        out.last = out.ring[RING - 1];
        let (mut t, mut count) = (0.0f64, 0u32);
        for &s in out.ring.iter().rev() {
            if t >= SAMPLE_S {
                break;
            }
            t += s as f64;
            count += 1;
        }
        out.sampled = (count as f64 / t) as f32;
        out.sampled_low = out.low_fps();
        (out.frames, out.time) = (mean as f64, mean as f64 / (mean as f64 + 0.5));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fps_truncates_and_clamps() {
        let mut s = FrameStats::default();
        s.push(1.0 / 60.0, false); // 1/60 as f32 is a little over a 60th
        assert_eq!(s.fps(), 59);
        s.push(1.0 / 64.0, false);
        assert_eq!(s.fps(), 64);
        s.push(0.0, false);
        assert_eq!(s.fps(), 100_000);
        s.push(7.0, false);
        assert_eq!(s.fps(), 1);
    }

    #[test]
    fn afps_is_the_mean_of_unpaused_frames() {
        let mut s = FrameStats::default();
        assert_eq!(s.afps(), 0);
        // 3 frames in 1/8 + 1/16 + 1/16 = 1/4 s
        for dt in [0.125, 0.0625, 0.0625] {
            s.push(dt, false);
        }
        assert_eq!(s.afps(), 12);
        s.push(0.5, true);
        assert_eq!((s.afps(), s.fps()), (12, 2));
        s.reset();
        assert_eq!((s.afps(), s.frame_times().count()), (0, 0));
    }

    #[test]
    fn ring_and_sample() {
        let mut s = FrameStats::default();
        for _ in 0..RING + 10 {
            s.push(1.0 / 128.0, false);
        }
        assert_eq!(s.frame_times().count(), RING);
        assert!((s.sampled_fps() - 128.0).abs() < 1e-3);
        s.push(0.25, false);
        assert_eq!(s.frame_times().last(), Some(0.25));
    }

    #[test]
    fn low_is_the_99th_percentile_frame() {
        let mut s = FrameStats::default();
        assert_eq!(s.sampled_low_fps(), 0.0);
        // 237 fast frames and 3 slow ones: the third slowest of 240 is the 1 % low
        for k in 0..RING {
            s.push(if k % 80 == 79 { 0.0625 } else { 1.0 / 128.0 }, false);
        }
        // the sample is taken at a window's end: run to the next one
        for _ in 0..64 {
            s.push(1.0 / 128.0, false);
        }
        assert!(s.sampled_low_fps() >= 16.0);
    }

    #[test]
    fn scale_and_slow_frames() {
        assert_eq!(graph_scale_ms(&[]), 16.7);
        assert_eq!(graph_scale_ms(&[16.6]), 16.7);
        assert_eq!(graph_scale_ms(&[7.0, 17.0]), 33.3);
        assert_eq!(graph_scale_ms(&[46.7]), 50.0);
        assert_eq!(graph_scale_ms(&[400.0]), 100.0);
        let limit = spike_ms(&[7.0, 7.0, 7.0, 40.0]);
        assert!(limit > 7.0 * 1.7 && limit < 40.0);
    }

    #[test]
    fn demo_profiles_read_as_the_mockup() {
        let read = |p| {
            let s = FrameStats::demo(p);
            let ms: Vec<f32> = s.frame_times().map(|t| t * 1000.0).collect();
            (s.sampled_fps() as i32, s.sampled_low_fps() as i32, s.afps(), graph_scale_ms(&ms))
        };
        // the numbers on the mockup's shots (B-race, B-stutter)
        assert_eq!(read(Profile::Hz60), (60, 58, 59, 33.3));
        assert_eq!(read(Profile::Stutter), (140, 33, 127, 50.0));
        assert_eq!(read(Profile::Low).2, 24);
    }

    #[test]
    fn percent_truncates() {
        assert_eq!(percent(0.7), 69);
        assert_eq!(percent(1.0), 100);
        assert_eq!(percent(0.0), 0);
        assert_eq!(percent(-0.5), -50);
        assert_eq!(percent(-0.7), -69);
    }
}
