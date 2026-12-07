//! The server writes the feed with `motor-net`'s `Notice::to_json`; the poster reads it. One line of every kind goes
//! from one to the other here. `cargo test -p motor-discord --test feed_contract -- --nocapture` also prints the lines
//! (told now, so a `--dry-run` or a test channel can take them).

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use motor_discord::config::{Config, Kind};
use motor_discord::post::Event;
use motor_net::daily::feed::{Notice, Place, TierUp, WeekInfo};
use motor_net::weather::Weather;

fn notices(now: u64) -> Vec<(Kind, Notice)> {
    let info = || WeekInfo { week: "2026-W49".into(), track: 8, car: 3, weather: Weather::Light };
    let ends_ms = now + 40 * 3600 * 1000;
    let row = |place, name: &str, ms, points, tier| Place { place, name: name.into(), ms, official: true, points, tier };
    let lap = |name: &str, ms, from, to, prev_ms, passed: &[&str]| Notice::Lap {
        info: info(),
        name: name.into(),
        ms,
        official: true,
        from,
        to,
        prev_ms,
        leader_ms: Some(83_760),
        passed: passed.iter().map(|&p| p.to_owned()).collect(),
        top: vec![row(1, name, ms, None, None)],
        drivers: 12,
        at_ms: now,
    };
    vec![
        (Kind::Weekly, Notice::WeekRolled { info: info(), attempts: 10, ends_ms, blind: true }),
        (Kind::Leader, lap("Test_Driver", 83_450, Some(3), 1, Some(84_000), &["Rival One", "Rival Two"])),
        (Kind::Places, lap("Climber", 84_100, Some(7), 4, Some(85_020), &["Mid Field"])),
        (Kind::Blind, Notice::BlindStarted { info: info(), ends_ms, hidden: 10 }),
        (
            Kind::Final,
            Notice::WeekFinal {
                info: info(),
                drivers: 12,
                top: vec![row(1, "Test_Driver", 83_450, Some(50), Some("Pro")), row(2, "Rival One", 83_760, Some(40), Some("Club"))],
                ups: vec![TierUp { name: "Test_Driver".into(), from: "Club", to: "Pro" }],
            },
        ),
        (Kind::Season, Notice::SeasonOver { season: "2026-Q4".into(), podium: vec!["Test_Driver".into(), "Rival One".into(), "Climber".into()] }),
    ]
}

#[test]
fn every_line_the_server_writes_makes_its_post() {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
    let cfg = Config::parse("FeedFile f", Path::new("")).unwrap();
    let cards = Config::parse("FeedFile f\nPlacesStyle card", Path::new("")).unwrap();
    for (kind, n) in notices(now) {
        let line = n.to_json(now);
        println!("{line}");
        let e = Event::parse(&line).unwrap();
        assert_eq!((e.key.as_str(), e.kind.as_str(), e.at_ms), (n.key().as_str(), n.kind(), now));
        assert_eq!(e.select(&cfg).unwrap(), Some(kind), "{line}");
        let m = e.message(kind).unwrap();
        let embed = &m["embeds"][0];
        assert!(embed["title"].as_str().is_some_and(|t| !t.is_empty() && t.len() <= 256), "{m}");
        assert!(embed["description"].as_str().is_some_and(|d| !d.is_empty() && d.len() <= 4096), "{m}");
        // and its card, from the server's own line (#784 phase 4)
        let mut notes = Vec::new();
        let p = e.post(kind, &cards, &mut notes).unwrap();
        assert_eq!(p.card.is_some(), matches!(kind, Kind::Weekly | Kind::Leader | Kind::Places), "{line}");
        assert!(notes.is_empty(), "{notes:?}");
    }
}
