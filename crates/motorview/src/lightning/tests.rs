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
