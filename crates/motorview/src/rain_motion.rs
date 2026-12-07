//! REMASTER rain (#811 phase 1): the main view's camera motion as the falling rain sees it.
//!
//! The drops (rain.wgsl) and the distant rain's streaks (rainveil.wgsl) are fixed in the world and fall at 3.4-9.4 m/s.
//! A camera sinking faster than a drop falls (a steep downhill at speed, a car falling after a jump) overtakes it, and the
//! rain runs up the screen. [design choice] The rain sees at most `sink_max` of the camera's downward speed: the rest
//! carries the whole lattice of drops down with the camera (`sink`, the height the drops have slid since the start), so
//! no drop rises past the lens. Nobody can tell that a drop's height slid; the rain keeps falling. Upward motion and the
//! sideways motion stay true.

use glam::Vec3;

/// The camera at its last frame and the drops' slide.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RainMotion {
    /// The camera's position, clock and velocity at the last frame (None before the first).
    last: Option<(Vec3, f32, Vec3)>,
    /// How far the drops have slid down with the camera (m, never positive).
    pub sink: f32,
}

/// One frame's camera motion for the rain.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RainFrame {
    /// The camera's velocity (m/s), its downward part at most `sink_max` (the streaks are drawn relative to it).
    pub vel: Vec3,
    /// The full camera velocity (m/s; the spray streaks, render.rs `drop_quads`).
    pub cam_vel: Vec3,
    /// `RainMotion::sink` after this frame (m).
    pub sink: f32,
}

/// The longest gap between two frames that still counts as continuous motion (a longer one is a cut) (s).
const MAX_GAP: f32 = 0.25;
/// The highest camera speed believed (m/s; a teleport within a frame).
const MAX_SPEED: f32 = 150.0;

impl RainMotion {
    /// The camera at `pos` and the clock `t` this frame. `pinned` = the frame's own velocity when the clock is pinned
    /// (a headless shot or film: the followed car's, `Frame::cam_vel`); else the velocity comes from the move since the
    /// last frame (none on a cut or a repeated frame).
    pub fn step(&mut self, pos: Vec3, t: f32, pinned: Option<Option<Vec3>>, sink_max: f32) -> RainFrame {
        let cam_vel = match (self.last, pinned) {
            (_, Some(v)) => v.unwrap_or(Vec3::ZERO),
            (Some((p, t0, v0)), None) if t > t0 && t - t0 < MAX_GAP => v0.lerp((pos - p) / (t - t0), 0.5).clamp_length_max(MAX_SPEED),
            (Some((_, t0, v0)), None) if t == t0 => v0,
            _ => Vec3::ZERO,
        };
        let sink_max = sink_max.max(0.0);
        // the slide over the time since a continuous last frame
        if let Some((_, t0, _)) = self.last {
            let dt = t - t0;
            if dt > 0.0 && dt < MAX_GAP {
                self.sink += (cam_vel.y + sink_max).min(0.0) * dt;
            }
        }
        self.last = Some((pos, t, cam_vel));
        RainFrame { vel: Vec3::new(cam_vel.x, cam_vel.y.max(-sink_max), cam_vel.z), cam_vel, sink: self.sink }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A camera falling at `vy` for a second at 60 fps: the drops' speed past it stays downward for every fall speed of a
    /// drop over `sink_max`, the slide is continuous, and nothing slides while the camera rises or sinks slowly.
    #[test]
    fn rain_never_rises_past_the_camera() {
        for &vy in &[-30.0f32, -12.0, -7.0, -2.5, -1.0, 0.0, 4.0] {
            let mut m = RainMotion::default();
            let mut pos = Vec3::new(0.0, 100.0, 0.0);
            let mut last_sink = 0.0;
            for i in 0..=60 {
                let t = 10.0 + i as f32 / 60.0;
                let f = m.step(pos, t, None, 2.5);
                if i > 2 {
                    // the slowest drop falls 3.4 m/s; its world speed is -3.4 + the slide's rate
                    let slide = (f.sink - last_sink) * 60.0;
                    let past = -3.4 + slide - f.cam_vel.y;
                    assert!(past < -0.8, "vy {vy}: a drop moves {past} m/s past the camera");
                    assert!((f.sink - last_sink).abs() < 30.0 / 60.0 + 1e-4, "the slide jumps");
                }
                if vy >= -2.5 {
                    assert_eq!(f.sink, 0.0, "vy {vy}: no slide");
                }
                last_sink = f.sink;
                pos.y += vy / 60.0;
            }
        }
    }

    /// A single pinned frame (a headless shot): no slide, the car's velocity with its fall limited.
    #[test]
    fn pinned_single_frame() {
        let mut m = RainMotion::default();
        let f = m.step(Vec3::ZERO, 5.0, Some(Some(Vec3::new(60.0, -12.0, 0.0))), 2.5);
        assert_eq!(f.sink, 0.0);
        assert_eq!(f.vel, Vec3::new(60.0, -2.5, 0.0));
        assert_eq!(f.cam_vel, Vec3::new(60.0, -12.0, 0.0));
    }

    /// A cut (a long gap) does not slide the drops.
    #[test]
    fn cut_keeps_the_slide() {
        let mut m = RainMotion::default();
        m.step(Vec3::ZERO, 1.0, Some(Some(Vec3::new(0.0, -20.0, 0.0))), 2.5);
        let f = m.step(Vec3::ZERO, 2.0, Some(Some(Vec3::new(0.0, -20.0, 0.0))), 2.5);
        assert_eq!(f.sink, 0.0);
        let f = m.step(Vec3::ZERO, 2.0 + 1.0 / 60.0, Some(Some(Vec3::new(0.0, -20.0, 0.0))), 2.5);
        assert!((f.sink - (-17.5 / 60.0)).abs() < 1e-5);
    }
}
