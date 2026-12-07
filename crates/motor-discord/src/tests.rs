//! The poster's loop against a webhook that answers as told.

use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::time::Duration;

use super::*;
use crate::post::Message;

const NOW: u64 = 1_765_000_000_000;

/// Answers from a list (then `Sent`), and keeps the titles of what it took (`+ card` when it had one).
#[derive(Default)]
struct Fake {
    answers: VecDeque<Outcome>,
    taken: Vec<String>,
}

impl Sender for Fake {
    fn send(&mut self, m: &Message) -> Outcome {
        let out = self.answers.pop_front().unwrap_or(Outcome::Sent);
        if out == Outcome::Sent {
            let title = m.json["embeds"][0]["title"].as_str().unwrap();
            self.taken.push(if m.card.is_some() { format!("{title} + card") } else { title.to_owned() });
        }
        out
    }
}

fn season(n: u32, at_ms: u64) -> String {
    format!(r#"{{"v":1,"key":"season-s{n}","kind":"season_over","at_ms":{at_ms},"season":"s{n}","podium":["Ann"]}}"#)
}

fn cfg(dir: &Path) -> Config {
    Config::parse("FeedFile feed\nStateFile state\n", dir).unwrap()
}

fn append(dir: &Path, lines: &[String]) {
    let path = dir.join("feed");
    let mut text = fs::read_to_string(&path).unwrap_or_default();
    for l in lines {
        text.push_str(l);
        text.push('\n');
    }
    fs::write(path, text).unwrap();
}

/// A poster with these answers; one poll; what it took, what it waited and what the poll said.
fn run(dir: &Path, answers: &[Outcome], tries: Option<u32>) -> (Vec<String>, Vec<Duration>, Result<Option<Poll>, String>) {
    let fake = Fake { answers: answers.iter().cloned().collect(), taken: Vec::new() };
    let mut p = Poster::new(cfg(dir), fake, true, tries).unwrap();
    let mut waits = Vec::new();
    let out = p.poll(NOW, &mut |d| waits.push(d), &mut |_| {});
    (p.sender.taken, waits, out)
}

#[test]
fn every_line_once_also_after_a_restart() {
    let dir = testdir("once");
    assert_eq!(run(&dir, &[], None).2, Ok(None));
    append(&dir, &[season(1, NOW), "not a line".into(), season(2, NOW), season(1, NOW)]);
    let (taken, _, out) = run(&dir, &[], None);
    assert_eq!(taken, ["Season s1 is over", "Season s2 is over"]);
    assert_eq!(out, Ok(Some(Poll { posted: 2, refused: 0 })));
    assert!(run(&dir, &[], None).0.is_empty());
    // a new line and a half written one
    append(&dir, &[season(3, NOW)]);
    let mut text = fs::read_to_string(dir.join("feed")).unwrap();
    text.push_str("{\"v\":1,");
    fs::write(dir.join("feed"), text).unwrap();
    assert_eq!(run(&dir, &[], None).0, ["Season s3 is over"]);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn history_is_passed_over_at_the_first_start_only() {
    let dir = testdir("history");
    let old = NOW - HISTORY_MS - 1;
    append(&dir, &[season(1, old), season(2, NOW - HISTORY_MS + 1000)]);
    assert_eq!(run(&dir, &[], None).0, ["Season s2 is over"]);
    // a poster that was away posts what it missed, however old
    append(&dir, &[season(3, old), season(6, NOW)]);
    assert_eq!(run(&dir, &[], None).0, ["Season s3 is over", "Season s6 is over"]);
    // a replaced (shorter) file is history again, and what was posted stays posted
    fs::remove_file(dir.join("feed")).unwrap();
    append(&dir, &[season(4, old), season(3, NOW), season(5, NOW)]);
    assert_eq!(run(&dir, &[], None).0, ["Season s5 is over"]);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn an_all_old_feed_is_not_history_twice() {
    let dir = testdir("allold");
    append(&dir, &[season(1, NOW - 2 * HISTORY_MS)]);
    assert!(run(&dir, &[], None).0.is_empty());
    assert!(State::load(&dir.join("state")).unwrap().unwrap().offset > 0);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn it_waits_as_told_and_backs_off() {
    let dir = testdir("wait");
    append(&dir, &[season(1, NOW)]);
    let slow = Outcome::Wait(Duration::from_millis(750));
    let down = || Outcome::Later("HTTP 502".into());
    let mut answers = vec![slow, down(), down()];
    answers.extend(std::iter::repeat_with(down).take(10));
    let (taken, waits, out) = run(&dir, &answers, None);
    assert_eq!(taken, ["Season s1 is over"]);
    assert_eq!(out.unwrap().unwrap().posted, 1);
    assert_eq!(waits[..4], [Duration::from_millis(750), Duration::from_secs(4), Duration::from_secs(8), Duration::from_secs(16)]);
    assert_eq!(waits.last(), Some(&Duration::from_secs(BACKOFF_MAX_S)));
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_refused_message_is_skipped_and_a_dead_webhook_loses_nothing() {
    let dir = testdir("refused");
    append(&dir, &[season(1, NOW), season(2, NOW), season(3, NOW)]);
    let (taken, _, out) = run(&dir, &[Outcome::Rejected("HTTP 400".into()), Outcome::Sent, Outcome::Gone("HTTP 404".into())], None);
    assert_eq!(taken, ["Season s2 is over"]);
    assert!(out.unwrap_err().contains("HTTP 404"));
    // --once gives up after its tries; the line stays
    let down = vec![Outcome::Later("no route".into()); 5];
    let (_, waits, out) = run(&dir, &down, Some(3));
    assert_eq!(waits.len(), 2);
    assert!(out.unwrap_err().contains("after 3 tries"));
    assert_eq!(run(&dir, &[], None).0, ["Season s3 is over"]);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_dry_run_writes_no_state() {
    let dir = testdir("dry");
    append(&dir, &[season(1, NOW)]);
    let mut p = Poster::new(cfg(&dir), Fake::default(), false, Some(1)).unwrap();
    p.poll(NOW, &mut |_| {}, &mut |_| {}).unwrap();
    p.poll(NOW, &mut |_| {}, &mut |_| {}).unwrap();
    assert_eq!(p.sender.taken.len(), 1);
    assert!(!dir.join("state").exists());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_refused_card_is_posted_as_text() {
    let dir = testdir("cardtext");
    let roll = r#"{"v":1,"key":"roll-1","kind":"week_rolled","at_ms":NOW,"week":"2026-W49","track":8,"track_name":"Goldbridge","car":3,"car_name":"Python V12","weather":"dry","attempts":10,"ends_ms":1796601600000,"blind":false}"#;
    let roll = |n: u32| roll.replace("NOW", &NOW.to_string()).replace("roll-1", &format!("roll-{n}"));
    append(&dir, &[roll(1), roll(2)]);
    let (taken, waits, out) = run(&dir, &[Outcome::Rejected("HTTP 400 too big".into())], None);
    assert_eq!(taken, ["Weekly challenge 2026-W49", "Weekly challenge 2026-W49 + card"]);
    assert_eq!((waits.len(), out.unwrap().unwrap()), (0, Poll { posted: 2, refused: 0 }));
    let _ = fs::remove_dir_all(dir);
}
