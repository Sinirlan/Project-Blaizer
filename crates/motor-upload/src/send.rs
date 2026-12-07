//! Sending one report to the site (#835) and what its answer means. Nothing here returns or prints the API key.

use std::path::PathBuf;
use std::time::Duration;

use motor_https::{Outcome, Secret};
use serde_json::Value;

/// One report of the outbox, ready to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub file: PathBuf,
    /// what `--dry-run` shows: race id, mode, track, rows (never the key, never the recording)
    pub summary: String,
    /// the document with `"apiKey"` added
    pub body: String,
}

impl Job {
    /// The job of the file's `text`, or why it is no report (the file is then refused for good).
    pub fn new(file: PathBuf, text: &str, key: &Secret) -> Result<Job, String> {
        let v: Value = serde_json::from_str(text).map_err(|e| format!("not a JSON document: {e}"))?;
        let (Some(id), Some(_)) = (v["raceId"].as_str(), v["schemaVersion"].as_str()) else {
            return Err("not a race report (no raceId and schemaVersion)".to_owned());
        };
        if v.get("apiKey").is_some() {
            return Err("the file has an apiKey of its own".to_owned());
        }
        let body = with_key(text, key)?;
        let summary = format!(
            "race {id}, mode {}, track {}, {} results, recording {}, body {} KB",
            v["mode"].as_str().unwrap_or("-"),
            v["track"].as_str().unwrap_or("-"),
            v["results"].as_array().map_or(0, Vec::len),
            if v["raceRecording"].is_string() { "yes" } else { "no" },
            body.len().div_ceil(1024)
        );
        Ok(Job { file, summary, body })
    }
}

/// `text` (a JSON object) with `"apiKey"` as its first member; the rest stays as the server wrote it.
pub fn with_key(text: &str, key: &Secret) -> Result<String, String> {
    let rest = text.trim_start().strip_prefix('{').ok_or("not a JSON object")?;
    let key = serde_json::to_string(key.expose()).map_err(|e| e.to_string())?;
    Ok(format!("{{\"apiKey\":{key},{rest}"))
}

pub trait Sender {
    fn send(&mut self, job: &Job) -> Outcome;
}

/// What the site answered: `{"success":true,...}` or `{"success":false,"message":...}`. Its own words come with a refusal.
pub fn answer(status: u16, retry_after: Option<&str>, body: &str) -> Outcome {
    let json: Option<Value> = serde_json::from_str(body).ok();
    let said = json.as_ref().and_then(|v| v["message"].as_str()).map(|m| format!("HTTP {status}: {}", m.chars().filter(|c| !c.is_control()).take(200).collect::<String>()));
    match motor_https::classify(status, retry_after.and_then(|h| h.trim().parse().ok()), body) {
        Outcome::Sent if json.as_ref().is_some_and(|v| v["success"].as_bool() == Some(true)) => Outcome::Sent,
        // a 2xx that does not say success is a refusal
        Outcome::Sent => Outcome::Rejected(said.unwrap_or_else(|| format!("HTTP {status}: {}", body.chars().filter(|c| !c.is_control()).take(200).collect::<String>()))),
        // the site has this raceId already (a resend after a kill, or an answer that was lost): the report is there [O]
        Outcome::Rejected(_) if status == 409 => Outcome::Sent,
        Outcome::Rejected(_) if status == 413 => Outcome::Rejected("HTTP 413: the site takes no body this big (its request size limit)".to_owned()),
        Outcome::Rejected(s) => Outcome::Rejected(said.unwrap_or(s)),
        Outcome::Gone(s) => Outcome::Gone(said.unwrap_or(s)),
        o => o,
    }
}

/// The real site, over HTTPS.
pub struct Site {
    agent: ureq::Agent,
    url: String,
    key: Secret,
}

impl Site {
    pub fn new(url: String, key: Secret) -> Site {
        // a long race is a few MB: the time-out leaves room for a slow line
        Site { agent: motor_https::agent(concat!("motorhead-upload/", env!("CARGO_PKG_VERSION")), Duration::from_secs(120)), url, key }
    }
}

impl Sender for Site {
    fn send(&mut self, job: &Job) -> Outcome {
        let out = match self.agent.post(&self.url).content_type("application/json").send(job.body.as_bytes()) {
            Ok(mut res) => {
                let status = res.status().as_u16();
                let retry = res.headers().get("retry-after").and_then(|h| h.to_str().ok()).map(str::to_owned);
                let body = res.body_mut().read_to_string().unwrap_or_default();
                answer(status, retry.as_deref(), &body)
            }
            Err(e) => Outcome::Later(e.to_string()),
        };
        match out {
            Outcome::Later(s) => Outcome::Later(self.key.redact(&s)),
            Outcome::Rejected(s) => Outcome::Rejected(self.key.redact(&s)),
            Outcome::Gone(s) => Outcome::Gone(self.key.redact(&s)),
            o => o,
        }
    }
}

/// `--dry-run`: what would be sent is described, nothing is sent.
pub struct Print;

impl Sender for Print {
    fn send(&mut self, job: &Job) -> Outcome {
        println!("{}: {}", job.file.display(), job.summary);
        Outcome::Sent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "TestKey-NotReal-0123";

    #[test]
    fn the_key_goes_first_and_the_rest_stays() {
        let key = Secret::key(KEY).unwrap();
        let text = "{\n  \"schemaVersion\": \"1.0\",\n  \"raceId\": \"r1\",\n  \"results\": [{}, {}],\n  \"raceRecording\": \"AAAA\"\n}\n";
        let job = Job::new(PathBuf::from("r1.json"), text, &key).unwrap();
        assert!(job.body.starts_with(&format!("{{\"apiKey\":\"{KEY}\",\n")));
        assert!(job.body.ends_with("\"raceRecording\": \"AAAA\"\n}\n"));
        let v: Value = serde_json::from_str(&job.body).unwrap();
        assert_eq!((v["apiKey"].as_str(), v["raceId"].as_str()), (Some(KEY), Some("r1")));
        assert_eq!(job.summary, "race r1, mode -, track -, 2 results, recording yes, body 1 KB");
        assert!(!job.summary.contains(KEY));
        // an awkward key is escaped
        let odd = Secret::key("a\"b\\c").unwrap();
        let v: Value = serde_json::from_str(&with_key("{\"x\":1}", &odd).unwrap()).unwrap();
        assert_eq!(v["apiKey"].as_str(), Some("a\"b\\c"));
    }

    #[test]
    fn what_is_no_report() {
        let key = Secret::key(KEY).unwrap();
        for bad in ["", "[1]", "{}", "{\"raceId\":\"x\"}", "not json", "{\"raceId\":\"x\",\"schemaVersion\":\"1.0\",\"apiKey\":\"mine\"}"] {
            assert!(Job::new(PathBuf::new(), bad, &key).is_err(), "{bad}");
        }
    }

    #[test]
    fn what_the_answers_mean() {
        assert_eq!(answer(200, None, r#"{"success":true}"#), Outcome::Sent);
        assert!(matches!(answer(200, None, r#"{"success":false,"message":"bad track"}"#), Outcome::Rejected(s) if s == "HTTP 200: bad track"));
        assert!(matches!(answer(200, None, ""), Outcome::Rejected(_)));
        assert!(matches!(answer(400, None, r#"{"success":false,"message":"raceId exists"}"#), Outcome::Rejected(s) if s == "HTTP 400: raceId exists"));
        assert!(matches!(answer(401, None, r#"{"success":false,"message":"serverName and apiKey are required."}"#), Outcome::Gone(s) if s.contains("apiKey are required")));
        assert_eq!(answer(409, None, r#"{"success":false,"message":"A race with raceId x has already been uploaded."}"#), Outcome::Sent);
        assert!(matches!(answer(413, None, "<html>too large</html>"), Outcome::Rejected(s) if s.contains("request size limit")));
        assert_eq!(answer(429, Some("3"), ""), Outcome::Wait(Duration::from_secs_f64(3.1)));
        assert!(matches!(answer(502, None, "<html>"), Outcome::Later(_)));
        assert!(matches!(answer(500, None, r#"{"success":false,"message":"db down"}"#), Outcome::Later(_)));
    }
}
