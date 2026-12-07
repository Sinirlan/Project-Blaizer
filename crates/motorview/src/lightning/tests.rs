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
    let f = Storm::new(5, 0.0, Some(Force::at(12.0)));
    assert_eq!(all(&f, 100.0).len(), 1);
    let fl = f.flash_at(12.0).expect("flash at the stroke");
    assert!(fl.strike.forced && fl.light > 0.0 && fl.bolt > 0.99 * fl.strike.strength());
    assert!(f.flash_at(11.0).is_none() && f.flash_at(14.0).is_none());
}

#[test]
fn the_flash_follows_the_pulse_pattern() {
    let s = Storm::new(5, 0.0, Some(Force::at(20.0)));
    // a faint pre-flash with no bolt, the peak at the stroke, a re-strike, nothing after TAIL
    let pre = s.flash_at(20.0 - 5.0 / 60.0 + 0.004).expect("pre-flash");
    // #810: only the faint leader shows then, part of the way down
    assert!(pre.light > 0.0 && pre.bolt > 0.0 && pre.bolt <= LIGHTNING_LEADER_GAIN.get() + 1e-6 && pre.leader < 1.0);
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
    let near = Strike { t: 0.0, az: 0.0, km: 1.0, seed: 1, clip: 0, forced: false, kind: Kind::Ground };
    let far = Strike { km: 6.0, ..near };
    assert_eq!(near.strength(), 1.0);
    assert!((far.strength() - FAR_FLOOR).abs() < 1e-6);
    assert!((far.thunder_t() - 17.49).abs() < 0.05);
}

#[test]
fn each_clap_is_heard_once_whatever_the_frame_rate() {
    let s = Storm::new(seed_of(2, 3), 1.0, Some(Force::at(50.0)));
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

#[test]
fn the_leader_grows_down_before_the_stroke_and_touches_down_wide() {
    let l = LIGHTNING_LEADER.get();
    assert!(l > PRE, "the leader starts before the first pulse");
    let s = Storm::new(5, 0.0, Some(Force::at(20.0)));
    // the leader alone, before any pulse: a faint bolt and no light
    let early = s.flash_at(20.0 - l + 0.02).expect("the leader shows");
    assert!(early.light == 0.0 && early.bolt > 0.0 && early.leader > 0.0 && early.leader < 0.5);
    assert!(s.flash_at(20.0 - l - 0.02).is_none());
    // it grows monotonically and is whole from the stroke on
    let mut last = 0.0;
    for k in 0..=40 {
        let g = leader(-l + k as f32 * l / 40.0);
        assert!(g >= last && (0.0..=1.0).contains(&g));
        last = g;
    }
    assert_eq!((leader(0.0), leader(0.5)), (1.0, 1.0));
    // the width: wide for the stroke's first frame only, back to 1 soon after, 1 before
    let k = LIGHTNING_CONTACT_WIDTH.get();
    assert_eq!((contact_width(-0.01), contact_width(0.0), contact_width(0.016)), (LEADER_WIDTH, k, k));
    assert!(contact_width(0.05) < 1.0 + 0.5 * (k - 1.0) && contact_width(0.3) < 1.001);
    assert!(s.flash_at(20.0).unwrap().width == k && s.flash_at(20.0 + 0.4).unwrap().width < 1.001);
}

#[test]
fn the_leader_cuts_every_channel_at_its_front() {
    let b = Bolt::new(0xdead_beef);
    let main = &b.paths[0].pts;
    assert_eq!(Bolt::front(main, 1.0), None);
    assert_eq!(Bolt::cut(main, None), *main);
    let (f0, f5, f9) = (Bolt::front(main, 0.0).unwrap(), Bolt::front(main, 0.5).unwrap(), Bolt::front(main, 0.99).unwrap());
    assert!(f0 > 0.99 && f0 > f5 && f5 > f9 && f9 < 0.1, "{f0} {f5} {f9}");
    for p in &b.paths {
        let c = Bolt::cut(&p.pts, Some(f5));
        assert!(c.iter().all(|q| q[1] >= f5 - 1e-6), "a channel below the front");
        assert!(c.is_empty() || c[0] == p.pts[0]);
    }
    // half way, the main channel is drawn and some branch is not yet
    assert!(Bolt::cut(main, Some(f5)).len() >= 2);
    assert!(b.paths.iter().skip(1).any(|p| p.pts[0][1] < f5) || b.paths.len() == 1);
}

/// The strikes of the phase 1 formula (#810 phase 2 adds die 5 and must not move them).
fn old_strike(seed: u32, i: i64, slot: f32) -> (f32, f32, f32, u32) {
    let u = |die| unit(mix(seed, i, die));
    (slot * (i as f32 + 1.0 / 6.0 + u(1) * 2.0 / 3.0), u(2) * std::f32::consts::TAU, 1.0 + 5.0 * u(3).powf(1.5), mix(seed, i, 4))
}

#[test]
fn a_third_of_the_strikes_are_sheet_lightning_and_the_rest_keep_their_dice() {
    let (mut n, mut cloud) = (0, 0);
    for seed in [1, 7, seed_of(2, 3), seed_of(8, 10), seed_of(4, 1)] {
        let s = Storm::new(seed, 1.0, None);
        let slot = s.slot().unwrap();
        for k in all(&s, 7200.0) {
            n += 1;
            let i = (k.t / slot).floor() as i64;
            assert_eq!((k.t, k.az, k.km, k.seed), old_strike(seed, i, slot), "slot {i} moved");
            match k.kind {
                Kind::Cloud => {
                    cloud += 1;
                    assert_eq!(k.clip, 2);
                }
                Kind::Ground => assert_eq!(k.clip, if k.km < 2.2 { 0 } else if k.km < 4.0 { 1 } else { 2 }),
            }
        }
    }
    let share = cloud as f32 / n as f32;
    assert!((share - LIGHTNING_CLOUD_SHARE.get()).abs() < 0.05, "{cloud} of {n} strikes are sheet lightning");
}

#[test]
fn sheet_lightning_flickers_with_no_bolt_and_its_glow_wanders() {
    let s = Storm::new(5, 0.0, Some(Force { t: 20.0, kind: Kind::Cloud }));
    let ground = Storm::new(5, 0.0, Some(Force::at(20.0)));
    let (mut spots, mut lit) = (Vec::new(), 0);
    for k in 0..60 {
        let t = 20.0 - 0.1 + k as f32 / 60.0;
        let Some(fl) = s.flash_at(t) else { continue };
        lit += 1;
        assert!(fl.strike.kind == Kind::Cloud && fl.strike.clip == 2);
        assert!(fl.bolt == 0.0 && fl.leader == 1.0 && fl.width == 1.0);
        assert!(fl.light <= fl.glow * LIGHTNING_CLOUD_LIGHT.get() + 1e-6);
        let w = LIGHTNING_WANDER.get();
        assert!(fl.wander[0].abs() <= w && fl.wander[1].abs() <= 0.3 * w);
        if !spots.contains(&fl.wander) {
            spots.push(fl.wander);
        }
    }
    assert!(lit >= 50, "lit {lit} of 60 frames");
    assert!(spots.len() >= 5, "the glow stood in {} spots", spots.len());
    // a ground strike's glow stays at the bolt's top and follows its light
    let g = ground.flash_at(20.0).unwrap();
    assert!(g.wander == [0.0; 2] && g.glow == g.light.max(g.bolt));
    // the rumble is quieter than a ground strike's at the same distance
    let (c, gs) = (s.flash_at(20.0).unwrap().strike, g.strike);
    assert!((c.thunder_gain() - gs.thunder_gain() * LIGHTNING_CLOUD_THUNDER.get()).abs() < 1e-6 && gs.thunder_gain() > 0.0);
    // the flash is over by TAIL
    assert!(s.flash_at(20.0 + TAIL + 0.01).is_none() && s.flash_at(20.0 - pre() - 0.01).is_none());
}

#[test]
fn the_lightning_flag_reads_a_time_and_a_kind() {
    assert_eq!(Force::parse("12.5"), Some(Force::at(12.5)));
    assert_eq!(Force::parse("3,ground"), Some(Force::at(3.0)));
    assert_eq!(Force::parse("20, cloud"), Some(Force { t: 20.0, kind: Kind::Cloud }));
    assert_eq!(Force::parse("-4"), Some(Force::at(0.0)));
    assert_eq!(Force::parse("20,sheet"), None);
    assert_eq!(Force::parse("x"), None);
    assert_eq!(Force::parse("inf"), None);
}

#[test]
fn the_top_is_where_the_main_channel_starts() {
    for seed in [1, 0xdead_beef, 0x1234_5678] {
        assert_eq!(Bolt::top(seed), Bolt::new(seed).paths[0].pts[0]);
    }
}
