//! The game's estimate of the server's clock (#7, our design), from `Ping` / `Pong`.
//!
//! One sample: the game sends its time `t`, the server answers with `t` and its own time; the round trip is
//! `arrived - t`, and the server's clock is taken to have read `server_ms` half a round trip ago:
//! `offset = server_ms + rtt / 2 - arrived`, so that `server time = local time + offset`.
//!
//! `arrived` has to be when the reply reached this machine, not when the game got round to reading it: a game looks
//! at its socket once per frame, and a reply that waited there would make the round trip longer on the way back
//! only, and the offset wrong by half the wait: up to half a frame, on a LAN on every single sample, and by a
//! different amount on a 30 fps game than on a 60 fps one. So the game's socket is read by a thread that notes
//! arrival times (`transport::UdpLink::stamped`, `Got::age_ms`).
//!
//! What is left is the network's own jitter. Queues on the path delay one direction at a time, which again adds to
//! the round trip and shifts the offset by half of it, so the estimate is the median offset of the quarter of the
//! last `WINDOW` samples with the shortest round trips (the usual NTP filter), not of all of them.

use std::collections::VecDeque;

const WINDOW: usize = 32;
/// Pings in the quick first phase, and their spacing; after that one per `PING_MS`.
const FAST_PINGS: u32 = 8;
const FAST_MS: u64 = 250;
const PING_MS: u64 = 1000;
/// A reply older than this is not a sample.
const STALE_MS: f64 = 10_000.0;

#[derive(Debug, Clone, Default)]
pub struct ClockSync {
    /// round trip and offset of the latest samples, ms
    samples: VecDeque<(f64, f64)>,
    next_ping_ms: u64,
    sent: u32,
}

impl ClockSync {
    pub fn new() -> ClockSync {
        ClockSync::default()
    }

    /// Is a ping due? Then this is its `t` (the local clock, wrapped to 32 bits).
    pub fn ping_due(&mut self, now_ms: u64) -> Option<u32> {
        if now_ms < self.next_ping_ms {
            return None;
        }
        self.next_ping_ms = now_ms + if self.sent < FAST_PINGS { FAST_MS } else { PING_MS };
        self.sent += 1;
        Some(now_ms as u32)
    }

    /// A `Pong` reached this machine at local time `arrived_ms` (the poll's time minus the datagram's age).
    pub fn on_pong(&mut self, arrived_ms: f64, t: u32, server_ms: u64) {
        // `t` is the low 32 bits of the local clock: take the difference there, signed, then add the fraction back
        let whole = arrived_ms.floor();
        let rtt = f64::from((whole as u64 as u32).wrapping_sub(t) as i32) + (arrived_ms - whole);
        if !(-2.0..=STALE_MS).contains(&rtt) {
            return;
        }
        // an age measured a moment after the poll's time was taken can put the arrival just before the send
        let rtt = rtt.max(0.0);
        if self.samples.len() == WINDOW {
            self.samples.pop_front();
        }
        self.samples.push_back((rtt, server_ms as f64 + rtt / 2.0 - arrived_ms));
    }

    /// Enough samples for a start time to be trusted.
    pub fn synced(&self) -> bool {
        self.samples.len() >= 4
    }

    /// Server time minus local time, ms.
    pub fn offset_ms(&self) -> Option<f64> {
        let mut by_rtt: Vec<(f64, f64)> = self.samples.iter().copied().collect();
        by_rtt.sort_by(|a, b| a.0.total_cmp(&b.0));
        by_rtt.truncate(by_rtt.len().div_ceil(4));
        let mut offsets: Vec<f64> = by_rtt.iter().map(|s| s.1).collect();
        offsets.sort_by(f64::total_cmp);
        offsets.get(offsets.len() / 2).copied()
    }

    /// The server's clock at local time `now_ms`.
    pub fn server_now(&self, now_ms: u64) -> Option<f64> {
        Some(now_ms as f64 + self.offset_ms()?)
    }

    /// The ping to show: the median round trip of the window.
    pub fn ping_ms(&self) -> Option<u32> {
        let mut rtts: Vec<f64> = self.samples.iter().map(|s| s.0).collect();
        rtts.sort_by(f64::total_cmp);
        rtts.get(rtts.len() / 2).map(|r| r.round() as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Rng;

    /// Pings over a link with `out` / `back` ms of delay (each plus 0..`jitter`), the game polling every `frame`
    /// ms from `start`; the server's clock is `offset` ahead. `stamped`: the clock is told when a reply arrived,
    /// else when it was read. Returns the clock after `secs` seconds.
    #[allow(clippy::too_many_arguments)]
    fn run(offset: i64, out: u64, back: u64, jitter: u64, frame: u64, stamped: bool, secs: u64, start: u64) -> ClockSync {
        let mut rng = Rng::new(out + back + frame);
        let mut c = ClockSync::new();
        let mut flying: Vec<(u64, u32, u64)> = Vec::new(); // arrives at, t, server_ms
        for now in (start..start + secs * 1000).step_by(frame as usize) {
            flying.retain(|&(at, t, server_ms)| {
                if at <= now {
                    c.on_pong(if stamped { at } else { now } as f64, t, server_ms);
                }
                at > now
            });
            if let Some(t) = c.ping_due(now) {
                let at_server = now + out + rng.below(jitter + 1);
                flying.push((at_server + back + rng.below(jitter + 1), t, (at_server as i64 + offset) as u64));
            }
        }
        c
    }

    #[test]
    fn a_symmetric_link_gives_the_exact_offset_at_any_frame_rate() {
        for frame in [1, 7, 16, 33, 100] {
            let c = run(5_000_000, 40, 40, 0, frame, true, 12, 0);
            assert!(c.synced());
            assert_eq!(c.offset_ms(), Some(5_000_000.0), "polled every {frame} ms");
            assert_eq!(c.ping_ms(), Some(80));
            assert_eq!(c.server_now(123), Some(5_000_123.0));
        }
        // a LAN, where every reply waits almost a whole frame to be read
        assert_eq!(run(-777, 0, 0, 0, 16, true, 12, 100_000).offset_ms(), Some(-777.0));
    }

    #[test]
    fn without_arrival_times_the_offset_is_off_by_half_the_wait() {
        // the same LAN, the clock told only when the reply was read: 16 ms of "ping", 8 ms of error. This is why
        // the game's socket has the reader thread
        let c = run(-777, 0, 0, 0, 16, false, 12, 100_000);
        assert_eq!((c.offset_ms(), c.ping_ms()), (Some(-785.0), Some(16)));
    }

    #[test]
    fn jitter_costs_little() {
        // 0..10 ms of jitter each way: a plain average of the offsets would wander by a few ms
        let c = run(-777, 30, 30, 10, 16, true, 40, 100_000);
        let err = c.offset_ms().unwrap() + 777.0;
        assert!(err.abs() <= 2.5, "{err}");
        assert!((60..=80).contains(&c.ping_ms().unwrap()));
    }

    #[test]
    fn the_first_pings_are_fast_and_the_clock_wraps() {
        let mut c = ClockSync::new();
        let due: Vec<u64> = (0..6000).filter(|&now| c.ping_due(now).is_some()).collect();
        assert_eq!(due, [0, 250, 500, 750, 1000, 1250, 1500, 1750, 2000, 3000, 4000, 5000]);
        assert!(!c.synced() && c.offset_ms().is_none() && c.ping_ms().is_none());
        // the 32-bit ping time wraps after 49 days of uptime: the round trip still comes out
        let c = run(10, 20, 20, 0, 1, true, 5, (1u64 << 32) - 2500);
        assert_eq!((c.offset_ms(), c.ping_ms()), (Some(10.0), Some(40)));
        // a reply from another age is ignored; one that seems to arrive a hair before its ping is a 0 ms round trip
        let mut c = ClockSync::new();
        c.on_pong(50_000.0, 1, 0);
        assert!(c.offset_ms().is_none());
        c.on_pong(999.6, 1000, 2000);
        assert_eq!((c.offset_ms(), c.ping_ms()), (Some(2000.0 - 999.6), Some(0)));
    }
}
