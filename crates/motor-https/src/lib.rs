//! What `motorhead-discord` (#784) and `motorhead-upload` (#835) share: a secret value that never prints, the HTTPS agent
//! and the meaning of an answer's status. Nothing here returns or prints a secret.

use std::fmt;
use std::time::Duration;

/// The longest wait a 429 may ask for.
pub const WAIT_MAX: Duration = Duration::from_secs(600);
pub const WAIT_DEFAULT: Duration = Duration::from_secs(5);

/// A value that never shows itself: a webhook's address or an API key. `Debug` prints only its label.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret {
    value: String,
    label: &'static str,
    /// the last path part of an address is secret too (a webhook's token)
    path_token: bool,
}

/// `https://`, or `http://` to this machine (a test server); no spaces.
fn address_ok(v: &str) -> bool {
    let local = ["http://127.0.0.1", "http://localhost", "http://[::1]"].iter().any(|p| v.strip_prefix(p).is_some_and(|rest| rest.starts_with([':', '/'])));
    let https = v.strip_prefix("https://").is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'));
    (https || local) && !v.chars().any(|c| c.is_whitespace() || c.is_control())
}

impl Secret {
    /// A webhook's address: `address_ok`; its token (the last path part) is redacted on its own as well.
    pub fn url(v: &str) -> Result<Secret, String> {
        if address_ok(v) {
            Ok(Secret { value: v.to_owned(), label: "<webhook>", path_token: true })
        } else {
            Err("not a webhook address (https://...; the value is not shown)".to_owned())
        }
    }

    /// An API key: anything printable without spaces.
    pub fn key(v: &str) -> Result<Secret, String> {
        if !v.is_empty() && !v.chars().any(|c| c.is_whitespace() || c.is_control()) {
            Ok(Secret { value: v.to_owned(), label: "<key>", path_token: false })
        } else {
            Err("not a key (no spaces; the value is not shown)".to_owned())
        }
    }

    pub fn expose(&self) -> &str {
        &self.value
    }

    /// `text` without the secret or its parts.
    pub fn redact(&self, text: &str) -> String {
        let mut out = text.replace(&self.value, self.label);
        if self.path_token {
            // the token is the last part of the path
            if let Some(token) = self.value.split(['?', '#']).next().and_then(|u| u.trim_end_matches('/').rsplit('/').next()) {
                if token.len() >= 8 {
                    out = out.replace(token, "<token>");
                }
            }
        }
        out
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label)
    }
}

/// An address that is not secret (a site's upload URL): `https://`, or `http://` to this machine.
pub fn https_url(v: &str) -> Result<String, String> {
    if address_ok(v) {
        Ok(v.to_owned())
    } else {
        Err(format!("\"{v}\" is not an address (https://...)"))
    }
}

/// What became of one try.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    /// 429: the other side says when to try again
    Wait(Duration),
    /// no connection, a time-out or a 5xx: worth another try later
    Later(String),
    /// it will never take this message (another 4xx): skip it
    Rejected(String),
    /// the address or the key is wrong or gone: nothing can be sent, and none may be lost
    Gone(String),
}

/// The agent: no redirect is followed, a status is no error, one global time-out.
pub fn agent(user_agent: &str, timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).max_redirects_will_error(false).timeout_global(Some(timeout)).user_agent(user_agent).build().new_agent()
}

/// What a status code means. `retry_secs` is the wait a 429 asks for (header or body, the caller reads it).
pub fn classify(status: u16, retry_secs: Option<f64>, body: &str) -> Outcome {
    let said = || {
        let short: String = body.chars().filter(|c| !c.is_control()).take(200).collect();
        format!("HTTP {status} {short}").trim_end().to_owned()
    };
    match status {
        200..=299 => Outcome::Sent,
        429 => Outcome::Wait(retry_secs.filter(|s| s.is_finite() && *s >= 0.0).map_or(WAIT_DEFAULT, |s| Duration::from_secs_f64(s.min(WAIT_MAX.as_secs_f64()) + 0.1))),
        401 | 403 | 404 => Outcome::Gone(said()),
        408 => Outcome::Later(said()),
        400..=499 => Outcome::Rejected(said()),
        // a redirect is not followed: it is no webhook
        300..=399 => Outcome::Gone(said()),
        _ => Outcome::Later(said()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "https://discord.com/api/webhooks/123/SeCrEtToKeN-abc_def";

    #[test]
    fn addresses() {
        for bad in ["http://discord.com/x", "https://", "ftp://x/y", "http://localhost.evil.example/x", "https://a b/x"] {
            assert!(Secret::url(bad).is_err() && https_url(bad).is_err(), "{bad}");
        }
        for ok in ["http://127.0.0.1:8099/hook", "http://localhost/hook", URL] {
            assert!(Secret::url(ok).is_ok() && https_url(ok).is_ok(), "{ok}");
        }
    }

    #[test]
    fn nothing_shows() {
        let s = Secret::url(URL).unwrap();
        assert_eq!(format!("{s:?}"), "<webhook>");
        assert_eq!(s.redact(&format!("bad uri {URL}?wait=true and SeCrEtToKeN-abc_def")), "bad uri <webhook>?wait=true and <token>");
        let k = Secret::key("TestKey-NotReal-0123").unwrap();
        assert_eq!(format!("{k:?}"), "<key>");
        assert_eq!(k.redact("sent TestKey-NotReal-0123 as key"), "sent <key> as key");
        for bad in ["", "a b", "a\nb"] {
            assert!(Secret::key(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn what_the_statuses_mean() {
        assert_eq!(classify(204, None, ""), Outcome::Sent);
        assert_eq!(classify(429, Some(2.0), ""), Outcome::Wait(Duration::from_secs_f64(2.1)));
        assert_eq!(classify(429, None, ""), Outcome::Wait(WAIT_DEFAULT));
        assert_eq!(classify(429, Some(1e30), ""), Outcome::Wait(WAIT_MAX + Duration::from_millis(100)));
        assert!(matches!(classify(502, None, ""), Outcome::Later(s) if s == "HTTP 502"));
        assert!(matches!(classify(408, None, ""), Outcome::Later(_)));
        assert!(matches!(classify(413, None, "big"), Outcome::Rejected(s) if s == "HTTP 413 big"));
        for gone in [301, 401, 403, 404] {
            assert!(matches!(classify(gone, None, ""), Outcome::Gone(_)), "{gone}");
        }
    }
}
