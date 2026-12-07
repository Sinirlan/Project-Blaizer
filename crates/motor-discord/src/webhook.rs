//! Sending a message to a Discord webhook (#784) and what its answer means. Nothing here returns or prints the address.

use std::time::Duration;

use serde_json::Value;

use crate::config::Secret;
use crate::post::{Message, CARD_FILE};

pub use motor_https::Outcome;

pub trait Sender {
    fn send(&mut self, message: &Message) -> Outcome;
}

/// A `multipart/form-data` body of the message and its card (Discord's `payload_json` and `files[0]`), and its
/// boundary: one that occurs in neither part.
pub fn multipart(json: &str, png: &[u8], seed: u64) -> (String, Vec<u8>) {
    let mut n = seed;
    let boundary = loop {
        let b = format!("motorhead-card-{n:016x}");
        let bytes = b.as_bytes();
        if !json.contains(&b) && !png.windows(bytes.len()).any(|w| w == bytes) {
            break b;
        }
        n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    };
    let mut body = Vec::with_capacity(png.len() + json.len() + 400);
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n").as_bytes());
    body.extend_from_slice(json.as_bytes());
    body.extend_from_slice(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"files[0]\"; filename=\"{CARD_FILE}\"\r\nContent-Type: image/png\r\n\r\n").as_bytes());
    body.extend_from_slice(png);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (boundary, body)
}

/// What a status code, the `Retry-After` header and the body mean.
pub fn outcome(status: u16, retry_after: Option<&str>, body: &str) -> Outcome {
    // seconds, with a fraction; the body is more exact than the header
    let secs = (status == 429).then(|| serde_json::from_str::<Value>(body).ok().and_then(|v| v["retry_after"].as_f64()).or_else(|| retry_after.and_then(|h| h.trim().parse().ok()))).flatten();
    motor_https::classify(status, secs, body)
}

/// The real webhook, over HTTPS.
pub struct Webhook {
    agent: ureq::Agent,
    url: Secret,
}

impl Webhook {
    pub fn new(url: Secret) -> Webhook {
        let agent = motor_https::agent(concat!("motorhead-discord/", env!("CARGO_PKG_VERSION")), Duration::from_secs(30));
        Webhook { agent, url }
    }
}

impl Sender for Webhook {
    fn send(&mut self, message: &Message) -> Outcome {
        // wait=true: Discord answers after the message is saved, and says so if it is not
        let url = self.url.expose();
        let sep = if url.contains('?') { '&' } else { '?' };
        let req = self.agent.post(format!("{url}{sep}wait=true"));
        let answer = match &message.card {
            None => req.content_type("application/json").send(message.json.to_string()),
            Some(png) => {
                let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64) ^ u64::from(std::process::id());
                let (boundary, body) = multipart(&message.json.to_string(), png, seed);
                req.content_type(format!("multipart/form-data; boundary={boundary}")).send(&body[..])
            }
        };
        let out = match answer {
            Ok(mut res) => {
                let status = res.status().as_u16();
                let retry = res.headers().get("retry-after").and_then(|h| h.to_str().ok()).map(str::to_owned);
                let body = res.body_mut().read_to_string().unwrap_or_default();
                outcome(status, retry.as_deref(), &body)
            }
            Err(e) => Outcome::Later(e.to_string()),
        };
        match out {
            Outcome::Later(s) => Outcome::Later(self.url.redact(&s)),
            Outcome::Rejected(s) => Outcome::Rejected(self.url.redact(&s)),
            Outcome::Gone(s) => Outcome::Gone(self.url.redact(&s)),
            o => o,
        }
    }
}

/// `--dry-run`: the message is printed, nothing is sent.
pub struct Print;

impl Sender for Print {
    fn send(&mut self, message: &Message) -> Outcome {
        println!("{}", serde_json::to_string_pretty(&message.json).unwrap_or_else(|_| message.json.to_string()));
        if let Some(png) = &message.card {
            println!("[{CARD_FILE}, {} KB]", png.len().div_ceil(1024));
        }
        Outcome::Sent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use motor_https::{WAIT_DEFAULT, WAIT_MAX};

    #[test]
    fn a_card_as_form_data() {
        let (b, body) = multipart(r#"{"a":1}"#, b"\x89PNG..", 7);
        assert_eq!(b, "motorhead-card-0000000000000007");
        let want = format!("--{b}\r\nContent-Disposition: form-data; name=\"payload_json\"\r\nContent-Type: application/json\r\n\r\n{{\"a\":1}}\r\n--{b}\r\nContent-Disposition: form-data; name=\"files[0]\"; filename=\"card.png\"\r\nContent-Type: image/png\r\n\r\n\u{fffd}PNG..\r\n--{b}--\r\n");
        assert_eq!(String::from_utf8_lossy(&body), want);
        // a boundary that is in the picture is not used
        let (b2, _) = multipart("{}", b"xxmotorhead-card-0000000000000007xx", 7);
        assert_ne!(b2, b);
    }

    #[test]
    fn what_the_answers_mean() {
        assert_eq!(outcome(204, None, ""), Outcome::Sent);
        assert_eq!(outcome(200, None, "{}"), Outcome::Sent);
        assert_eq!(outcome(429, Some("9"), r#"{"retry_after":0.65,"global":false}"#), Outcome::Wait(Duration::from_secs_f64(0.75)));
        assert_eq!(outcome(429, Some("2"), "slow down"), Outcome::Wait(Duration::from_secs_f64(2.1)));
        assert_eq!(outcome(429, None, ""), Outcome::Wait(WAIT_DEFAULT));
        assert_eq!(outcome(429, None, r#"{"retry_after":1e30}"#), Outcome::Wait(WAIT_MAX + Duration::from_millis(100)));
        assert!(matches!(outcome(502, None, ""), Outcome::Later(s) if s == "HTTP 502"));
        assert!(matches!(outcome(400, None, r#"{"embeds":["0"]}"#), Outcome::Rejected(_)));
        for gone in [301, 401, 403, 404] {
            assert!(matches!(outcome(gone, None, ""), Outcome::Gone(_)), "{gone}");
        }
    }
}
