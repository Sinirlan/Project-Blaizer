//! The server's web interface (#414, our design): a small HTTP/1.1 listener inside `motorhead-server`.
//! As-built notes: re-notes/23-netcode.md "Web interface".
//!
//! - `GET /`, `/app.js`, `/style.css`: the page, embedded from `crates/motor-net/web/`.
//! - `GET /api/status`: public JSON of the rooms, the players in them and the load, and whether there are accounts
//!   (`"accounts"`, so the page knows which sign-in to offer). No addresses, no log.
//! - `GET /api/admin`: for whoever is signed in, shaped by the role (#566). A viewer gets the status, the connections
//!   without their addresses and the counters; a moderator, an admin and the owner token also every connection's
//!   address, the bans and the recent log. All get `me`: the name, the role, whether the password must be changed.
//! - `POST /api/admin`: one console command line in the body (`Admin::parse`), if the caller's role may send it
//!   (`webauth::need`): 401 not signed in, 403 not allowed.
//! - `POST /api/login` (#566): the header `Authorization: Login` and the body `NAME`, a line break, `PASSWORD`, for a
//!   sign-in key. `POST /api/logout` ends the sign-in of the key it comes with. Both only with an accounts file.
//! - `GET /api/users` (#566): the accounts, for an admin and the owner token: name, role, whether a start password
//!   must still be changed (and is too old), open sign-ins, whether the caller may change it. `POST /api/users`: one
//!   line, `add NAME ROLE`, `role NAME ROLE`, `reset NAME`, `del NAME` (`webauth::UserCmd`, rank rule
//!   `webauth::may_edit`). `add` and `reset` answer with a start password the server made, shown this once.
//! - `POST /api/password` (#566): the body `PASSWORD NOW`, a line break, `NEW PASSWORD`, with a sign-in key. Every
//!   sign-in of the account ends and the answer has a new key for this one.
//! - `GET /api/races`: public JSON of the race archive (`archive`, #563): file, size, date, track, laps, name and
//!   players of each kept recording, the newest first; `[]` without an archive.
//! - `GET /api/races/FILE`: public, the recording itself (`application/octet-stream`, `Content-Disposition:
//!   attachment`). Only a name of the archive's own form (`archive::valid_name`), never a path; at most
//!   `MAX_DOWNLOADS` at a time, each with `SEND_DEADLINE`.
//! - `GET /api/records` and `/api/records/meta` (#816): public, the leaderboard (`records`), for another site to
//!   pull; the contract is `docs/records-api.md`. `RecordsQuery` takes only the words, digits and commas it knows
//!   (400 otherwise). These replies alone may be kept (`RECORDS_CACHE`) and carry an `ETag`: `If-None-Match` of it
//!   is answered 304. 404 with `Records Off`.
//!
//! Off unless the program is told a port; the program binds it to localhost unless told an address.
//!
//! Who is asking (`Web::authorise`, #566) is in the header `Authorization: Bearer ...` (a header, not a cookie, so
//! another site cannot make a browser send it):
//! - nothing, or nothing after `Bearer`: 401, and nothing is spent on it.
//! - a sign-in key (`mhs_...`, `webauth`): looked up among the sign-ins and compared with nothing else. One that is
//!   not there gets 401 and spends nothing (a page left open over a restart locks nobody out); one that is there
//!   touches no limit at all. The role is the account's as it is now.
//! - anything else is meant as the owner's token (`WebToken`), compared in constant time, and only if a token is
//!   set: without one nothing can be the owner. A wrong one spends `BAD_TOKENS` of its address; an address that has
//!   spent them gets 429 even with the right token.
//!
//! The owner token may do everything, with accounts too: it is the way back in. With no token and no account there
//! is nobody to let in, and the admin route does not exist (404). An account whose password is a start password may
//! only choose a password and sign out until it has one of its own (403 with `"change":true`); a start password
//! signs nobody in once it is `users::START_PASSWORD_SECS` (7 days) old.
//!
//! An account edit is one write of the accounts file (`Users::edit_or`): the rank rule is asked again inside it, with
//! the accounts as they are then, and a reset or a new password is written only if the account still has the
//! generation it had when its hash was made. Disk first, then memory: a file that cannot be written changes nothing
//! (500). The hash is made before, in the one place for password checks.
//!
//! Signing in is one password check at a time and never a queue (503 at once), and at most `SIGN_INS` a second for
//! the whole server: a check is an Argon2 hash. A name without an account is checked against a hash of nothing and
//! answered like a wrong password. Wrong passwords spend `BAD_LOGINS` of the address and `BAD_NAMES` of the name
//! that was tried, account or not; nothing locks for good. Every sign-in spends `LOGIN_STARTS` of the address, and a
//! good one `SIGNED_IN` of the account (#568). Where an account (or the owner token) was right before (`Known`), the
//! name's count (or the shared bucket of a full wrong-token table) does not keep it out, and its checks have their
//! own `KNOWN_SIGN_INS`. An account's commands are `COMMANDS`; the lines about wrong tries are `FAILURES` in all.
//! The address tables count by `limit::web_key` (an IPv6 /56).
//!
//! Limits: at most `MAX_CONNS` requests at a time (more get 503), one request per connection (`Connection: close`),
//! a head of `MAX_HEAD` bytes and a body of `MAX_BODY`, `DEADLINE` for the whole request; per address `REQUESTS`.
//! Behind a reverse proxy every request comes from the proxy. When the program is told the proxy's address
//! (`WebProxy`), the last entry of `X-Forwarded-For` in a request from that address is the client's address, for the
//! limits and the log; from anybody else the header is not believed.
//!
//! The web interface's log lines are made of what the server understood, never of a request's text: no password,
//! key or token, and a name only when it is an account's.
//!
//! Every player-supplied text goes out as a JSON string with `<`, `>` and `&` escaped too, and the page builds its
//! DOM from text only; the Content-Security-Policy allows the page's own script and nothing inline.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::archive;
use crate::config::{self, Edit, LogLevel, Settings};
use crate::limit::{web_key, AddrLimits, Bucket, Known, Limits, NameLimits, Rate};
use crate::proto::{Phase, TableRow, CAR_MAX, TRACK_MAX};
use crate::records::{Board, Kind, CAR_NAMES, TOP_MAX, TRACK_NAMES};
use crate::server::{Admin, Counters, DailyInfo, LiveConfig, LogLine, PlayerFiles, PlayerInfo, Remote, Snapshot};
use crate::users::{self, lock, name_problem, password_problem, start_expired, Account, Cost, Hasher, Role, Users};
use crate::webauth::{self, may_edit, same, Caller, Sessions, UserCmd, KEY_PREFIX};

/// The port the guide suggests (`WebPort`); the program's default is 0 = off.
pub const SUGGESTED_PORT: u16 = 16080;
/// The shortest admin token the program takes.
pub const MIN_TOKEN_CHARS: usize = 16;
pub const MAX_TOKEN_CHARS: usize = 128;

/// Requests served at the same time.
const MAX_CONNS: usize = 16;
/// Requests of one address (`web_key`) served at the same time (#568): one address never holds every slot. The
/// proxy's own address (`WebProxy`) is exempt, all its visitors come from there.
const PER_ADDR_CONNS: usize = 4;
const MAX_HEAD: usize = 8192;
/// The Server Settings' save (#634) sends up to every key a line: 4 KB holds them all with a message of the day
/// in any script.
const MAX_BODY: usize = 4096;
/// One read may wait this long; the whole request has `DEADLINE`.
const READ_TIMEOUT: Duration = Duration::from_secs(2);
const DEADLINE: Duration = Duration::from_secs(3);
const ACCEPT_POLL: Duration = Duration::from_millis(20);
/// Every request of one address.
const REQUESTS: Rate = Rate::new(10.0, 20.0);
/// Wrong owner tokens of one address: five, then one every 30 s.
const BAD_TOKENS: Rate = Rate::new(1.0 / 30.0, 5.0);
/// Wrong passwords of one address: five, then one every 30 s. Apart from `BAD_TOKENS`, so that mistyped passwords
/// never keep the owner token out.
const BAD_LOGINS: Rate = Rate::new(1.0 / 30.0, 5.0);
/// Wrong passwords for one name, from anywhere: ten, then one a minute. A name without an account counts too.
const BAD_NAMES: Rate = Rate::new(1.0 / 60.0, 10.0);
/// Password checks the whole server starts in a second: each is a hash's time and memory.
const SIGN_INS: Rate = Rate::new(4.0, 4.0);
/// Password checks of sign-ins from a `Known` place (#568): a count of their own, so that strangers' tries never
/// use up the starts of whoever signed in from there before.
const KNOWN_SIGN_INS: Rate = Rate::new(2.0, 4.0);
/// Sign-ins (and new passwords) one address starts, right or wrong: ten, then one every 5 s (#568). Asked before the
/// check's place, spent once it is this request's turn. More than `BAD_LOGINS`, so a sign-in before them never cuts
/// into an address's wrong tries.
const LOGIN_STARTS: Rate = Rate::new(0.2, 10.0);
/// Good sign-ins of one account: five, then one every 10 s (#568). Only who has the password can spend them, so they
/// are asked before the hash and spent after it.
const SIGNED_IN: Rate = Rate::new(0.1, 5.0);
/// Commands of one account (`/api/admin` and `/api/users`): ten, then one every 2 s (#568). Each is a log line.
const COMMANDS: Rate = Rate::new(0.5, 10.0);
/// Log lines about wrong tokens and wrong passwords, for the whole server: thirty, then one a second (#568). The
/// lines beyond it are counted and the next one says how many.
const FAILURES: Rate = Rate::new(1.0, 30.0);
/// Password checks at the same time.
const MAX_SIGNING: usize = 1;
/// Log lines about requests of one address that came without a sign-in or asked for what their role may not:
/// five, then one every 30 s. Such a request spends nothing, so its log line must not be free.
const NOTES: Rate = Rate::new(1.0 / 30.0, 5.0);
/// Downloads of recordings at the same time (of the `MAX_CONNS`), so they never take every slot.
const MAX_DOWNLOADS: usize = 2;
/// `send` writes this much at a time.
const SEND_PIECE: usize = 16 * 1024;
/// A reply has this long to be sent: a recording of a few MB over a slow link, not a reader that never finishes.
const SEND_DEADLINE: Duration = Duration::from_secs(120);
/// Log lines `/api/admin` gives, the newest.
const LOG_SHOWN: usize = 200;
/// How long a reply of `/api/records` may be kept (every other reply is `no-store`).
const RECORDS_CACHE: &str = "public, max-age=60";
/// The `api` of `/api/records`' JSON (`docs/records-api.md`): raised only when a field goes or changes its meaning.
const RECORDS_API: u32 = 1;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

const INDEX_HTML: &str = include_str!("../web/index.html");
const APP_JS: &str = include_str!("../web/app.js");
const STYLE_CSS: &str = include_str!("../web/style.css");
// the tab icon (rack, re-notes/23-netcode.md "Web interface"): `/favicon.ico` 16 to 64 px, `/icon.png` 180 px; the dev unit's are blue
const FAVICON: &[u8] = include_bytes!("../web/favicon.ico");
const FAVICON_DEV: &[u8] = include_bytes!("../web/favicon-dev.ico");
const ICON: &[u8] = include_bytes!("../web/icon.png");
const ICON_DEV: &[u8] = include_bytes!("../web/icon-dev.png");

/// What the program tells the web interface.
#[derive(Debug, Clone)]
pub struct WebConfig {
    /// TCP address to listen on
    pub bind: SocketAddr,
    /// the owner's token: every right, and the way back in when the accounts fail; empty = none
    pub token: String,
    /// which log lines `/api/admin` shows: the program's own level
    pub log: LogLevel,
    /// the race archive (`ServerConfig::record_dir`, #563) that `/api/races` lists; `None` = none
    pub record_dir: Option<PathBuf>,
    /// the accounts that may sign in (`WebUsers`, #566); `None` = no accounts, the token only
    pub users: Option<Arc<Users>>,
    /// the cost of the hash a password for an unknown name is checked against: `Cost::LIVE` (tests take the lowest)
    pub cost: Cost,
    /// a reverse proxy in front (`WebProxy`, #566): `X-Forwarded-For` is believed from this address and no other
    pub proxy: Option<IpAddr>,
    /// the names the page may be opened under besides IP addresses and `localhost` (`WebHosts`, #568), lower case,
    /// no trailing dot; a request for any other name is 421
    pub hosts: Vec<String>,
    /// a development server (`WebDev`): the page's icon is the blue dev one
    pub dev: bool,
    /// the settings file the owner token may change from the page (#634, `/api/settings`); `None` = no such page
    pub settings: Option<SettingsFile>,
}

/// The settings of a running server as the web page's Server Settings (#634) sees and changes them.
#[derive(Debug, Clone)]
pub struct SettingsFile {
    /// the file the server read, or the one the first save makes
    pub path: PathBuf,
    /// what the server runs with: the file and the flags (its bans and weekly files left out)
    pub current: Settings,
    /// the keys the command line set (`Settings::canon`): they win over the file at the next start
    pub from_flags: Vec<String>,
}

/// Why a token cannot be used, or `None`: printable ASCII without spaces (it goes into a header), 16 to 128 long,
/// and not in the form of a sign-in key.
pub fn token_problem(token: &str) -> Option<String> {
    let n = token.chars().count();
    if !token.chars().all(|c| c.is_ascii_graphic()) {
        Some("letters, digits and punctuation only, no spaces".into())
    } else if !(MIN_TOKEN_CHARS..=MAX_TOKEN_CHARS).contains(&n) {
        Some(format!("{n} characters; {MIN_TOKEN_CHARS} to {MAX_TOKEN_CHARS}"))
    } else if webauth::is_session_key(token) {
        Some(format!("it starts with {KEY_PREFIX}, which is kept for the keys of signed-in accounts"))
    } else {
        None
    }
}

/// The accounts and what checks their passwords: there, or not, together.
struct Accounts {
    users: Arc<Users>,
    hasher: Hasher,
}

/// Whether an account whose password must be changed first is let through: only to choose a password and to sign
/// out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flagged {
    Refused,
    Allowed,
}

/// The web interface of one running server (`ServerHandle::serve_web`).
pub(crate) struct Web {
    cfg: WebConfig,
    remote: Remote,
    log: Box<dyn Fn(&LogLine) + Send + Sync>,
    accounts: Option<Accounts>,
    /// `WebConfig::settings`, held for the whole of a save
    settings: Option<Mutex<SettingsFile>>,
    sessions: Mutex<Sessions>,
    requests: Mutex<AddrLimits>,
    bad_tokens: Mutex<AddrLimits>,
    bad_logins: Mutex<AddrLimits>,
    bad_names: Mutex<NameLimits>,
    /// `say` of each account
    says: Mutex<NameLimits>,
    /// every command of each account
    commands: Mutex<NameLimits>,
    notes: Mutex<AddrLimits>,
    /// where each account and the owner token were right before
    known: Mutex<Known>,
    login_starts: Mutex<AddrLimits>,
    signed_in: Mutex<NameLimits>,
    sign_ins: Mutex<Bucket>,
    known_sign_ins: Mutex<Bucket>,
    /// the `FAILURES` bucket and the lines it kept out since the last one it let through
    failures: Mutex<(Bucket, u64)>,
    /// when the web interface started, ms since 1970: in the leaderboard's `ETag` (#816)
    started_ms: u128,
    active: AtomicUsize,
    /// the requests under way of each `web_key` (`PER_ADDR_CONNS`), the proxy's address left out
    conns: Mutex<HashMap<IpAddr, usize>>,
    downloads: AtomicUsize,
    signing: AtomicUsize,
}

/// One of a bounded number of places (the downloads under way, the password checks), given back when dropped.
struct Place<'a>(&'a AtomicUsize);

impl Place<'_> {
    /// A place, if one of the `max` is free.
    fn take(n: &AtomicUsize, max: usize) -> Option<Place<'_>> {
        n.try_update(Ordering::Relaxed, Ordering::Relaxed, |k| (k < max).then_some(k + 1)).ok().map(|_| Place(n))
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// A request slot, given back when the request's thread ends (also when it could not start): one of `MAX_CONNS`
/// and, but for the proxy's address, one of its address's `PER_ADDR_CONNS`.
struct Slot {
    web: Arc<Web>,
    /// the address's `web_key` when the slot counts against its `PER_ADDR_CONNS`
    key: Option<IpAddr>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(k) = self.key {
            let mut conns = lock(&self.web.conns);
            if let Some(n) = conns.get_mut(&k) {
                *n -= 1;
                if *n == 0 {
                    conns.remove(&k);
                }
            }
        }
        self.web.active.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Web {
    /// The error: accounts are on and the hash an unknown name is checked against cannot be made.
    pub(crate) fn new(mut cfg: WebConfig, remote: Remote, log: Box<dyn Fn(&LogLine) + Send + Sync>) -> Result<Arc<Web>, String> {
        let settings = cfg.settings.take().map(Mutex::new);
        let accounts = match &cfg.users {
            Some(users) => Some(Accounts { users: Arc::clone(users), hasher: Hasher::new(cfg.cost)? }),
            None => None,
        };
        let now = remote.now_ms();
        let web = Arc::new(Web {
            cfg,
            remote,
            log,
            accounts,
            settings,
            sessions: Mutex::default(),
            requests: Mutex::new(AddrLimits::web()),
            bad_tokens: Mutex::new(AddrLimits::web()),
            bad_logins: Mutex::new(AddrLimits::web()),
            bad_names: Mutex::default(),
            says: Mutex::default(),
            commands: Mutex::default(),
            notes: Mutex::new(AddrLimits::web()),
            known: Mutex::default(),
            login_starts: Mutex::new(AddrLimits::web()),
            signed_in: Mutex::default(),
            sign_ins: Mutex::new(Bucket::full(SIGN_INS, now)),
            known_sign_ins: Mutex::new(Bucket::full(KNOWN_SIGN_INS, now)),
            failures: Mutex::new((Bucket::full(FAILURES, now), 0)),
            started_ms: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis()),
            active: AtomicUsize::new(0),
            conns: Mutex::default(),
            downloads: AtomicUsize::new(0),
            signing: AtomicUsize::new(0),
        });
        if let Some(a) = &web.accounts {
            let odd = a.users.snapshot().iter().filter(|x| !a.hasher.same_cost(&x.hash)).count();
            if odd > 0 {
                let c = web.cfg.cost;
                web.warn(format!(
                    "web: {odd} of the accounts have a password hash of another cost than the server's (m={},t={},p={}): how long a sign-in takes tells their names from names without an account. A reset or a new password puts it right",
                    c.memory_kib, c.passes, c.lanes
                ));
            }
        }
        Ok(web)
    }

    /// Take connections until the server stops. `listener` is non-blocking.
    pub(crate) fn run(self: Arc<Web>, listener: &TcpListener) {
        while !self.remote.stopped() {
            let (stream, from) = match listener.accept() {
                Ok(c) => c,
                Err(_) => {
                    std::thread::sleep(ACCEPT_POLL);
                    continue;
                }
            };
            let Some(slot) = self.admit(from.ip()) else {
                // small enough for the socket's buffer: it does not block
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
                send(stream, &Reply::text(503, "busy, try again"), Instant::now() + Duration::from_millis(200));
                continue;
            };
            // a thread that cannot start drops its closure, and the slot with it
            let _ = std::thread::Builder::new().name("motor-net web request".into()).spawn(move || slot.web.connection(stream, from));
        }
    }

    /// Is `peer` the reverse proxy (`WebProxy`)?
    fn is_proxy(&self, peer: IpAddr) -> bool {
        self.cfg.proxy.is_some_and(|p| p.to_canonical() == peer.to_canonical())
    }

    /// A slot for a connection from `peer`, or `None` when the server (`MAX_CONNS`) or the address
    /// (`PER_ADDR_CONNS`) has none left (#568). The proxy counts against the first only.
    fn admit(self: &Arc<Web>, peer: IpAddr) -> Option<Slot> {
        if self.active.fetch_add(1, Ordering::Relaxed) >= MAX_CONNS {
            self.active.fetch_sub(1, Ordering::Relaxed);
            return None;
        }
        let key = (!self.is_proxy(peer)).then(|| web_key(peer));
        if let Some(k) = key {
            let mut conns = lock(&self.conns);
            let n = conns.entry(k).or_insert(0);
            if *n >= PER_ADDR_CONNS {
                drop(conns);
                self.active.fetch_sub(1, Ordering::Relaxed);
                return None;
            }
            *n += 1;
        }
        Some(Slot { web: Arc::clone(self), key })
    }

    /// May `ip` make one more request now (`REQUESTS`)?
    fn request_allowed(&self, ip: IpAddr) -> bool {
        lock(&self.requests).take(self.remote.now_ms(), ip, REQUESTS)
    }

    fn connection(&self, stream: TcpStream, from: SocketAddr) {
        // an accepted socket inherits non-blocking on Windows, not on Linux
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
        let _ = stream.set_write_timeout(Some(READ_TIMEOUT));
        let _ = stream.set_nodelay(true);
        let peer = from.ip();
        // from the proxy (`WebProxy`) the client's address is in the request, so its limit waits for the head
        let proxied = self.is_proxy(peer);
        // a download holds its place until it is sent
        let mut download = None;
        let reply = if !proxied && !self.request_allowed(peer) {
            Reply::text(429, "too many requests")
        } else {
            let mut s = &stream;
            match read_request(&mut s, Instant::now() + DEADLINE) {
                Ok(req) => {
                    let ip = if proxied { req.forwarded.as_deref().and_then(last_forwarded).unwrap_or(peer) } else { peer };
                    if proxied && !self.request_allowed(ip) {
                        Reply::text(429, "too many requests")
                    } else if !host_allowed(&req.host, &self.cfg.hosts) {
                        // the name is the one thing in the request that tells a page re-pointed at this address
                        // (DNS rebinding) from the real one; no request text in the line (#568)
                        self.note(ip, self.remote.now_ms(), format!("web: {ip} asked for a name this server does not answer to; its owner can add it to WebHosts"));
                        Reply::text(421, "this server is not known by that name; its owner can add it to WebHosts")
                    } else if req.method == "GET" && req.path.starts_with("/api/races/") {
                        match Place::take(&self.downloads, MAX_DOWNLOADS) {
                            Some(d) => {
                                download = Some(d);
                                self.handle(&req, ip, self.remote.now_ms())
                            }
                            None => Reply::text(503, "busy, try again"),
                        }
                    } else {
                        self.handle(&req, ip, self.remote.now_ms())
                    }
                }
                Err(code) => Reply::text(code, reason(code)),
            }
        };
        send(stream, &reply, Instant::now() + SEND_DEADLINE);
        drop(download);
    }

    /// The answer to a request of the client at `ip`, at the server's time `now` (ms).
    fn handle(&self, req: &Request, ip: IpAddr, now: u64) -> Reply {
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/" | "/index.html") => Reply::new(200, "text/html; charset=utf-8", INDEX_HTML.into()),
            ("GET", "/app.js") => Reply::new(200, "text/javascript; charset=utf-8", APP_JS.into()),
            ("GET", "/style.css") => Reply::new(200, "text/css; charset=utf-8", STYLE_CSS.into()),
            ("GET", "/favicon.ico") => Reply::new(200, "image/x-icon", (if self.cfg.dev { FAVICON_DEV } else { FAVICON }).to_vec()),
            ("GET", "/icon.png") => Reply::new(200, "image/png", (if self.cfg.dev { ICON_DEV } else { ICON }).to_vec()),
            ("GET", "/api/status") => Reply::json(200, public_status_json(&self.remote.snapshot(), self.accounts.is_some())),
            ("GET", "/api/races") => Reply::json(200, races_json(&self.cfg.record_dir.as_deref().map(archive::list).unwrap_or_default())),
            ("GET", p) if p.starts_with("/api/races/") => self.download(&p["/api/races/".len()..]),
            // #816: the leaderboard, there only with `Records On`
            (_, "/api/records" | "/api/records/meta") if self.remote.records().is_none() => Reply::text(404, reason(404)),
            ("GET", "/api/records") => match RecordsQuery::parse(&req.query) {
                Ok(query) => self.leaderboard(req, |board, top| records_json(board, &query, top)),
                Err(why) => Reply::json(400, answer_json(false, why)),
            },
            ("GET", "/api/records/meta") => self.leaderboard(req, records_meta_json),
            // signing in and out and the accounts are there with an accounts file
            (_, "/api/login" | "/api/logout" | "/api/users" | "/api/password") if self.accounts.is_none() => Reply::text(404, reason(404)),
            ("POST", "/api/login") => self.login(req, ip, now),
            ("POST", "/api/logout") => self.logout(req, ip, now),
            ("POST", "/api/password") => self.password(req, ip, now),
            ("GET", "/api/users") => match self.authorise(req, ip, now, Flagged::Refused) {
                Ok(caller) => self.accounts_view(&caller, ip, now),
                Err(reply) => reply,
            },
            ("POST", "/api/users") => match self.authorise(req, ip, now, Flagged::Refused) {
                Ok(caller) => self.account_edit(&caller, req, ip, now),
                Err(reply) => reply,
            },
            // nobody could be let in, so there is no admin part (as without a token before #566)
            (_, "/api/admin") if !self.somebody_may_sign_in() => Reply::text(404, reason(404)),
            ("GET", "/api/admin") => match self.authorise(req, ip, now, Flagged::Refused) {
                Ok(caller) => self.view(&caller),
                Err(reply) => reply,
            },
            ("POST", "/api/admin") => match self.authorise(req, ip, now, Flagged::Refused) {
                Ok(caller) => self.command(&caller, req, ip, now),
                Err(reply) => reply,
            },
            (_, "/api/settings") if self.settings.is_none() => Reply::text(404, reason(404)),
            ("GET", "/api/settings") => match self.authorise(req, ip, now, Flagged::Refused) {
                Ok(caller) => self.owner_only(&caller, ip, now).unwrap_or_else(|| self.settings_view()),
                Err(reply) => reply,
            },
            ("POST", "/api/settings") => match self.authorise(req, ip, now, Flagged::Refused) {
                Ok(caller) => self.owner_only(&caller, ip, now).unwrap_or_else(|| self.settings_edit(req, ip)),
                Err(reply) => reply,
            },
            (_, "/" | "/index.html" | "/app.js" | "/style.css" | "/favicon.ico" | "/icon.png" | "/api/status" | "/api/admin" | "/api/races" | "/api/login" | "/api/logout" | "/api/users" | "/api/password" | "/api/settings" | "/api/records" | "/api/records/meta") => {
                Reply::text(405, reason(405))
            }
            (_, p) if p.starts_with("/api/races/") => Reply::text(405, reason(405)),
            _ => Reply::text(404, reason(404)),
        }
    }

    /// A recording of the archive, by its file name; anything else is 404.
    fn download(&self, file: &str) -> Reply {
        let Some(path) = self.cfg.record_dir.as_deref().and_then(|d| archive::path(d, file)) else { return Reply::text(404, reason(404)) };
        match std::fs::read(&path) {
            // the name has only letters, digits, `_`, `-` and `.`: nothing to quote in a header
            Ok(body) => Reply::new(200, "application/octet-stream", body).with_header(format!("Content-Disposition: attachment; filename=\"{}\"", archive::download_name(file))),
            Err(_) => Reply::text(404, reason(404)),
        }
    }

    /// A reply of the leaderboard (#816): `json` of the board and `RecordsTop`, or 304 when the caller has it
    /// already. The `ETag` names this start of the web interface, the board's version (which starts again with the
    /// server) and `RecordsTop` (which cuts the tables).
    fn leaderboard(&self, req: &Request, json: impl FnOnce(&Board, usize) -> String) -> Reply {
        let top = self.remote.records_top();
        let Some(board) = self.remote.records() else { return Reply::text(404, reason(404)) };
        let board = board.read().unwrap_or_else(|e| e.into_inner());
        let tag = format!("\"{:x}-{}-{top}\"", self.started_ms, board.version());
        let reply = if req.if_none_match.as_deref().is_some_and(|given| names_tag(given, &tag)) {
            Reply::new(304, "application/json", Vec::new())
        } else {
            Reply::json(200, json(&board, top))
        };
        reply.cached(RECORDS_CACHE).with_header(format!("ETag: {tag}"))
    }

    /// Whether anybody could be let in at all: an owner token is set, or there is an account.
    fn somebody_may_sign_in(&self) -> bool {
        !self.cfg.token.is_empty() || self.accounts.as_ref().is_some_and(|a| !a.users.snapshot().is_empty())
    }

    /// Who is asking, or the answer that says why nobody is (the module's head has the rules).
    ///
    /// The owner is whoever sends the owner token, and only if one is set: an empty token is never compared, or a
    /// request without any would be the owner. A sign-in key is only ever looked up among the sign-ins.
    fn authorise(&self, req: &Request, ip: IpAddr, now: u64, flagged: Flagged) -> Result<Caller, Reply> {
        let Some(given) = bearer(req) else {
            return Err(self.not_signed_in(ip, now));
        };
        if webauth::is_session_key(given) {
            // no limit is asked or spent here: a sign-in that is good is never held up by somebody's wrong tries,
            // and one that has ended (a page left open over a restart) costs its address nothing
            let Some(accounts) = &self.accounts else {
                return Err(unauthorised(self.unsigned_text()));
            };
            let list = accounts.users.snapshot();
            let found = lock(&self.sessions).find(now, given, req.method == "POST", &list);
            return match found {
                Some(Caller::Account { change: true, .. }) if flagged == Flagged::Refused => Err(Reply::json(403, refused_json("choose a password of your own first", true))),
                Some(caller) => Ok(caller),
                None => Err(unauthorised(self.unsigned_text())),
            };
        }
        if self.cfg.token.is_empty() {
            // no owner token is set: there is nothing to compare with, and nothing that is sent can be the owner
            return Err(self.not_signed_in(ip, now));
        }
        // where the token was right before, only the address's own wrong tries count: a table that a flood of
        // addresses has filled, and the bucket they share then, never keep the owner out from there (#568)
        let known = lock(&self.known).knows(now, ip, None);
        let mut bad = lock(&self.bad_tokens);
        let may = if known { bad.would_take_own(now, ip, BAD_TOKENS) } else { bad.would_take(now, ip, BAD_TOKENS) };
        if !may {
            return Err(Reply::json(429, answer_json(false, "too many wrong tokens; wait")));
        }
        if same(given.as_bytes(), self.cfg.token.as_bytes()) {
            drop(bad);
            lock(&self.known).remember(now, ip, None);
            return Ok(Caller::Owner);
        }
        bad.take(now, ip, BAD_TOKENS);
        drop(bad);
        self.failure(now, format!("web: a wrong admin token from {ip}"));
        Err(unauthorised(self.unsigned_text()))
    }

    /// What a request that is nobody's is told.
    fn unsigned_text(&self) -> &'static str {
        if self.accounts.is_some() {
            "not signed in, or the sign-in has ended"
        } else {
            "the admin token is missing or wrong"
        }
    }

    /// The answer to a request that came with nothing to check. Nothing is spent on it; its log line is limited.
    fn not_signed_in(&self, ip: IpAddr, now: u64) -> Reply {
        self.note(ip, now, if self.accounts.is_some() { format!("web: a request without a sign-in from {ip}") } else { format!("web: no admin token from {ip}") });
        unauthorised(self.unsigned_text())
    }

    /// `GET /api/admin`: what the caller's role may see.
    fn view(&self, caller: &Caller) -> Reply {
        let snapshot = self.remote.snapshot();
        let moderates = caller.may(Role::Moderator);
        // a viewer reads only the lines flagged for viewers (#567); the cut to the last lines comes after the filter
        let log: Vec<LogLine> = self.remote.recent_log().into_iter().filter(|l| self.cfg.log.shows(l) && (moderates || l.viewer)).collect();
        let log = &log[log.len().saturating_sub(LOG_SHOWN)..];
        Reply::json(200, if moderates { admin_json(&snapshot, log, caller) } else { viewer_json(&snapshot, log, caller) })
    }

    /// `POST /api/admin`: one command, if the caller's role may send it.
    fn command(&self, caller: &Caller, req: &Request, ip: IpAddr, now: u64) -> Reply {
        let Ok(line) = std::str::from_utf8(&req.body) else { return Reply::json(400, answer_json(false, "the command is not UTF-8")) };
        if let Some(word) = webauth::Word::of(line) {
            return self.console_word(word, caller, ip, now);
        }
        let cmd = match Admin::parse(line) {
            Ok(cmd) => cmd,
            Err(e) => return Reply::json(400, answer_json(false, &e)),
        };
        // the log gets the command as the server understood it, not the request's text
        let what = webauth::describe(&cmd);
        if !caller.may(webauth::need(&cmd)) {
            self.note(ip, now, format!("web: {ip} may not send \"{what}\" as {}", caller.label()));
            return Reply::json(403, refused_json(&format!("the role {} may not do that", caller.role_word()), false));
        }
        if let (Admin::Say(_), Caller::Account { name, .. }) = (&cmd, caller) {
            if !lock(&self.says).take(now, name, Limits::default().chat) {
                return Reply::json(429, answer_json(false, "too many messages; wait"));
            }
        }
        // spent before it runs: one that fails has its log line too
        if let Caller::Account { name, .. } = caller {
            if !lock(&self.commands).take(now, name, COMMANDS) {
                return too_many_commands();
            }
        }
        self.warn(format!("web: {ip} sent \"{what}\" as {}", caller.label()));
        match self.remote.admin(cmd) {
            Ok(done) => Reply::json(200, answer_json(true, &done)),
            Err(e) => Reply::json(400, answer_json(false, &e)),
        }
    }

    /// #817: the console's own words, `status` and `help`: what the program's console prints, as the answer. They only
    /// read, like `GET /api/admin`, so no log line; the rate limit is the commands'.
    fn console_word(&self, word: webauth::Word, caller: &Caller, ip: IpAddr, now: u64) -> Reply {
        if !caller.may(webauth::WORD_ROLE) {
            self.note(ip, now, format!("web: {ip} may not use the console as {}", caller.label()));
            return Reply::json(403, refused_json(&format!("the role {} may not do that", caller.role_word()), false));
        }
        if let Caller::Account { name, .. } = caller {
            if !lock(&self.commands).take(now, name, COMMANDS) {
                return too_many_commands();
            }
        }
        match word {
            webauth::Word::Status => Reply::json(200, answer_json(true, &self.remote.snapshot().to_string())),
            webauth::Word::Help => Reply::json(200, answer_json(true, &webauth::help_text(caller))),
            webauth::Word::Quit => Reply::json(400, answer_json(false, "quit works only on the server's own console")),
        }
    }

    /// #634: the refusal for anybody but the owner token (`None` = the owner).
    fn owner_only(&self, caller: &Caller, ip: IpAddr, now: u64) -> Option<Reply> {
        if matches!(caller, Caller::Owner) {
            return None;
        }
        self.note(ip, now, format!("web: {ip} may not open the server's settings as {}", caller.label()));
        Some(Reply::json(403, refused_json("only the owner token may see or change the server's settings", false)))
    }

    /// The settings as the server runs with them; the message of the day as it is now (`motd` changes it without
    /// the file).
    fn settings_now(&self, file: &SettingsFile) -> Settings {
        let mut s = file.current.clone();
        s.server.motd = self.remote.snapshot().motd;
        s
    }

    /// `GET /api/settings`: every key, its value (never the owner token's), its group and help, and what the page may
    /// do with it.
    fn settings_view(&self) -> Reply {
        let Some(settings) = &self.settings else { return Reply::text(404, reason(404)) };
        let file = lock(settings);
        let now = self.settings_now(&file);
        let keys: Vec<String> = config::key_info()
            .iter()
            .map(|k| {
                let choices: Vec<String> = k.choices.iter().map(|c| q(c)).collect();
                format!(
                    r#"{{"name":{},"group":{},"help":{},"value":{},"edit":{},"choices":[{}],"flag":{}}}"#,
                    q(k.name),
                    q(&k.group),
                    q(&k.help),
                    q(&now.get(k.name).unwrap_or_default()),
                    q(k.edit.word()),
                    choices.join(","),
                    file.from_flags.contains(&Settings::canon(k.name)),
                )
            })
            .collect();
        Reply::json(200, format!(r#"{{"path":{},"exists":{},"keys":[{}]}}"#, q(&file.path.display().to_string()), file.path.is_file(), keys.join(",")))
    }

    /// `POST /api/settings`: `Key value` lines, as the file has them. Every value is checked first and the file the
    /// server would start from with them is read back; only then is it written, and the live keys go to the running
    /// server. A mistake anywhere changes nothing.
    fn settings_edit(&self, req: &Request, ip: IpAddr) -> Reply {
        let Some(settings) = &self.settings else { return Reply::text(404, reason(404)) };
        let Ok(body) = std::str::from_utf8(&req.body) else { return Reply::json(400, answer_json(false, "the settings are not UTF-8")) };
        let mut file = lock(settings);
        let before = self.settings_now(&file);
        let mut next = before.clone();
        let (mut errors, mut seen, mut changed) = (Vec::<(String, String)>::new(), Vec::<&str>::new(), Vec::<(&'static str, Edit)>::new());
        for line in body.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let (key, value) = config::split_line(line);
            let Some((name, edit)) = Settings::key(key) else {
                errors.push((String::new(), format!("unknown key \"{}\"", key.chars().take(32).collect::<String>())));
                continue;
            };
            if seen.contains(&name) {
                errors.push((name.into(), "given twice".into()));
                continue;
            }
            seen.push(name);
            if edit == Edit::ReadOnly {
                errors.push((name.into(), format!("read-only here: change it in {} and restart the server", config::FILE_NAME)));
                continue;
            }
            match next.set(name, value) {
                Err(e) => errors.push((name.into(), e.strip_prefix(&format!("{name}: ")).unwrap_or(&e).to_owned())),
                Ok(()) if next.get(name) != before.get(name) => changed.push((name, edit)),
                Ok(()) => {}
            }
        }
        if errors.is_empty() {
            if let Err(e) = next.check() {
                errors.push((String::new(), e));
            }
        }
        if !errors.is_empty() {
            return Reply::json(400, settings_refused(&errors));
        }
        if changed.is_empty() {
            return Reply::json(200, answer_json(true, "nothing changed"));
        }
        // the file as it is now (it may have been edited by hand since the start), with only these lines changed
        let path = file.path.clone();
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            Err(e) => return Reply::json(500, answer_json(false, &format!("cannot read {}: {e}", path.display()))),
        };
        let changes: Vec<(&str, String)> = changed.iter().map(|&(n, _)| (n, next.get(n).unwrap_or_default())).collect();
        let text = config::rewrite(&text, &changes);
        // a server that could not start from it is not left with it
        if let Err(e) = Settings::parse(&text, path.parent()) {
            return Reply::json(400, settings_refused(&[(String::new(), format!("{} has a mistake, fix it by hand first: {e}", path.display()))]));
        }
        if let Err(e) = config::save(&path, &text) {
            self.warn(format!("web: cannot write the settings file {}: {e}", path.display()));
            // a read-only file system is the service manager's sandbox (systemd `ProtectSystem`), not the file's owner;
            // the save writes a temporary file beside the settings file, so the folder has to be writable
            let hint = match e.kind() {
                io::ErrorKind::ReadOnlyFilesystem | io::ErrorKind::PermissionDenied => ". The server needs to write to the whole folder of the file (it saves through a temporary file beside it): under systemd add ReadWritePaths= for that folder (docs/server.md, \"Saving the settings from the web page\")",
                _ => "",
            };
            return Reply::json(500, answer_json(false, &format!("cannot write {}: {e}{hint}", path.display())));
        }
        let names: Vec<&str> = changed.iter().map(|&(n, _)| n).collect();
        self.warn(format!("web: {ip} changed the settings as {}: {} (in {})", Caller::Owner.label(), names.join(", "), path.display()));
        let (live, restart): (Vec<&str>, Vec<&str>) = names.iter().partition(|n| changed.iter().any(|&(m, e)| m == **n && e == Edit::Live));
        let flags: Vec<&str> = names.iter().copied().filter(|n| file.from_flags.contains(&Settings::canon(n))).collect();
        let mut text = format!("saved to {}", path.display());
        let mut ok = true;
        if !live.is_empty() {
            if let Err(e) = self.remote.admin(Admin::Configure(Box::new(LiveConfig::of(&next.server)))) {
                ok = false;
                text = format!("{text}, but the running server did not take it: {e}");
            }
        }
        file.current = next;
        let list = |v: &[&str]| v.iter().map(|n| q(n)).collect::<Vec<_>>().join(",");
        Reply::json(200, format!(r#"{{"ok":{ok},"text":{},"live":[{}],"restart":[{}],"flags":[{}]}}"#, q(&text), list(&live), list(&restart), list(&flags)))
    }

    /// `POST /api/login`: a name and a password for a sign-in key. The order matters: what cannot be a sign-in is
    /// refused before anything is spent, the limits are asked before the hash, and the hash is the same work for a
    /// name that has an account and one that has none.
    fn login(&self, req: &Request, ip: IpAddr, now: u64) -> Reply {
        let Some(accounts) = &self.accounts else { return Reply::text(404, reason(404)) };
        // a header that no form can send and no other site's script without asking first (a CORS preflight, which
        // gets 405): nobody's browser can be made to try passwords here, or to spend its own address's tries
        if !req.auth.as_deref().is_some_and(|a| a.eq_ignore_ascii_case("Login")) {
            return Reply::json(400, answer_json(false, "sign in with the header \"Authorization: Login\" and the body NAME, a new line, PASSWORD"));
        }
        // the password is everything after the first line break, as it is: never trimmed
        let Some((name, password)) = std::str::from_utf8(&req.body).ok().and_then(|b| b.split_once('\n')) else {
            return Reply::json(400, answer_json(false, "the body is NAME, a new line, PASSWORD"));
        };
        let name = name.trim();
        // every name that cannot be an account's shares one count, so the table holds nothing a request made up
        let counted = if name_problem(name).is_none() { name } else { "" };
        // the account signed in from here before: the name's wrong tries, spent by whoever, do not keep it out, and
        // its check has its own count of starts (#568)
        let known = !counted.is_empty() && lock(&self.known).knows(now, ip, Some(counted));
        let may_try = || {
            if !lock(&self.bad_logins).would_take(now, ip, BAD_LOGINS) || !(known || lock(&self.bad_names).would_take(now, counted, BAD_NAMES)) {
                return Err(too_many_wrong());
            }
            if !lock(&self.login_starts).would_take(now, ip, LOGIN_STARTS) || !lock(&self.signed_in).would_take(now, counted, SIGNED_IN) {
                return Err(too_many_sign_ins());
            }
            Ok(())
        };
        let _turn = match self.hash_turn(now, known, may_try) {
            Ok(turn) => turn,
            Err(reply) => return reply,
        };
        // spent while the place is held: the next request's check after its place sees it
        lock(&self.login_starts).take(now, ip, LOGIN_STARTS);
        let account = accounts.users.find(name);
        let right = match &account {
            Some(a) => accounts.hasher.verify(password, &a.hash),
            None => accounts.hasher.verify_none(password),
        };
        match account {
            // the right start password, too old: said only to whoever knows it, and nothing is spent
            Some(a) if right && a.change.is_some_and(|t| start_expired(t, unix_now())) => {
                self.warn(format!("web: {} tried a start password more than 7 days old from {ip}", a.name));
                Reply::json(403, refused_json("this start password is more than 7 days old: ask an admin for a new one", false))
            }
            Some(a) if right => {
                let key = match webauth::new_key() {
                    Ok(key) => key,
                    Err(e) => {
                        self.warn(format!("web: nobody can sign in: {e}"));
                        return busy();
                    }
                };
                lock(&self.sessions).open(now, &a, key.clone());
                lock(&self.signed_in).take(now, &a.name, SIGNED_IN);
                lock(&self.known).remember(now, ip, Some(&a.name));
                let caller = Caller::Account { name: a.name, role: a.role, change: a.change.is_some() };
                self.warn(format!("web: {} signed in from {ip} as {}", caller.name(), caller.role_word()));
                Reply::json(200, format!(r#"{{"ok":true,"text":"signed in","key":{},"me":{}}}"#, q(&key), me_json(&caller)))
            }
            known => {
                lock(&self.bad_logins).take(now, ip, BAD_LOGINS);
                lock(&self.bad_names).take(now, counted, BAD_NAMES);
                // a name only when it is an account's, and then as the account spells it
                self.failure(
                    now,
                    match known {
                        Some(a) => format!("web: a wrong password for {} from {ip}", a.name),
                        None => format!("web: a failed sign-in from {ip}"),
                    },
                );
                unauthorised("wrong name or password")
            }
        }
    }

    /// `POST /api/logout`: the sign-in of the key the request came with is over.
    fn logout(&self, req: &Request, ip: IpAddr, now: u64) -> Reply {
        let caller = match self.authorise(req, ip, now, Flagged::Allowed) {
            Ok(caller) => caller,
            Err(reply) => return reply,
        };
        let (Caller::Account { name, .. }, Some(key)) = (&caller, bearer(req)) else {
            return Reply::json(400, answer_json(false, "the owner token has no sign-in to end"));
        };
        lock(&self.sessions).close(key);
        self.warn(format!("web: {name} signed out"));
        Reply::json(200, answer_json(true, "signed out"))
    }

    /// The turn to work out a password hash (a sign-in, a new password, a start password): one at a time and no queue
    /// (503 at once), at most `SIGN_INS` a second for the whole server (`KNOWN_SIGN_INS` from a `known` place). `may_try` is
    /// the request's limits (the answer is its 429), asked before and again once it is this request's turn: what the
    /// check before it spent is counted, so two requests that both saw a last try do not both get it.
    fn hash_turn(&self, now: u64, known: bool, may_try: impl Fn() -> Result<(), Reply>) -> Result<Place<'_>, Reply> {
        may_try()?;
        let place = Place::take(&self.signing, MAX_SIGNING).ok_or_else(busy)?;
        may_try()?;
        let (starts, rate) = if known { (&self.known_sign_ins, KNOWN_SIGN_INS) } else { (&self.sign_ins, SIGN_INS) };
        if !lock(starts).take(now, rate) {
            return Err(busy());
        }
        Ok(place)
    }


    /// `GET /api/users`: the accounts, for an admin and the owner token.
    fn accounts_view(&self, caller: &Caller, ip: IpAddr, now: u64) -> Reply {
        let Some(accounts) = &self.accounts else { return Reply::text(404, reason(404)) };
        if !caller.may(Role::Admin) {
            self.note(ip, now, format!("web: {ip} may not see the accounts as {}", caller.label()));
            return Reply::json(403, refused_json(&format!("the role {} may not see the accounts", caller.role_word()), false));
        }
        let list = accounts.users.snapshot();
        let unix = unix_now();
        let sessions = lock(&self.sessions);
        let rows: Vec<String> = list
            .iter()
            .map(|a| {
                format!(
                    r#"{{"name":{},"role":{},"change":{},"expired":{},"sessions":{},"manage":{}}}"#,
                    q(&a.name),
                    q(a.role.word()),
                    a.change.is_some(),
                    a.change.is_some_and(|t| start_expired(t, unix)),
                    sessions.count(now, a),
                    may_edit(caller, &list, &a.name, &[a.role]).is_ok()
                )
            })
            .collect();
        Reply::json(200, format!(r#"{{"accounts":[{}],"me":{}}}"#, rows.join(","), me_json(caller)))
    }

    /// `POST /api/users`: one change to the accounts, if the caller's rank allows it (`webauth::may_edit`).
    fn account_edit(&self, caller: &Caller, req: &Request, ip: IpAddr, now: u64) -> Reply {
        let Some(accounts) = &self.accounts else { return Reply::text(404, reason(404)) };
        if !caller.may(Role::Admin) {
            self.note(ip, now, format!("web: {ip} may not change the accounts as {}", caller.label()));
            return Reply::json(403, refused_json(&format!("the role {} may not manage accounts", caller.role_word()), false));
        }
        let Ok(line) = std::str::from_utf8(&req.body) else { return Reply::json(400, answer_json(false, "the command is not UTF-8")) };
        let cmd = match UserCmd::parse(line) {
            Ok(cmd) => cmd,
            Err(e) => return Reply::json(400, answer_json(false, &e)),
        };
        // only an edit that is made has a log line: asked now, spent when it is made (a refused one has a `note`)
        let name = match caller {
            Caller::Account { name, .. } => Some(name.as_str()),
            Caller::Owner => None,
        };
        if name.is_some_and(|n| !lock(&self.commands).would_take(now, n, COMMANDS)) {
            return too_many_commands();
        }
        let done = match &cmd {
            UserCmd::Add(name, role) => self.add_account(accounts, caller, name, *role, ip, now),
            UserCmd::SetRole(name, role) => self.set_role(accounts, caller, name, *role, ip),
            UserCmd::Reset(name) => self.reset_account(accounts, caller, name, ip, now),
            UserCmd::Del(name) => self.delete_account(accounts, caller, name, ip),
        };
        match done {
            Ok(reply) => {
                if let Some(n) = name {
                    lock(&self.commands).take(now, n, COMMANDS);
                }
                reply
            }
            Err(Unedited::Refused(reply)) => {
                if reply.status == 403 {
                    // the request's name may be nobody's: the log gets the command's word only
                    self.note(ip, now, format!("web: {ip} may not \"{}\" accounts as {}", cmd.verb(), caller.label()));
                }
                reply
            }
            Err(Unedited::Store(e)) => self.store_failed(&e),
        }
    }

    /// A start password and its hash, made in the hash's turn.
    fn start_password(&self, accounts: &Accounts, name: &str, now: u64) -> Result<(String, String), Unedited> {
        let _turn = self.hash_turn(now, false, || Ok(())).map_err(Unedited::Refused)?;
        let password = users::start_password(name)?;
        let hash = accounts.hasher.hash(&password)?;
        Ok((password, hash))
    }

    /// `add NAME ROLE`: a new account with a start password, said once in the answer and never logged.
    fn add_account(&self, accounts: &Accounts, caller: &Caller, name: &str, role: Role, ip: IpAddr, now: u64) -> Result<Reply, Unedited> {
        // what would be refused is refused before a hash is made, and asked again in the write
        let check = |list: &[Account]| -> Result<(), Unedited> {
            may_edit(caller, list, name, &[role]).map_err(forbidden)?;
            match list.iter().find(|a| a.is(name)) {
                Some(a) => Err(Unedited::Refused(Reply::json(409, answer_json(false, &format!("there is an account called {} already", a.name))))),
                None => Ok(()),
            }
        };
        check(&accounts.users.snapshot())?;
        let (password, hash) = self.start_password(accounts, name, now)?;
        accounts.users.edit_or::<_, Unedited>(|list| {
            check(list)?;
            list.push(Account { name: name.to_owned(), role, hash, change: Some(unix_now()), generation: 0 });
            Ok(())
        })?;
        self.warn(format!("web: {ip} added the account {name} ({}) as {}", role.word(), caller.label()));
        Ok(with_password(&format!("added {name} as {}; the start password is shown this once and works for 7 days", role.word()), &password))
    }

    /// `role NAME ROLE`: counts from the account's next request; its sign-ins go on.
    fn set_role(&self, accounts: &Accounts, caller: &Caller, name: &str, role: Role, ip: IpAddr) -> Result<Reply, Unedited> {
        let (spelled, was) = accounts.users.edit_or::<_, Unedited>(|list| {
            let i = list.iter().position(|a| a.is(name)).ok_or_else(|| no_account(name))?;
            may_edit(caller, list, name, &[list[i].role, role]).map_err(forbidden)?;
            let was = std::mem::replace(&mut list[i].role, role);
            Ok((list[i].name.clone(), was))
        })?;
        self.warn(format!("web: {ip} set the role of {spelled} to {} (was {}) as {}", role.word(), was.word(), caller.label()));
        Ok(Reply::json(200, answer_json(true, &format!("the role of {spelled} is {} now", role.word()))))
    }

    /// `reset NAME`: a new start password; the account's sign-ins end.
    fn reset_account(&self, accounts: &Accounts, caller: &Caller, name: &str, ip: IpAddr, now: u64) -> Result<Reply, Unedited> {
        let list = accounts.users.snapshot();
        let a = list.iter().find(|a| a.is(name)).ok_or_else(|| no_account(name))?;
        may_edit(caller, &list, name, &[a.role]).map_err(forbidden)?;
        let generation = a.generation;
        let (password, hash) = self.start_password(accounts, &a.name, now)?;
        let spelled = accounts.users.edit_or::<_, Unedited>(|list| {
            let i = list.iter().position(|a| a.is(name)).ok_or_else(|| no_account(name))?;
            may_edit(caller, list, name, &[list[i].role]).map_err(forbidden)?;
            let a = &mut list[i];
            // the hash was made for the account as it was: one that changed meanwhile is somebody else's change
            if a.generation != generation {
                return Err(changed_meanwhile());
            }
            a.hash = hash;
            a.change = Some(unix_now());
            Ok(a.name.clone())
        })?;
        self.end_stale(&spelled);
        self.warn(format!("web: {ip} gave {spelled} a new start password as {}", caller.label()));
        Ok(with_password(&format!("a new start password for {spelled}, shown this once; it works for 7 days and the sign-ins with the old one have ended"), &password))
    }

    /// `del NAME`: the account and its sign-ins end.
    fn delete_account(&self, accounts: &Accounts, caller: &Caller, name: &str, ip: IpAddr) -> Result<Reply, Unedited> {
        let gone = accounts.users.edit_or::<_, Unedited>(|list| {
            let i = list.iter().position(|a| a.is(name)).ok_or_else(|| no_account(name))?;
            may_edit(caller, list, name, &[list[i].role]).map_err(forbidden)?;
            Ok(list.remove(i))
        })?;
        self.end_stale(&gone.name);
        self.warn(format!("web: {ip} removed the account {} ({}) as {}", gone.name, gone.role.word(), caller.label()));
        Ok(Reply::json(200, answer_json(true, &format!("the account {} is gone", gone.name))))
    }

    /// `POST /api/password`: the password now and a new one, from a signed-in account (also one with a start
    /// password: this is what it may do). Every sign-in of the account ends; the answer has a new key for this one.
    fn password(&self, req: &Request, ip: IpAddr, now: u64) -> Reply {
        let Some(accounts) = &self.accounts else { return Reply::text(404, reason(404)) };
        let caller = match self.authorise(req, ip, now, Flagged::Allowed) {
            Ok(caller) => caller,
            Err(reply) => return reply,
        };
        let Caller::Account { name, .. } = &caller else {
            return Reply::json(400, answer_json(false, "the owner token has no password to change"));
        };
        // as at the sign-in: never trimmed, the new one is everything after the first line break
        let Some((old, new)) = std::str::from_utf8(&req.body).ok().and_then(|b| b.split_once('\n')) else {
            return Reply::json(400, answer_json(false, "the body is the password now, a new line, the new password"));
        };
        let Some(account) = accounts.users.find(name) else { return unauthorised(self.unsigned_text()) };
        if account.change.is_some_and(|t| start_expired(t, unix_now())) {
            return Reply::json(403, refused_json("this start password is more than 7 days old: ask an admin for a new one", false));
        }
        if let Some(why) = password_problem(&account.name, new) {
            return Reply::json(400, answer_json(false, &format!("the new password: {why}")));
        }
        if new == old {
            return Reply::json(400, answer_json(false, "the new password is the one there is now"));
        }
        // the password now is checked like a sign-in's, with its limits: a key alone does not let anybody guess it
        let known = lock(&self.known).knows(now, ip, Some(&account.name));
        let may_try = || {
            if !lock(&self.bad_logins).would_take(now, ip, BAD_LOGINS) || !(known || lock(&self.bad_names).would_take(now, &account.name, BAD_NAMES)) {
                return Err(too_many_wrong());
            }
            if !lock(&self.login_starts).would_take(now, ip, LOGIN_STARTS) {
                return Err(too_many_sign_ins());
            }
            Ok(())
        };
        let hash = {
            let _turn = match self.hash_turn(now, known, may_try) {
                Ok(turn) => turn,
                Err(reply) => return reply,
            };
            lock(&self.login_starts).take(now, ip, LOGIN_STARTS);
            if !accounts.hasher.verify(old, &account.hash) {
                lock(&self.bad_logins).take(now, ip, BAD_LOGINS);
                lock(&self.bad_names).take(now, &account.name, BAD_NAMES);
                self.failure(now, format!("web: a wrong password for {} from {ip} (to change it)", account.name));
                return Reply::json(403, refused_json("that is not the password now", false));
            }
            match accounts.hasher.hash(new) {
                Ok(hash) => hash,
                Err(e) => return self.store_failed(&e),
            }
        };
        let written = accounts.users.edit_or::<_, Unedited>(|list| {
            let a = list.iter_mut().find(|a| a.is(&account.name) && a.generation == account.generation).ok_or_else(changed_meanwhile)?;
            a.hash = hash.clone();
            a.change = None;
            Ok(())
        });
        match written {
            Ok(()) => {}
            Err(Unedited::Refused(reply)) => return reply,
            Err(Unedited::Store(e)) => return self.store_failed(&e),
        }
        // the sign-ins of the old password end, this one too, and this one gets a new key: a key that was out
        // there before the change is no good after it
        let key = webauth::new_key();
        let caller = {
            let mut sessions = lock(&self.sessions);
            let list = accounts.users.snapshot();
            sessions.end_stale(&account.name, &list);
            match (key.as_ref().ok(), list.iter().find(|a| a.is(&account.name) && a.hash == hash)) {
                (Some(key), Some(a)) => {
                    sessions.open(now, a, key.clone());
                    Some(Caller::Account { name: a.name.clone(), role: a.role, change: false })
                }
                _ => None,
            }
        };
        lock(&self.known).remember(now, ip, Some(&account.name));
        self.warn(format!("web: {} chose a new password from {ip}", account.name));
        match (key, caller) {
            (Ok(key), Some(caller)) => Reply::json(200, format!(r#"{{"ok":true,"text":"the password is changed","key":{},"me":{}}}"#, q(&key), me_json(&caller))),
            _ => Reply::json(200, answer_json(true, "the password is changed; sign in with it")),
        }
    }

    /// End the sign-ins the account called `name` no longer has (`Sessions::end_stale`), with the accounts as they
    /// are once the sessions are locked.
    fn end_stale(&self, name: &str) {
        if let Some(accounts) = &self.accounts {
            let mut sessions = lock(&self.sessions);
            sessions.end_stale(name, &accounts.users.snapshot());
        }
    }

    /// The answer when the accounts file could not be written: nothing changed, and the log says why.
    fn store_failed(&self, why: &str) -> Reply {
        self.warn(format!("web: the accounts did not change: {why}"));
        Reply::json(500, answer_json(false, "the accounts could not be saved; nothing changed (the server's log says why)"))
    }

    /// A warning of the web interface: to the program's log and to the recent log.
    fn warn(&self, text: String) {
        let line = LogLine { ms: self.remote.now_ms(), verbose: false, warn: true, viewer: false, text };
        (self.log)(&line);
        self.remote.note(line);
    }

    /// A warning about a wrong token or password: at most `FAILURES` of them for the whole server. A line that gets
    /// through says how many were kept out before it.
    fn failure(&self, now: u64, text: String) {
        let mut f = lock(&self.failures);
        if !f.0.take(now, FAILURES) {
            f.1 += 1;
            return;
        }
        let missed = std::mem::take(&mut f.1);
        drop(f);
        self.warn(if missed == 0 { text } else { format!("{text} (and {missed} more wrong tries not logged)") });
    }

    /// A warning about a request that spent nothing: at most `NOTES` of them per address.
    fn note(&self, ip: IpAddr, now: u64, text: String) {
        if lock(&self.notes).take(now, ip, NOTES) {
            self.warn(text);
        }
    }
}

/// What a request sent as `Authorization: Bearer ...`, if anything.
fn bearer(req: &Request) -> Option<&str> {
    req.auth.as_deref()?.strip_prefix("Bearer ").map(str::trim).filter(|b| !b.is_empty())
}

/// 401 with what HTTP wants beside it.
fn unauthorised(text: &str) -> Reply {
    Reply::json(401, answer_json(false, text)).with_header("WWW-Authenticate: Bearer".into())
}

/// Why an account edit did not happen: refused, with the answer that says why, or the store failed (a list it
/// would not take, a file it could not write, no random numbers): nothing changed, 500.
enum Unedited {
    Refused(Reply),
    Store(String),
}

impl From<String> for Unedited {
    fn from(e: String) -> Unedited {
        Unedited::Store(e)
    }
}

fn forbidden(why: String) -> Unedited {
    Unedited::Refused(Reply::json(403, refused_json(&why, false)))
}

/// The name has passed `name_problem`: it is safe to say back.
fn no_account(name: &str) -> Unedited {
    Unedited::Refused(Reply::json(400, answer_json(false, &format!("there is no account called {name}"))))
}

fn changed_meanwhile() -> Unedited {
    Unedited::Refused(Reply::json(409, answer_json(false, "the account changed meanwhile; look again and try again")))
}

fn too_many_wrong() -> Reply {
    Reply::json(429, answer_json(false, "too many wrong passwords; wait"))
}

fn too_many_sign_ins() -> Reply {
    Reply::json(429, answer_json(false, "too many sign-ins; wait"))
}

fn too_many_commands() -> Reply {
    Reply::json(429, answer_json(false, "too many commands; wait"))
}

fn busy() -> Reply {
    Reply::json(503, answer_json(false, "busy, try again"))
}

/// An answer with a start password in it: the only place it is ever seen.
fn with_password(text: &str, password: &str) -> Reply {
    Reply::json(200, format!(r#"{{"ok":true,"text":{},"password":{}}}"#, q(text), q(password)))
}

/// The time of day as unix seconds: what `change=` holds. A clock before 1970 is 0.
fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The address the proxy saw its client at: the last entry of `X-Forwarded-For`. The entries before it are what the
/// client sent itself, and anybody can send anything.
fn last_forwarded(value: &str) -> Option<IpAddr> {
    value.rsplit(',').next()?.trim().parse::<IpAddr>().ok().map(|ip| ip.to_canonical())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Request {
    method: String,
    /// without the query
    path: String,
    /// what is after the `?`, as it came; empty without one
    query: String,
    /// `If-None-Match`, as it came
    if_none_match: Option<String>,
    auth: Option<String>,
    /// the `Host` header: the name the client opened the page under (RFC 9112 3.2: there is exactly one)
    host: String,
    /// `X-Forwarded-For`, the last line of it, as it came: believed only from the proxy (`WebConfig::proxy`)
    forwarded: Option<String>,
    body: Vec<u8>,
}

/// Read one request; the error is the status to answer.
fn read_request(r: &mut impl Read, deadline: Instant) -> Result<Request, u16> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEAD {
            return Err(431);
        }
        if Instant::now() > deadline {
            return Err(408);
        }
        match r.read(&mut chunk) {
            Ok(0) => return Err(400),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(408),
        }
    };
    if head_end > MAX_HEAD {
        return Err(431);
    }
    let head = std::str::from_utf8(&buf[..head_end]).map_err(|_| 400u16)?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let (method, target, version) = (first.next().unwrap_or(""), first.next().unwrap_or(""), first.next().unwrap_or(""));
    if first.next().is_some() || method.is_empty() || !method.bytes().all(|b| b.is_ascii_uppercase()) || !target.starts_with('/') || !version.starts_with("HTTP/1.") {
        return Err(400);
    }
    let (mut auth, mut forwarded, mut host, mut if_none_match, mut length) = (None, None, None, None, 0usize);
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(400u16)?;
        // a header's name has no space in or around it (RFC 9112, 5.1). One that has is refused, never read as the
        // header it looks like: a proxy that lets `X-Forwarded-For : ...` through would have its own line overruled
        if name.is_empty() || name.bytes().any(|b| b.is_ascii_whitespace() || b.is_ascii_control()) {
            return Err(400);
        }
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "authorization" => auth = Some(value.to_owned()),
            "x-forwarded-for" => forwarded = Some(value.to_owned()),
            "if-none-match" => if_none_match = Some(value.to_owned()),
            // a second one is as bad as none: two parties would each read their own
            "host" if host.replace(value.to_owned()).is_some() => return Err(400),
            "content-length" => length = value.parse().map_err(|_| 400u16)?,
            "transfer-encoding" => return Err(400),
            _ => {}
        }
    }
    if length > MAX_BODY {
        return Err(413);
    }
    // a request without a Host is not HTTP/1.1 (RFC 9112 3.2), and nothing could be said about its name
    let Some(host) = host else { return Err(400) };
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < length {
        if Instant::now() > deadline {
            return Err(408);
        }
        match r.read(&mut chunk) {
            Ok(0) => return Err(400),
            Ok(n) => body.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(408),
        }
    }
    body.truncate(length);
    let target = target.split('#').next().unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    Ok(Request { method: method.to_owned(), path: path.to_owned(), query: query.to_owned(), if_none_match, auth, host, forwarded, body })
}

fn reason(code: u16) -> &'static str {
    match code {
        200 => "OK",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        413 => "Content Too Large",
        409 => "Conflict",
        421 => "Misdirected Request",
        429 => "Too Many Requests",
        431 => "Request Header Fields Too Large",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Reply {
    status: u16,
    ctype: &'static str,
    body: Vec<u8>,
    /// `Cache-Control`
    cache: &'static str,
    /// whole header lines, without the line end
    extra: Vec<String>,
}

impl Reply {
    fn new(status: u16, ctype: &'static str, body: Vec<u8>) -> Reply {
        Reply { status, ctype, body, cache: "no-store", extra: Vec::new() }
    }

    fn text(status: u16, text: &str) -> Reply {
        Reply::new(status, "text/plain; charset=utf-8", format!("{status} {text}\n").into_bytes())
    }

    fn json(status: u16, body: String) -> Reply {
        Reply::new(status, "application/json", body.into_bytes())
    }

    fn cached(mut self, cache: &'static str) -> Reply {
        self.cache = cache;
        self
    }

    fn with_header(mut self, header: String) -> Reply {
        self.extra.push(header);
        self
    }

    fn bytes(&self) -> Vec<u8> {
        let mut head = format!("HTTP/1.1 {} {}\r\n", self.status, reason(self.status));
        // a 304 has no body, and says nothing about the one it stands for (RFC 9110 8.6, 15.4.5)
        if self.status != 304 {
            let _ = write!(head, "Content-Type: {}\r\nContent-Length: {}\r\n", self.ctype, self.body.len());
        }
        let _ = write!(head, "Connection: close\r\nCache-Control: {}\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: {CSP}\r\n", self.cache);
        for h in &self.extra {
            head.push_str(h);
            head.push_str("\r\n");
        }
        head.push_str("\r\n");
        let mut out = head.into_bytes();
        out.extend_from_slice(&self.body);
        out
    }
}

/// The reply until `deadline`: one write may wait the socket's write timeout, and the deadline is looked at after
/// every write, however little it took (#568), so a reader that takes a few bytes at a time ends at the deadline
/// plus one write timeout.
fn send(mut stream: TcpStream, reply: &Reply, deadline: Instant) {
    let bytes = reply.bytes();
    let mut rest = bytes.as_slice();
    while !rest.is_empty() {
        let piece = &rest[..rest.len().min(SEND_PIECE)];
        match stream.write(piece) {
            Ok(n) if n > 0 && Instant::now() <= deadline => rest = &rest[n..],
            Err(e) if e.kind() == io::ErrorKind::Interrupted && Instant::now() <= deadline => {}
            _ => {
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
        }
    }
    let _ = stream.flush();
    let _ = stream.shutdown(Shutdown::Write);
}

/// May the page be opened under `host` (a `Host` header: name or address, maybe with a port)? Any IP address, which
/// DNS rebinding cannot use (it needs a name to re-point); `localhost`; and the names the owner listed (`hosts`:
/// lower case, no trailing dot). #568
fn host_allowed(host: &str, hosts: &[String]) -> bool {
    let name = if let Some(inner) = host.strip_prefix('[') {
        // an IPv6 address, `[::1]` or `[::1]:16080`
        let Some((addr, port)) = inner.split_once(']') else { return false };
        return (port.is_empty() || port.strip_prefix(':').is_some_and(port_ok)) && addr.parse::<Ipv6Addr>().is_ok();
    } else if let Some((name, port)) = host.split_once(':') {
        if !port_ok(port) {
            return false;
        }
        name
    } else {
        host
    };
    let name = name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase();
    name.parse::<Ipv4Addr>().is_ok() || name == "localhost" || hosts.contains(&name)
}

/// Up to five digits; a port may also be empty (RFC 3986 3.2.3).
fn port_ok(port: &str) -> bool {
    port.len() <= 5 && port.bytes().all(|b| b.is_ascii_digit())
}

/// A JSON string, with `<`, `>`, `&` and the JavaScript line breaks escaped too: a name can never become markup.
pub(crate) fn q(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c.is_control() || matches!(c, '<' | '>' | '&' | '\u{2028}' | '\u{2029}') => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    let _ = write!(o, "\\u{u:04x}");
                }
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// A number or `null`.
fn opt<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(|| "null".to_owned(), |v| v.to_string())
}

fn phase_name(p: Phase) -> &'static str {
    match p {
        Phase::Lobby => "lobby",
        Phase::Loading => "loading",
        Phase::Countdown => "countdown",
        Phase::Racing => "racing",
        Phase::Finishing => "finishing",
    }
}

/// `/api/status`: the public status and whether the server has accounts (the page then asks for a name and a
/// password, else for the owner token).
fn public_status_json(s: &Snapshot, accounts: bool) -> String {
    let mut json = status_json(s);
    json.pop(); // the closing brace of the object
    format!(r#"{json},"accounts":{accounts}}}"#)
}

/// The public status: no addresses, no log.
pub fn status_json(s: &Snapshot) -> String {
    let sessions: Vec<String> = s
        .sessions
        .iter()
        .map(|x| {
            let members: Vec<String> = x
                .members
                .iter()
                .map(|m| {
                    let away = s.players.iter().any(|p| p.id == m.id && p.away);
                    format!(
                        r#"{{"id":{},"name":{},"car":{},"ready":{},"ping_ms":{},"owner":{},"away":{away},"slot":{},"loaded":{},"lap":{},"keys":{},"laps_done":{},"best_lap_ms":{},"finished_ms":{}}}"#,
                        m.id,
                        q(&m.name),
                        m.car,
                        m.ready,
                        m.ping_ms,
                        m.id == x.owner,
                        opt(m.slot),
                        m.loaded,
                        m.lap,
                        m.keys,
                        m.laps_done,
                        opt((m.best_lap_ms > 0).then_some(m.best_lap_ms)),
                        opt(m.finished_ms)
                    )
                })
                .collect();
            format!(
                r#"{{"id":{},"name":{},"locked":{},"track":{},"laps":{},"min_players":{},"phase":"{}","races":{},"record":{},"start_at_ms":{},"go_ms":{},"members":[{}]}}"#,
                x.id,
                q(&x.name),
                x.locked,
                x.track,
                x.laps,
                x.min_players,
                phase_name(x.phase),
                x.races,
                x.record,
                opt(x.start_at),
                opt(x.go_ms),
                members.join(",")
            )
        })
        .collect();
    format!(
        r#"{{"name":{},"version":{},"motd":{},"now_ms":{},"players":{},"max_players":{},"max_sessions":{},"load":{{"pkts_in":{},"pkts_out":{},"bytes_in":{},"bytes_out":{}}},"sessions":[{}],"daily":{}}}"#,
        q(&s.name),
        q(&s.version),
        q(&s.motd),
        s.now_ms,
        s.players.len(),
        s.max_clients,
        s.max_sessions,
        s.pkts_in,
        s.pkts_out,
        s.rate_in,
        s.rate_out,
        sessions.join(","),
        s.daily.as_ref().map_or_else(|| "null".to_owned(), daily_json)
    )
}

/// #578: the weekly challenge as the public sees it (a time blind Sunday hides is `null`).
fn daily_json(d: &DailyInfo) -> String {
    let rows = |rows: &[TableRow]| -> String {
        let rows: Vec<String> = rows.iter().map(|r| format!(r#"{{"place":{},"name":{},"ms":{},"official":{},"points":{},"tier":{}}}"#, r.place, q(&r.name), opt(r.ms), r.official, r.points, r.tier)).collect();
        rows.join(",")
    };
    let drivers: Vec<String> = d.on_track.iter().map(|r| format!(r#"{{"seat":{},"name":{},"laps_done":{},"laps":{},"best_ms":{}}}"#, r.seat, q(&r.name), r.laps_done, r.laps, opt(r.best_ms))).collect();
    format!(
        r#"{{"week":{},"track":{},"car":{},"weather":{},"attempts":{},"ends_in_ms":{},"blind":{},"members":{},"max_members":{},"queued":{},"players":{},"pinned":{},"on_track":[{}],"week_drivers":{},"week_top":[{}],"today_drivers":{},"today_top":[{}]}}"#,
        q(&d.week),
        d.track,
        d.car,
        q(d.weather.name()),
        d.per_day,
        d.ends_in_ms,
        d.blind,
        d.members,
        d.max_members,
        d.queued,
        d.players,
        d.pinned.as_ref().map_or_else(|| "null".to_owned(), |(name, at)| format!(r#"{{"name":{},"at_ms":{at}}}"#, q(name))),
        drivers.join(","),
        d.week_drivers,
        rows(&d.week_top),
        d.today_drivers,
        rows(&d.today_top)
    )
}

/// One connection; its address only for those who may see addresses.
fn player_json(p: &PlayerInfo, with_address: bool) -> String {
    let addr = if with_address { format!(r#""addr":{},"#, q(&p.addr.to_string())) } else { String::new() };
    format!(
        r#"{{"id":{},"name":{},{addr}"ping_ms":{},"session":{},"idle_ms":{},"away":{},"connected_ms":{},"resends":{},"files":{}}}"#,
        p.id,
        q(&p.name),
        p.ping_ms,
        opt(p.session),
        p.idle_ms,
        p.away,
        p.connected_ms,
        p.resends,
        files_json(p.files)
    )
}

/// #838: a connection's files against the pin: `null` (nothing to say), or `"none"`, `"unpinned"`, `"same"` and `{"tracks":N,"cars":M}`.
fn files_json(f: PlayerFiles) -> String {
    match f {
        PlayerFiles::Unknown => "null".to_owned(),
        PlayerFiles::NoReport => r#""none""#.to_owned(),
        PlayerFiles::NotPinned => r#""unpinned""#.to_owned(),
        PlayerFiles::Same => r#""same""#.to_owned(),
        PlayerFiles::Differs { tracks, cars } => format!(r#"{{"tracks":{tracks},"cars":{cars}}}"#),
    }
}

fn counters_json(c: &Counters) -> String {
    format!(
        r#"{{"datagrams_in":{},"datagrams_out":{},"bytes_in":{},"bytes_out":{},"bad_datagrams":{},"refused":{},"connects":{},"disconnects":{},"timeouts":{},"resends":{},"sessions_created":{},"races_started":{},"races_finished":{},"states_relayed":{},"limited":{},"flooders":{},"rebinds":{},"rejoins":{},"queries":{}}}"#,
        c.datagrams_in, c.datagrams_out, c.bytes_in, c.bytes_out, c.bad_datagrams, c.refused, c.connects, c.disconnects, c.timeouts, c.resends, c.sessions_created, c.races_started, c.races_finished, c.states_relayed, c.limited, c.flooders, c.rebinds, c.rejoins, c.queries
    )
}

/// Who the answer is for: the name, the role (`owner` for the owner token), whether the password must be changed.
fn me_json(caller: &Caller) -> String {
    format!(r#"{{"name":{},"role":{},"change":{}}}"#, q(caller.name()), q(caller.role_word()), matches!(caller, Caller::Account { change: true, .. }))
}

/// The status and what a moderator, an admin and the owner see: every connection with its address, the bans, the
/// counters, the log.
fn admin_json(s: &Snapshot, log: &[LogLine], caller: &Caller) -> String {
    let players: Vec<String> = s.players.iter().map(|p| player_json(p, true)).collect();
    let banned: Vec<String> = s.banned.iter().map(|ip| q(&ip.to_string())).collect();
    format!(
        r#"{{"status":{},"players":[{}],"banned":[{}],"counters":{},"log":[{}],"me":{}}}"#,
        status_json(s),
        players.join(","),
        banned.join(","),
        counters_json(&s.counters),
        log_json(log.iter()),
        me_json(caller)
    )
}

/// Log lines as JSON objects, comma-separated.
fn log_json<'a>(lines: impl Iterator<Item = &'a LogLine>) -> String {
    let lines: Vec<String> = lines.map(|l| format!(r#"{{"ms":{},"warn":{},"text":{}}}"#, l.ms, l.warn, q(&l.text))).collect();
    lines.join(",")
}

/// What a viewer sees: the status, who is connected, the counters and the log lines flagged for viewers (#567: a line
/// may hold an address unless its call site said it does not). No address and no ban: the keys are not there. This
/// function itself leaves out an unflagged line, whatever it is passed.
fn viewer_json(s: &Snapshot, log: &[LogLine], caller: &Caller) -> String {
    let players: Vec<String> = s.players.iter().map(|p| player_json(p, false)).collect();
    format!(
        r#"{{"status":{},"players":[{}],"counters":{},"log":[{}],"me":{}}}"#,
        status_json(s),
        players.join(","),
        counters_json(&s.counters),
        log_json(log.iter().filter(|l| l.viewer)),
        me_json(caller)
    )
}

/// The race archive, as `/api/races` gives it.
pub fn races_json(list: &[archive::Entry]) -> String {
    let rows: Vec<String> = list
        .iter()
        .map(|e| {
            let players: Vec<String> = e.info.cars.iter().map(|(name, car, _)| format!(r#"{{"name":{},"car":{car}}}"#, q(name))).collect();
            format!(
                r#"{{"file":{},"bytes":{},"time":{},"race":{},"track":{},"laps":{},"name":{},"players":[{}]}}"#,
                q(&e.file),
                e.bytes,
                e.secs,
                e.info.race,
                e.info.track,
                e.info.laps,
                q(&e.info.name),
                players.join(",")
            )
        })
        .collect();
    format!("[{}]", rows.join(","))
}

/// What `/api/records` is asked for (#816).
#[derive(Debug, Clone, PartialEq, Eq)]
struct RecordsQuery {
    kind: Kind,
    /// `None` = every track
    track: Option<u8>,
    /// empty = every car
    cars: Vec<u8>,
    /// `None` = as many as `RecordsTop`
    top: Option<usize>,
}

impl RecordsQuery {
    /// `kind=lap|race&laps=N&track=N&car=1,13&top=N`: all optional (`kind` is `lap`), but `laps` goes with
    /// `kind=race` and only with it. Nothing but those words, digits and commas (also as `%2C`, which PHP's
    /// `http_build_query` writes) is taken. The error is the 400's text and repeats nothing of the request.
    fn parse(query: &str) -> Result<RecordsQuery, &'static str> {
        /// A whole number of `1..=max`, digits only.
        fn number(s: &str, max: usize) -> Option<usize> {
            s.bytes().all(|b| b.is_ascii_digit()).then(|| s.parse().ok()).flatten().filter(|n| (1..=max).contains(n))
        }
        fn once<T>(slot: &mut Option<T>, value: T) -> Result<(), &'static str> {
            slot.replace(value).map_or(Ok(()), |_| Err("a parameter is given twice"))
        }
        let (mut race, mut laps, mut track, mut cars, mut top) = (None, None, None, None, None);
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            const UNKNOWN: &str = "unknown parameter; the parameters are kind, laps, track, car and top";
            let (key, value) = pair.split_once('=').ok_or(UNKNOWN)?;
            match key {
                "kind" => once(&mut race, match value {
                    "lap" => false,
                    "race" => true,
                    _ => return Err("kind: lap or race"),
                })?,
                "laps" => once(&mut laps, number(value, 255).ok_or("laps: a number from 1 to 255")? as u8)?,
                "track" => once(&mut track, number(value, usize::from(TRACK_MAX)).ok_or("track: a number from 1 to 8")? as u8)?,
                "car" => {
                    let list = value.replace("%2C", ",").replace("%2c", ",");
                    let mut list: Vec<u8> = list.split(',').map(|c| number(c, usize::from(CAR_MAX)).map(|c| c as u8)).collect::<Option<_>>().ok_or("car: numbers from 1 to 14, with commas between")?;
                    list.sort_unstable();
                    list.dedup();
                    once(&mut cars, list)?;
                }
                "top" => once(&mut top, number(value, TOP_MAX).ok_or("top: a number from 1 to 100")?)?,
                _ => return Err(UNKNOWN),
            }
        }
        let kind = match (race.unwrap_or(false), laps) {
            (true, Some(laps)) => Kind::Race(laps),
            (true, None) => return Err("kind=race needs laps"),
            (false, None) => Kind::Lap,
            (false, Some(_)) => return Err("laps goes with kind=race only"),
        };
        Ok(RecordsQuery { kind, track, cars: cars.unwrap_or_default(), top })
    }
}

/// Whether an `If-None-Match` names the entity tag `tag` (with its quotes): one of a list, weak or not (a proxy that
/// compresses makes it weak), or `*` (RFC 9110 13.1.2).
fn names_tag(given: &str, tag: &str) -> bool {
    given.split(',').map(str::trim).any(|t| t == "*" || t.strip_prefix("W/").unwrap_or(t) == tag)
}

/// `/api/records`: a table for the track asked, or for every track, each the fastest first; `top` = `RecordsTop`.
fn records_json(board: &Board, query: &RecordsQuery, top: usize) -> String {
    let n = query.top.map_or(top, |n| n.min(top));
    let (first, last) = query.track.map_or((1, TRACK_MAX), |t| (t, t));
    let tables: Vec<String> = (first..=last)
        .map(|track| {
            let rows: Vec<String> = board
                .top(query.kind, track, &query.cars, n)
                .iter()
                .enumerate()
                .map(|(i, r)| format!(r#"{{"rank":{},"name":{},"car":{},"ms":{},"laps":{},"wet":{},"source":"{}","at":{}}}"#, i + 1, q(&r.name), r.car, r.ms, r.laps, r.wet, r.src.word(), r.at_ms / 1000))
                .collect();
            format!(r#"{{"track":{track},"rows":[{}]}}"#, rows.join(","))
        })
        .collect();
    format!(r#"{{"api":{RECORDS_API},"updated":{},"tables":[{}]}}"#, board.newest_ms() / 1000, tables.join(","))
}

/// `/api/records/meta`: the tracks and cars by number and name, the lap counts that have a race, and `RecordsTop`.
fn records_meta_json(board: &Board, top: usize) -> String {
    let named = |key: &str, names: &[&str]| names.iter().enumerate().map(|(i, n)| format!(r#"{{"{key}":{},"name":{}}}"#, i + 1, q(n))).collect::<Vec<_>>().join(",");
    let laps: Vec<String> = board.lap_counts().iter().map(u8::to_string).collect();
    format!(
        r#"{{"api":{RECORDS_API},"updated":{},"top":{top},"tracks":[{}],"cars":[{}],"laps":[{}]}}"#,
        board.newest_ms() / 1000,
        named("track", &TRACK_NAMES),
        named("car", &CAR_NAMES),
        laps.join(",")
    )
}

fn answer_json(ok: bool, text: &str) -> String {
    format!(r#"{{"ok":{ok},"text":{}}}"#, q(text))
}

/// #634: a save of the settings that changed nothing, and why: each mistake with its key (empty = of the whole).
fn settings_refused(errors: &[(String, String)]) -> String {
    let list: Vec<String> = errors.iter().map(|(k, t)| format!(r#"{{"key":{},"text":{}}}"#, q(k), q(t))).collect();
    let text = match errors {
        [(k, t)] if k.is_empty() => t.clone(),
        [(k, t)] => format!("{k}: {t}"),
        _ => format!("{} mistakes, nothing saved", errors.len()),
    };
    format!(r#"{{"ok":false,"text":{},"errors":[{}]}}"#, q(&text), list.join(","))
}

/// The body of a 403: why, and whether it is because the password must be changed first (then the page asks for
/// a new one).
fn refused_json(text: &str, change: bool) -> String {
    format!(r#"{{"ok":false,"text":{},"change":{change}}}"#, q(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A request as it is, every header in it
    fn req_exact(raw: &str) -> Result<Request, u16> {
        read_request(&mut Cursor::new(raw.as_bytes().to_vec()), Instant::now() + DEADLINE)
    }

    /// A request with a `Host` line put in after the first line, unless it has one: the tests below are about
    /// the rest
    fn req(raw: &str) -> Result<Request, u16> {
        if raw.to_ascii_lowercase().contains("\r\nhost:") {
            return req_exact(raw);
        }
        let (first, rest) = raw.split_once("\r\n").unwrap_or((raw, ""));
        req_exact(&format!("{first}\r\nHost: a\r\n{rest}"))
    }

    #[test]
    fn requests_are_read_and_bounded() {
        let r = req("GET /api/status?x=1 HTTP/1.1\r\nHost: a\r\n\r\n").unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str(), r.auth, r.body.len()), ("GET", "/api/status", None, 0));
        let r = req("POST /api/admin HTTP/1.1\r\nauthorization: Bearer abc\r\nContent-Length: 6\r\n\r\nkick 3xyz").unwrap();
        assert_eq!((r.auth.as_deref(), r.body.as_slice()), (Some("Bearer abc"), &b"kick 3"[..]));
        assert_eq!(req("garbage\r\n\r\n"), Err(400));
        assert_eq!(req("GET / HTTP/1.1\r\nno colon\r\n\r\n"), Err(400));
        // a header name with a space in or around it is no header, whatever it looks like
        for bad in ["X-Forwarded-For : 6.6.6.6", " X-Forwarded-For: 6.6.6.6", "Authorization\t: Bearer abc", "X Forwarded For: 6.6.6.6", ": 6.6.6.6"] {
            assert_eq!(req(&format!("GET / HTTP/1.1\r\nX-Forwarded-For: 1.1.1.1\r\n{bad}\r\n\r\n")), Err(400), "{bad:?}");
        }
        assert_eq!(req("GET nopath HTTP/1.1\r\n\r\n"), Err(400));
        assert_eq!(req("get / HTTP/1.1\r\n\r\n"), Err(400));
        assert_eq!(req("GET / HTTP/1.1\r\n"), Err(400), "the head never ends");
        assert_eq!(req(&format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(MAX_HEAD))), Err(431));
        assert_eq!(req(&format!("POST /api/admin HTTP/1.1\r\nContent-Length: {}\r\n\r\n", MAX_BODY + 1)), Err(413));
        assert_eq!(req("POST /api/admin HTTP/1.1\r\nContent-Length: 10\r\n\r\nshort"), Err(400));
        assert_eq!(req("POST /api/admin HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"), Err(400));
        assert_eq!(req("GET / HTTP/1.1\r\nContent-Length: x\r\n\r\n"), Err(400));
        assert_eq!(req("GET /\u{e9} HTTP/1.1\r\n\r\n").map(|r| r.path), Ok("/\u{e9}".into()));
        let mut bad = b"GET / HTTP/1.1\r\nX: ".to_vec();
        bad.extend_from_slice(&[0xff, 0xfe, b'\r', b'\n', b'\r', b'\n']);
        assert_eq!(read_request(&mut Cursor::new(bad), Instant::now() + DEADLINE), Err(400));
    }

    #[test]
    fn the_query_and_if_none_match_are_kept_apart() {
        let r = req("GET /api/records?track=8&car=1%2C13#x HTTP/1.1\r\nif-none-match: \"a\"\r\n\r\n").unwrap();
        assert_eq!((r.path.as_str(), r.query.as_str(), r.if_none_match.as_deref()), ("/api/records", "track=8&car=1%2C13", Some("\"a\"")));
        let r = req("GET /api/records HTTP/1.1\r\n\r\n").unwrap();
        assert_eq!((r.query.as_str(), r.if_none_match), ("", None));
    }

    #[test]
    fn a_leaderboard_query_takes_only_what_it_knows() {
        let all = RecordsQuery { kind: Kind::Lap, track: None, cars: Vec::new(), top: None };
        assert_eq!(RecordsQuery::parse(""), Ok(all.clone()));
        assert_eq!(RecordsQuery::parse("kind=lap&"), Ok(all));
        let want = RecordsQuery { kind: Kind::Race(25), track: Some(8), cars: vec![1, 13], top: Some(100) };
        for ok in ["kind=race&laps=25&track=8&car=13,1,13&top=100", "top=100&car=1%2C13&track=8&laps=25&kind=race", "kind=race&laps=25&track=8&car=1%2c13&top=100"] {
            assert_eq!(RecordsQuery::parse(ok), Ok(want.clone()), "{ok}");
        }
        for bad in [
            "kind=best", "kind=race", "laps=3", "kind=lap&laps=3", "kind=race&laps=0", "kind=race&laps=256", "kind=race&laps=x", "kind=race&laps=+3", "kind=race&laps=", "track=0", "track=9", "track=1,2", "car=", "car=15", "car=1,", "car=1;2", "car=1%202", "top=0", "top=101", "top=-1",
            "track=1&track=1", "cars=1", "Track=1", "track", "x=<script>",
        ] {
            let e = RecordsQuery::parse(bad).expect_err(bad);
            assert!(!e.contains('<'), "{bad}: {e}");
        }
    }

    #[test]
    fn a_tag_is_named_in_a_list_weak_or_not() {
        for yes in ["\"a-1\"", "W/\"a-1\"", "\"b\", \"a-1\"", "*"] {
            assert!(names_tag(yes, "\"a-1\""), "{yes}");
        }
        for no in ["", "a-1", "\"a-2\"", "\"a-1", "w/\"a-1\""] {
            assert!(!names_tag(no, "\"a-1\""), "{no}");
        }
    }

    #[test]
    fn the_leaderboard_is_escaped_json_cut_at_records_top() {
        let (board, bad) = Board::parse(
            "2026-11-18T10:00:00Z room 8 13 5 180000 35000 dry n:a <b>\n2026-11-18T11:00:00Z weekly 8 1 0 0 34000 wet n:b B\n2026-11-17T09:00:00Z room 2 4 3 120000 39000 dry n:a <b>",
        );
        assert_eq!(bad, 0);
        let ask = |query: &str, top| records_json(&board, &RecordsQuery::parse(query).unwrap(), top);
        let at = |s: &str| crate::daily::store::parse_stamp(s).unwrap() / 1000;
        let (ten, eleven) = (at("2026-11-18T10:00:00Z"), at("2026-11-18T11:00:00Z"));
        assert_eq!(
            ask("track=8", 10),
            format!(r#"{{"api":1,"updated":{eleven},"tables":[{{"track":8,"rows":[{{"rank":1,"name":"B","car":1,"ms":34000,"laps":0,"wet":true,"source":"weekly","at":{eleven}}},{{"rank":2,"name":"\u003cb\u003e","car":13,"ms":35000,"laps":5,"wet":false,"source":"room","at":{ten}}}]}}]}}"#)
        );
        // `top` asks for fewer, never for more than `RecordsTop`
        for (query, top, rows) in [("track=8&top=1", 10, 1), ("track=8&top=100", 1, 1), ("track=8", 1, 1), ("track=8&top=100", 10, 2)] {
            assert_eq!(ask(query, top).matches("\"rank\"").count(), rows, "{query} {top}");
        }
        // every track has its table, empty or not
        let every = ask("kind=race&laps=3", 10);
        assert_eq!(every.matches("\"track\"").count(), usize::from(TRACK_MAX), "{every}");
        assert!(every.contains(r#"{"track":1,"rows":[]},{"track":2,"rows":[{"rank":1,"name":"\u003cb\u003e","car":4,"ms":120000,"laps":3,"#), "{every}");
        assert!(ask("track=8&car=4,5", 10).ends_with(r#""tables":[{"track":8,"rows":[]}]}"#));
        let meta = records_meta_json(&board, 25);
        assert!(meta.starts_with(&format!(r#"{{"api":1,"updated":{eleven},"top":25,"tracks":[{{"track":1,"name":"RedRock"}},"#)), "{meta}");
        assert!(meta.contains(r#"{"track":8,"name":"Goldbridge"}],"cars":[{"car":1,"name":"Kobra X3"},"#) && meta.ends_with(r#"{"car":14,"name":"SuperBee"}],"laps":[3,5]}"#), "{meta}");
        assert_eq!(records_meta_json(&Board::default(), 10).split_once(r#""updated":"#).map(|(_, r)| &r[..2]), Some("0,"));
    }

    #[test]
    fn a_304_has_no_body_and_no_length() {
        let r = String::from_utf8(Reply::new(304, "application/json", Vec::new()).cached(RECORDS_CACHE).with_header("ETag: \"x\"".into()).bytes()).unwrap();
        assert!(r.starts_with("HTTP/1.1 304 Not Modified\r\nConnection: close\r\nCache-Control: public, max-age=60\r\n") && r.ends_with("ETag: \"x\"\r\n\r\n"), "{r}");
        assert!(!r.contains("Content-Length") && !r.contains("Content-Type:") && !r.contains("no-store"), "{r}");
    }

    #[test]
    fn a_request_has_one_host() {
        assert_eq!(req_exact("GET / HTTP/1.1\r\nHost: Example.org:16080\r\n\r\n").map(|r| r.host), Ok("Example.org:16080".into()));
        assert_eq!(req_exact("GET / HTTP/1.1\r\nhost:  a \r\n\r\n").map(|r| r.host), Ok("a".into()));
        // none (RFC 9112 3.2) or two is 400
        assert_eq!(req_exact("GET / HTTP/1.1\r\nAccept: */*\r\n\r\n"), Err(400));
        assert_eq!(req_exact("GET / HTTP/1.1\r\n\r\n"), Err(400));
        assert_eq!(req_exact("GET / HTTP/1.1\r\nHost: a\r\nHOST: b\r\n\r\n"), Err(400));
    }

    #[test]
    fn the_page_answers_to_addresses_localhost_and_the_names_of_the_owner() {
        let names = ["status.example.org".to_owned()];
        for ok in ["127.0.0.1", "127.0.0.1:16080", "203.0.113.9", "[::1]", "[::1]:16080", "[2001:db8::7]:1", "localhost", "LOCALHOST:16080", "localhost.", "Status.Example.org", "status.example.org.:443", "status.example.org:"] {
            assert!(host_allowed(ok, &names), "{ok}");
        }
        for bad in ["", "evil.example", "evil.example:16080", "status.example.org.evil.example", "xstatus.example.org", "localhost.evil.example", "127.0.0.1.evil.example", "[::1", "[::1]x", "[::1]:x", "[evil]", "::1", "1.2.3", "300.1.1.1", "127.0.0.1:999999", "127.0.0.1:1:2", "status.example.org:port", " status.example.org"] {
            assert!(!host_allowed(bad, &names), "{bad:?}");
        }
        // without names, only addresses and localhost
        assert!(!host_allowed("status.example.org", &[]) && host_allowed("localhost", &[]));
    }

    #[test]
    fn a_trickling_reader_is_cut_at_the_deadline() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        // a reader that takes 1 KB every 20 ms: a reply this big would take minutes
        let reader = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let (mut got, mut buf) = (0usize, [0u8; 1024]);
            while let Ok(n @ 1..) = s.read(&mut buf) {
                got += n;
                std::thread::sleep(Duration::from_millis(20));
            }
            got
        });
        let stream = TcpStream::connect(addr).unwrap();
        stream.set_write_timeout(Some(Duration::from_millis(200))).unwrap();
        let reply = Reply::new(200, "application/octet-stream", vec![7u8; 32 << 20]);
        let t0 = Instant::now();
        send(stream, &reply, t0 + Duration::from_millis(300));
        let took = t0.elapsed();
        let got = reader.join().unwrap();
        assert!(took < Duration::from_secs(2), "send held on for {took:?}");
        assert!(got < reply.bytes().len(), "the reader got all of it");
    }

    #[test]
    fn a_reply_goes_out_whole_to_a_reader_in_time() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let reader = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            s.read_to_end(&mut got).unwrap();
            got
        });
        let reply = Reply::new(200, "application/octet-stream", (0..200_000u32).map(|i| i as u8).collect());
        send(TcpStream::connect(addr).unwrap(), &reply, Instant::now() + Duration::from_secs(10));
        assert_eq!(reader.join().unwrap(), reply.bytes());
    }

    #[test]
    fn json_strings_cannot_become_markup() {
        let (lt, gt) = ("\\u003c", "\\u003e");
        assert_eq!(q("<script>alert(\"x\")</script>"), format!("\"{lt}script{gt}alert(\\\"x\\\"){lt}/script{gt}\""));
        assert_eq!(q("a&b\\c\n\u{1}\u{2028}"), "\"a\\u0026b\\\\c\\n\\u0001\\u2028\"");
        assert_eq!(q("Åsa 🏎"), "\"Åsa 🏎\"");
    }

    #[test]
    fn tokens_have_their_form() {
        assert_eq!(token_problem("0123456789abcdef"), None);
        assert!(token_problem("short").is_some());
        assert!(token_problem("0123456789 abcdef").is_some());
        assert!(token_problem(&"x".repeat(MAX_TOKEN_CHARS + 1)).is_some());
        // the form of a sign-in key is not a token's: the two are told apart by how they start
        assert!(token_problem("mhs_0123456789abcdef").unwrap().contains("mhs_"));
        assert_eq!(token_problem("MHS_0123456789abcdef"), None);
    }

    #[test]
    fn the_bearer_is_what_follows_the_word() {
        let with = |auth: &str| req(&format!("GET /api/admin HTTP/1.1\r\nAuthorization: {auth}\r\n\r\n")).unwrap();
        assert_eq!(bearer(&with("Bearer abc")), Some("abc"));
        assert_eq!(bearer(&with("Bearer   abc  ")), Some("abc"));
        // nothing after the word, another scheme, another case: nothing to check
        for none in ["Bearer", "Bearer ", "Bearer    ", "Basic abc", "Login", "bearer abc", "abc"] {
            assert_eq!(bearer(&with(none)), None, "{none:?}");
        }
        assert_eq!(bearer(&req("GET /api/admin HTTP/1.1\r\n\r\n").unwrap()), None);
    }

    #[test]
    fn the_proxy_s_last_word_is_the_client() {
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert_eq!(last_forwarded("203.0.113.9"), Some(ip("203.0.113.9")));
        // what the client sent itself comes first and is not believed
        assert_eq!(last_forwarded("127.0.0.1, 10.0.0.1,  203.0.113.9 "), Some(ip("203.0.113.9")));
        assert_eq!(last_forwarded("2001:db8::7"), Some(ip("2001:db8::7")));
        assert_eq!(last_forwarded("::ffff:203.0.113.9"), Some(ip("203.0.113.9")));
        for bad in ["", "unknown", "203.0.113.9:1234", "203.0.113.9,", "203.0.113.9, evil"] {
            assert_eq!(last_forwarded(bad), None, "{bad:?}");
        }
        // the last line of several is the one the proxy wrote
        let r = req("GET / HTTP/1.1\r\nX-Forwarded-For: 1.1.1.1\r\nx-forwarded-for: 2.2.2.2, 3.3.3.3\r\n\r\n").unwrap();
        assert_eq!(r.forwarded.as_deref().and_then(last_forwarded), Some(ip("3.3.3.3")));
        assert_eq!(req("GET / HTTP/1.1\r\n\r\n").unwrap().forwarded, None);
    }

    fn snapshot() -> Snapshot {
        let player = PlayerInfo { id: 7, name: "Ann".into(), addr: "203.0.113.9:40000".parse().unwrap(), ping_ms: 30, session: None, idle_ms: 5, away: false, connected_ms: 1000, resends: 2, files: PlayerFiles::Differs { tracks: 3, cars: 1 } };
        Snapshot { name: "S".into(), players: vec![player], banned: vec!["198.51.100.4".parse().unwrap()], ..Snapshot::default() }
    }

    #[test]
    fn a_viewer_gets_no_address_no_ban_and_only_the_viewers_log() {
        let s = snapshot();
        let viewer = Caller::Account { name: "vera".into(), role: Role::Viewer, change: false };
        let log = [
            LogLine { ms: 3, verbose: false, warn: true, viewer: false, text: "web: a wrong admin token from 192.0.2.1".into() },
            LogLine { ms: 4, verbose: false, warn: false, viewer: true, text: "session 1: race 1 results: Ann".into() },
        ];
        let v = viewer_json(&s, &log, &viewer);
        assert!(v.contains(r#""log":[{"ms":4,"warn":false,"text":"session 1: race 1 results: Ann"}]"#), "{v}");
        assert!(v.starts_with(r#"{"status":{"name":"S","#) && v.ends_with(r#","me":{"name":"vera","role":"viewer","change":false}}"#), "{v}");
        assert!(v.contains(r#""players":[{"id":7,"name":"Ann","ping_ms":30,"session":null,"idle_ms":5,"away":false,"connected_ms":1000,"resends":2,"files":{"tracks":3,"cars":1}}]"#), "{v}");
        assert!(v.contains(r#""counters":{"datagrams_in":0,"#), "{v}");
        for never in ["203.0.113.9", "198.51.100.4", "192.0.2.1", "\"addr\"", "\"banned\""] {
            assert!(!v.contains(never), "{never} in {v}");
        }
        // the others get all of it, and who they are at the end
        let a = admin_json(&s, &log[..1], &Caller::Owner);
        assert!(a.starts_with(r#"{"status":{"name":"S","#) && a.ends_with(r#""me":{"name":"owner","role":"owner","change":false}}"#), "{a}");
        assert!(a.contains(r#"{"id":7,"name":"Ann","addr":"203.0.113.9:40000","ping_ms":30,"#) && a.contains(r#""banned":["198.51.100.4"]"#) && a.contains(r#""log":[{"ms":3,"warn":true,"text":"web: a wrong admin token from 192.0.2.1"}]"#), "{a}");
        let flagged = Caller::Account { name: "new".into(), role: Role::Admin, change: true };
        assert_eq!(me_json(&flagged), r#"{"name":"new","role":"admin","change":true}"#);
        assert_eq!(refused_json("no <b>", true), r#"{"ok":false,"text":"no \u003cb\u003e","change":true}"#);
    }

    #[test]
    fn replies_carry_the_security_headers() {
        let r = String::from_utf8(Reply::text(404, "Not Found").with_header("WWW-Authenticate: Bearer".into()).bytes()).unwrap();
        assert!(r.starts_with("HTTP/1.1 404 Not Found\r\n"), "{r}");
        for h in ["Connection: close", "Cache-Control: no-store", "X-Content-Type-Options: nosniff", "Content-Security-Policy: default-src 'none'", "WWW-Authenticate: Bearer", "Content-Length: 14\r\n"] {
            assert!(r.contains(h), "{h} in {r}");
        }
        assert!(r.ends_with("\r\n\r\n404 Not Found\n"));
        // a recording goes as it is, every byte, with the same headers
        let body: Vec<u8> = (0..=255).collect();
        let r = Reply::new(200, "application/octet-stream", body.clone()).with_header("Content-Disposition: attachment; filename=\"x.MHNT\"".into()).bytes();
        let head = String::from_utf8_lossy(&r[..r.len() - body.len()]).into_owned();
        assert!(r.ends_with(&body) && head.ends_with("\r\n\r\n"), "{head}");
        for h in ["Content-Length: 256\r\n", "Content-Type: application/octet-stream", "X-Content-Type-Options: nosniff", "Content-Disposition: attachment; filename=\"x.MHNT\""] {
            assert!(head.contains(h), "{h} in {head}");
        }
    }

    #[test]
    fn the_archive_list_is_escaped_json() {
        use crate::tape::Info;
        let e = archive::Entry { file: "20261117-082348-x.MHNT".into(), bytes: 1234, secs: 5, info: Info { race: 2, track: 8, laps: 5, weather: crate::weather::Weather::Dry, name: "<b>".into(), cars: vec![("Ann \"A\"".into(), 4, 9)] } };
        assert_eq!(races_json(&[]), "[]");
        assert_eq!(
            races_json(&[e]),
            r#"[{"file":"20261117-082348-x.MHNT","bytes":1234,"time":5,"race":2,"track":8,"laps":5,"name":"\u003cb\u003e","players":[{"name":"Ann \"A\"","car":4}]}]"#
        );
    }

    /// The page builds its DOM from text only.
    #[test]
    fn the_page_has_no_html_sinks() {
        for sink in ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "new Function"] {
            assert!(!APP_JS.contains(sink), "app.js uses {sink}");
        }
        assert!(!INDEX_HTML.contains("<script>") && !INDEX_HTML.contains("style="), "nothing inline: the CSP forbids it");
        for sink in ["setAttribute(\"on", "javascript:", "srcdoc"] {
            assert!(!APP_JS.contains(sink), "app.js uses {sink}");
        }
        // an inline event handler (` onclick=`) in the markup would be refused by the CSP too
        let html = INDEX_HTML.to_ascii_lowercase();
        assert!(!html.match_indices(" on").any(|(i, _)| html[i + 3..].chars().take_while(char::is_ascii_lowercase).count() > 0 && html[i + 3..].trim_start_matches(|c: char| c.is_ascii_lowercase()).starts_with('=')), "an inline event handler");
    }

    /// The page names every track and car the protocol has: a new slot needs a name in app.js.
    #[test]
    fn the_page_knows_every_track_and_car() {
        let between = |a: &str, b: &str| {
            let i = APP_JS.find(a).expect(a) + a.len();
            let j = APP_JS.find(b).expect(b);
            APP_JS[i..j].matches('"').count() / 2
        };
        assert_eq!(between("// TRACKS-BEGIN", "// TRACKS-END"), usize::from(crate::proto::TRACK_MAX), "tracks in app.js");
        assert_eq!(between("// CARS-BEGIN", "// CARS-END"), usize::from(crate::proto::CAR_MAX), "cars in app.js");
        // #816: and the leaderboard's meta gives the same names
        for name in TRACK_NAMES.iter().chain(&CAR_NAMES) {
            assert!(APP_JS.contains(&format!("\"{name}\"")), "{name} is not in app.js");
        }
        // #578: the tier names of the weekly tables
        let i = APP_JS.find("const TIERS = [").expect("TIERS") + 15;
        let tiers = &APP_JS[i..i + APP_JS[i..].find(']').unwrap()];
        assert_eq!(tiers.matches('"').count() / 2, usize::from(crate::proto::TIERS), "tiers in app.js");
    }
}
