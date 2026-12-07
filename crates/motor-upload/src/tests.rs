//! The loop with a fake site: each answer's outcome for the files of the outbox.

use std::collections::VecDeque;
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use super::*;

const KEY: &str = "TestKey-NotReal-0123";

/// Answers in turn (then `Sent`) and remembers the race ids it was sent.
struct Fake {
    answers: VecDeque<Outcome>,
    taken: Vec<String>,
}

impl Sender for Fake {
    fn send(&mut self, job: &Job) -> Outcome {
        let out = self.answers.pop_front().unwrap_or(Outcome::Sent);
        if out == Outcome::Sent {
            let v: serde_json::Value = serde_json::from_str(&job.body).unwrap();
            assert_eq!(v["apiKey"], KEY, "the key is in the document sent");
            self.taken.push(v["raceId"].as_str().unwrap().to_owned());
        }
        out
    }
}

fn report(dir: &Path, id: &str, age: u64) {
    let f = dir.join(format!("{id}.json"));
    fs::write(&f, format!("{{\"schemaVersion\":\"1.0\",\"raceId\":\"{id}\",\"results\":[]}}")).unwrap();
    fs::OpenOptions::new().write(true).open(&f).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000 + age)).unwrap();
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

struct Run {
    taken: Vec<String>,
    waits: Vec<Duration>,
    log: Vec<String>,
    out: Result<Option<Poll>, String>,
}

fn run(dir: &Path, answers: &[Outcome], keep: bool, tries: Option<u32>) -> Run {
    let cfg = Config { url: None, key: None, outbox: dir.to_owned(), sent_keep: 10 };
    let mut up = Uploader::new(cfg, Secret::key(KEY).unwrap(), Fake { answers: answers.iter().cloned().collect(), taken: Vec::new() }, keep, tries);
    let (mut waits, mut log) = (Vec::new(), Vec::new());
    let out = up.poll(&mut |d| waits.push(d), &mut |l| log.push(l.to_owned()));
    Run { taken: up.sender.taken, waits, log, out }
}

#[test]
fn the_oldest_goes_first_and_moves_to_sent() {
    let dir = testdir("sent");
    report(&dir, "new", 20);
    report(&dir, "old", 10);
    let r = run(&dir, &[], true, None);
    assert_eq!((r.taken, r.out), (vec!["old".to_owned(), "new".to_owned()], Ok(Some(Poll { sent: 2, refused: 0 }))));
    assert_eq!(names(&dir), ["sent"]);
    assert_eq!(names(&dir.join("sent")), ["new.json", "old.json"]);
    assert!(r.log.iter().all(|l| !l.contains(KEY)));
}

#[test]
fn a_refusal_is_not_tried_again() {
    let dir = testdir("refused");
    report(&dir, "a", 1);
    report(&dir, "b", 2);
    let r = run(&dir, &[Outcome::Rejected("HTTP 400: bad track".into())], true, None);
    assert_eq!((r.taken, r.out), (vec!["b".to_owned()], Ok(Some(Poll { sent: 1, refused: 1 }))));
    assert_eq!(names(&dir.join("rejected")), ["a.json"]);
    assert!(r.log.iter().any(|l| l.contains("refused a.json") && l.contains("bad track")));
    // a file that is no report is refused without asking the site
    fs::write(dir.join("junk.json"), "[1]").unwrap();
    let r = run(&dir, &[], true, None);
    assert!(r.taken.is_empty() && names(&dir.join("rejected")) == ["a.json", "junk.json"]);
}

#[test]
fn while_the_site_is_away_the_same_file_waits() {
    let dir = testdir("later");
    report(&dir, "a", 1);
    let r = run(&dir, &[Outcome::Later("HTTP 502".into()), Outcome::Later("no route".into()), Outcome::Wait(Duration::from_millis(750))], true, None);
    assert_eq!(r.waits, [Duration::from_secs(2), Duration::from_secs(4), Duration::from_millis(750)]);
    assert_eq!((r.taken, r.out), (vec!["a".to_owned()], Ok(Some(Poll { sent: 1, refused: 0 }))));
    // under --once it gives up and the file stays in line
    let dir = testdir("giveup");
    report(&dir, "a", 1);
    let r = run(&dir, &vec![Outcome::Later("down".into()); 9], true, Some(3));
    assert!(r.out.unwrap_err().starts_with("gave up on a.json after 3 tries"));
    assert_eq!((r.waits.len(), names(&dir)), (2, vec!["a.json".to_owned()]));
}

#[test]
fn a_wrong_key_ends_the_program_and_moves_nothing() {
    let dir = testdir("gone");
    report(&dir, "a", 1);
    report(&dir, "b", 2);
    let r = run(&dir, &[Outcome::Gone("HTTP 401: apiKey wrong".into())], true, None);
    let e = r.out.unwrap_err();
    assert!(e.contains("check UploadUrl and ApiKey") && !e.contains(KEY), "{e}");
    assert_eq!(names(&dir), ["a.json", "b.json"]);
}

#[test]
fn a_dry_run_shows_each_file_once_and_moves_none() {
    let dir = testdir("dry");
    report(&dir, "a", 1);
    let cfg = Config { url: None, key: None, outbox: dir.clone(), sent_keep: 10 };
    let mut up = Uploader::new(cfg, Secret::key(KEY).unwrap(), Fake { answers: VecDeque::new(), taken: Vec::new() }, false, None);
    let mut log = Vec::new();
    for _ in 0..2 {
        up.poll(&mut |_| {}, &mut |l| log.push(l.to_owned())).unwrap();
    }
    assert_eq!((names(&dir), log.len()), (vec!["a.json".to_owned()], 1));
}

#[test]
fn no_outbox_yet() {
    assert_eq!(run(&std::env::temp_dir().join("motor-upload-no-such-folder"), &[], true, None).out, Ok(None));
}
