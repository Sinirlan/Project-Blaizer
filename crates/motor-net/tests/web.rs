//! The server's web interface (#414) against a real server on loopback: the public status, the admin token, the
//! admin commands, the limits, and a player whose name is markup; the accounts (#566): signing in and out, what
//! each role may see and do, the limits on wrong passwords, and what is believed from a reverse proxy.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use motor_net::client::{Client, Identity};
use motor_net::config::{LogLevel, Settings};
use motor_net::proto::ClientMsg;
use motor_net::records::Board;
use motor_net::server::{spawn, Admin, LiveConfig, ServerConfig, ServerHandle};
use motor_net::transport::LinkOptions;
use motor_net::users::{Account, Cost, Hasher, Role, Users};
use motor_net::web::{SettingsFile, WebConfig};

const TOKEN: &str = "test-token-0123456789";

/// A server with its web interface, both on loopback.
fn server(token: &str) -> (ServerHandle, SocketAddr) {
    server_with(token, None)
}

fn server_with(token: &str, record_dir: Option<PathBuf>) -> (ServerHandle, SocketAddr) {
    server_named(token, record_dir, &[])
}

/// The same, and the page may also be opened under `hosts` (`WebHosts`).
fn server_named(token: &str, record_dir: Option<PathBuf>, hosts: &[&str]) -> (ServerHandle, SocketAddr) {
    let cfg = ServerConfig { name: "Web <test> server".into(), motd: "hi & welcome".into(), seed: Some(7), record_dir: record_dir.clone(), ..ServerConfig::default() };
    let mut server = spawn("127.0.0.1:0".parse().unwrap(), cfg, |_| {}).unwrap();
    let web = server.serve_web(WebConfig { bind: "127.0.0.1:0".parse().unwrap(), token: token.into(), log: LogLevel::Verbose, record_dir, users: None, cost: Cost::TEST, proxy: None, hosts: hosts.iter().map(|h| h.to_string()).collect(), dev: false, settings: None }, |_| {}).unwrap();
    (server, web)
}

/// Poll `c` until `done` or two seconds.
fn pump(c: &mut Client, t0: Instant, mut done: impl FnMut(&Client) -> bool) {
    while !done(c) {
        assert!(t0.elapsed() < Duration::from_secs(2), "timed out");
        c.poll(t0.elapsed().as_millis() as u64);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A player who has made a room.
fn player(server: &ServerHandle, name: &str, room: &str) -> Client {
    let t0 = Instant::now();
    let mut c = Client::connect(server.addr(), Identity::new(name, [200, 40, 40]), LinkOptions::default()).unwrap();
    pump(&mut c, t0, Client::is_connected);
    c.send(ClientMsg::CreateSession { name: room.into(), password: String::new(), track: 2, laps: 3, min_players: 2, car: 4, strict: false, extra_cars: true, weather: motor_net::proto::WeatherPick::Dry });
    pump(&mut c, t0, |c| c.room().is_some());
    // the handle's snapshot is at most 100 ms old
    wait_for(server, |s| s.sessions.iter().any(|x| x.name == room));
    c
}

fn wait_for(server: &ServerHandle, mut ok: impl FnMut(&motor_net::server::Snapshot) -> bool) {
    let t0 = Instant::now();
    while !ok(&server.snapshot()) {
        assert!(t0.elapsed() < Duration::from_secs(2), "the snapshot never got there");
        std::thread::sleep(Duration::from_millis(10));
    }
}

struct Answer {
    status: u16,
    head: String,
    body: String,
}

/// One raw request: the status, the head and the body's bytes.
fn raw_bytes(web: SocketAddr, request: &[u8]) -> (u16, String, Vec<u8>) {
    let mut s = TcpStream::connect(web).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    s.write_all(request).unwrap();
    let mut got = Vec::new();
    s.read_to_end(&mut got).unwrap();
    let end = got.windows(4).position(|w| w == b"\r\n\r\n").expect("a head");
    let head = String::from_utf8(got[..end].to_vec()).unwrap();
    let status = head[9..12].parse().unwrap();
    (status, head, got[end + 4..].to_vec())
}

/// One raw request.
fn raw(web: SocketAddr, request: &[u8]) -> Answer {
    let (status, head, body) = raw_bytes(web, request);
    Answer { status, head, body: String::from_utf8(body).unwrap() }
}

fn request(web: SocketAddr, method: &str, path: &str, token: Option<&str>, body: &str) -> Answer {
    let auth = token.map(|t| format!("Authorization: Bearer {t}\r\n")).unwrap_or_default();
    raw(web, format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}Content-Length: {}\r\n\r\n{body}", body.len()).as_bytes())
}

#[test]
fn the_public_status_shows_rooms_and_players_without_addresses() {
    let (server, web) = server(TOKEN);
    let _p = player(&server, "<script>", "<b>room</b>");
    let a = request(web, "GET", "/api/status", None, "");
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.head.contains("Content-Type: application/json") && a.head.contains("Content-Security-Policy: default-src 'none'"), "{}", a.head);
    let (lt, gt) = ("\\u003c", "\\u003e");
    // every piece of player text is escaped: no markup can come out of it
    assert!(!a.body.contains('<') && !a.body.contains('>') && !a.body.contains('&'), "{}", a.body);
    assert!(a.body.contains(&format!(r#""name":"{lt}script{gt}","car":4,"ready":false"#)), "{}", a.body);
    assert!(a.body.contains(&format!(r#""name":"{lt}b{gt}room{lt}/b{gt}","locked":false,"track":2,"laps":3"#)), "{}", a.body);
    assert!(a.body.contains(&format!(r#""name":"Web {lt}test{gt} server""#)) && a.body.contains(r#""motd":"hi \u0026 welcome""#), "{}", a.body);
    assert!(a.body.contains(r#""players":1,"max_players":128"#) && a.body.contains(r#""phase":"lobby""#) && a.body.contains(r#""owner":true"#), "{}", a.body);
    // no address of anybody
    assert!(!a.body.contains("127.0.0.1"), "{}", a.body);
    // the page offers the token: no accounts here
    assert!(a.body.ends_with(r#","accounts":false}"#), "{}", a.body);
    // the page and its parts
    let page = request(web, "GET", "/", None, "");
    assert!(page.status == 200 && page.head.contains("text/html") && page.body.contains("app.js"));
    assert_eq!(request(web, "GET", "/app.js", None, "").status, 200);
    assert_eq!(request(web, "GET", "/style.css", None, "").status, 200);
    // the tab icon: the production one here, linked from the page
    assert!(page.body.contains(r#"rel="icon" href="favicon.ico""#) && page.body.contains(r#"rel="apple-touch-icon" href="icon.png""#));
    let (status, head, ico) = raw_bytes(web, b"GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
    assert!(status == 200 && head.contains("Content-Type: image/x-icon") && ico.starts_with(&[0, 0, 1, 0]), "{head}");
    let (status, head, png) = raw_bytes(web, b"GET /icon.png HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
    assert!(status == 200 && head.contains("Content-Type: image/png") && png.starts_with(b"\x89PNG"), "{head}");
    assert_eq!(request(web, "POST", "/favicon.ico", None, "").status, 405);
}

/// The `ETag` of an answer.
fn etag(a: &Answer) -> &str {
    a.head.lines().find_map(|l| l.strip_prefix("ETag: ")).unwrap_or_else(|| panic!("no ETag: {}", a.head))
}

fn get_if(web: SocketAddr, path: &str, tag: &str) -> Answer {
    raw(web, format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nIf-None-Match: {tag}\r\n\r\n").as_bytes())
}

/// #816: the leaderboard over the web: public, cached with an `ETag`, cut at `RecordsTop`, struck names gone.
#[test]
fn the_leaderboard_is_public_and_cached() {
    let (board, bad) = Board::parse(
        "2026-11-18T10:00:00Z room 8 13 3 110000 35000 dry n:<script> <script>\n2026-11-18T10:00:00Z room 8 1 3 112000 36000 dry n:bob Bob\n2026-11-19T08:00:00Z weekly 2 4 0 0 58860 wet n:cyn Cyn",
    );
    assert_eq!(bad, 0);
    let cfg = ServerConfig { seed: Some(7), records: true, records_board: board, ..ServerConfig::default() };
    let mut live = cfg.clone();
    live.records_board = Board::default();
    let mut server = spawn("127.0.0.1:0".parse().unwrap(), cfg, |_| {}).unwrap();
    let web = server.serve_web(WebConfig { bind: "127.0.0.1:0".parse().unwrap(), token: TOKEN.into(), log: LogLevel::Quiet, record_dir: None, users: None, cost: Cost::TEST, proxy: None, hosts: Vec::new(), dev: false, settings: None }, |_| {}).unwrap();
    let a = request(web, "GET", "/api/records/meta", None, "");
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.head.contains("Content-Type: application/json") && a.head.contains("Cache-Control: public, max-age=60") && !a.head.contains("no-store") && !a.head.contains("Access-Control"), "{}", a.head);
    assert!(a.body.starts_with(r#"{"api":1,"updated":"#) && a.body.contains(r#""top":10,"tracks":[{"track":1,"name":"RedRock"},"#) && a.body.ends_with(r#""laps":[3]}"#), "{}", a.body);
    // best laps of one track, a name that is markup escaped
    let (lt, gt) = ("\\u003c", "\\u003e");
    let lap = request(web, "GET", "/api/records?kind=lap&track=8", None, "");
    assert_eq!(lap.status, 200, "{}", lap.body);
    assert!(!lap.body.contains('<'), "{}", lap.body);
    assert!(lap.body.contains(&format!(r#""tables":[{{"track":8,"rows":[{{"rank":1,"name":"{lt}script{gt}","car":13,"ms":35000,"laps":3,"wet":false,"source":"room","at":"#)) && lap.body.contains(r#"{"rank":2,"name":"Bob","car":1,"ms":36000,"#), "{}", lap.body);
    // every track without one; race times of a lap count; a car list as PHP writes it
    let race = request(web, "GET", "/api/records?kind=race&laps=3&car=1%2C4", None, "");
    assert_eq!(race.status, 200, "{}", race.body);
    assert_eq!(race.body.matches(r#"{"track":"#).count(), 8, "{}", race.body);
    assert!(race.body.contains(r#"{"track":8,"rows":[{"rank":1,"name":"Bob","car":1,"ms":112000,"laps":3,"#) && race.body.contains(r#"{"track":2,"rows":[]}"#), "a weekly lap is no race: {}", race.body);
    let weekly = request(web, "GET", "/api/records?track=2", None, "");
    assert!(weekly.body.contains(r#""name":"Cyn","car":4,"ms":58860,"laps":0,"wet":true,"source":"weekly""#), "{}", weekly.body);
    // mistakes
    for bad in ["/api/records?laps=x", "/api/records?kind=race", "/api/records?track=9", "/api/records?nope=1"] {
        let a = request(web, "GET", bad, None, "");
        assert!(a.status == 400 && a.body.starts_with(r#"{"ok":false,"text":"#) && a.head.contains("Cache-Control: no-store") && !a.head.contains("ETag"), "{bad}: {} {}", a.head, a.body);
    }
    assert_eq!(request(web, "POST", "/api/records", None, "").status, 405);
    assert_eq!(request(web, "POST", "/api/records/meta", None, "").status, 405);
    assert_eq!(request(web, "GET", "/api/records/other", None, "").status, 404);
    // the same again: nothing to send
    let tag = etag(&lap).to_owned();
    for given in [tag.clone(), format!("W/{tag}"), format!("\"old\", {tag}")] {
        let a = get_if(web, "/api/records?kind=lap&track=8", &given);
        assert!(a.status == 304 && a.body.is_empty() && etag(&a) == tag && a.head.contains("Cache-Control: public, max-age=60"), "{given}: {} {}", a.head, a.body);
    }
    assert_eq!(get_if(web, "/api/records?kind=lap&track=8", "\"old\"").status, 200);
    // `RecordsTop` is live: shorter tables, another tag
    live.records_top = 1;
    server.admin(Admin::Configure(Box::new(LiveConfig::of(&live)))).unwrap();
    wait_for(&server, |s| s.records_top == 1);
    let a = get_if(web, "/api/records?kind=lap&track=8&top=50", &tag);
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.matches(r#""rank":"#).count() == 1 && etag(&a) != tag, "{}", a.body);
    // a struck player is gone, and the tag with it
    let tag = etag(&a).to_owned();
    server.admin(Admin::RecordsStrike("<script>".into())).unwrap();
    let a = get_if(web, "/api/records?kind=lap&track=8&top=50", &tag);
    assert!(a.status == 200 && a.body.contains(r#""rank":1,"name":"Bob""#), "{} {}", a.status, a.body);
}

#[test]
fn without_records_there_is_no_leaderboard() {
    let (_server, web) = server(TOKEN);
    for (method, path) in [("GET", "/api/records"), ("GET", "/api/records/meta"), ("GET", "/api/records?laps=x"), ("POST", "/api/records")] {
        assert_eq!(request(web, method, path, None, "").status, 404, "{method} {path}");
    }
}

#[test]
fn admin_needs_the_token_and_then_runs_the_commands() {
    let (server, web) = server(TOKEN);
    let _p = player(&server, "Ann", "night run");
    let _q = player(&server, "Bob", "day run");
    let id = server.snapshot().player_named("Ann").unwrap().id;
    // no token, a wrong one
    let a = request(web, "GET", "/api/admin", None, "");
    assert!(a.status == 401 && a.head.contains("WWW-Authenticate: Bearer"), "{} {}", a.status, a.head);
    assert_eq!(request(web, "GET", "/api/admin", Some("test-token-0123456780"), "").status, 401);
    let kick = format!("kick {id}");
    assert_eq!(request(web, "POST", "/api/admin", None, &kick).status, 401);
    std::thread::sleep(Duration::from_millis(250));
    assert!(server.snapshot().player_named("Ann").is_some(), "no token, no kick");
    // the right one: addresses, the counters and the log, with the wrong tries in it but never a token
    let a = request(web, "GET", "/api/admin", Some(TOKEN), "");
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.starts_with(r#"{"status":{"name":"#) && a.body.contains(r#""addr":"127.0.0.1:"#) && a.body.contains(r#""counters":{"datagrams_in":"#), "{}", a.body);
    assert!(a.body.contains("a wrong admin token from 127.0.0.1") && a.body.contains("no admin token from 127.0.0.1"), "{}", a.body);
    assert!(!a.body.contains("test-token"), "the token is never logged: {}", a.body);
    // commands
    let a = request(web, "POST", "/api/admin", Some(TOKEN), "motd Hello there");
    assert_eq!((a.status, a.body.as_str()), (200, r#"{"ok":true,"text":"message of the day: Hello there"}"#));
    wait_for(&server, |s| s.motd == "Hello there");
    let a = request(web, "POST", "/api/admin", Some(TOKEN), "frobnicate 3");
    assert!(a.status == 400 && a.body.contains("unknown command"), "{}", a.body);
    let a = request(web, "POST", "/api/admin", Some(TOKEN), "kick 9999");
    assert_eq!((a.status, a.body.as_str()), (400, r#"{"ok":false,"text":"no player 9999"}"#));
    let a = request(web, "POST", "/api/admin", Some(TOKEN), &kick);
    assert_eq!((a.status, a.body.as_str()), (200, format!(r#"{{"ok":true,"text":"kicked Ann ({id})"}}"#).as_str()));
    // the room she was alone in goes with her
    wait_for(&server, |s| s.player_named("Ann").is_none() && s.sessions.len() == 1);
    let room = server.snapshot().sessions[0].id;
    assert_eq!(request(web, "POST", "/api/admin", Some(TOKEN), &format!("close {room}")).status, 200);
    wait_for(&server, |s| s.sessions.is_empty() && s.player_named("Bob").is_some_and(|p| p.session.is_none()));
    let a = request(web, "POST", "/api/admin", Some(TOKEN), "ban 192.0.2.7");
    assert!(a.status == 200 && a.body.contains("banned 192.0.2.7"), "{}", a.body);
    let a = request(web, "GET", "/api/admin", Some(TOKEN), "");
    assert!(a.body.contains(r#""banned":["192.0.2.7"]"#) && a.body.contains("web: 127.0.0.1 sent"), "{}", a.body);
}

#[test]
fn wrong_tokens_lock_the_address_out() {
    let (_server, web) = server(TOKEN);
    for _ in 0..5 {
        assert_eq!(request(web, "GET", "/api/admin", Some("wrong-token-0123456789"), "").status, 401);
    }
    // spent: even the right token waits now
    assert_eq!(request(web, "GET", "/api/admin", Some(TOKEN), "").status, 429);
    assert_eq!(request(web, "POST", "/api/admin", Some(TOKEN), "say hi").status, 429);
    // the public status is another limit
    assert_eq!(request(web, "GET", "/api/status", None, "").status, 200);
}

#[test]
fn too_many_requests_from_one_address_are_refused() {
    let (_server, web) = server(TOKEN);
    let codes: Vec<u16> = (0..60).map(|_| request(web, "GET", "/api/status", None, "").status).collect();
    assert!(codes[..20].iter().all(|&c| c == 200), "{codes:?}");
    assert!(codes[20..].contains(&429), "{codes:?}");
}

#[test]
fn bad_requests_get_their_codes() {
    let (_server, web) = server(TOKEN);
    assert_eq!(request(web, "GET", "/nothing", None, "").status, 404);
    assert_eq!(request(web, "DELETE", "/api/admin", Some(TOKEN), "").status, 405);
    assert_eq!(request(web, "POST", "/api/status", None, "").status, 405);
    assert_eq!(raw(web, b"hello there\r\n\r\n").status, 400);
    assert_eq!(raw(web, format!("GET / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(9000)).as_bytes()).status, 431);
    assert_eq!(raw(web, b"POST /api/admin HTTP/1.1\r\nContent-Length: 5000\r\n\r\n").status, 413);
}

#[test]
fn without_a_token_there_is_no_admin() {
    let (_server, web) = server("");
    assert_eq!(request(web, "GET", "/api/status", None, "").status, 200);
    assert_eq!(request(web, "GET", "/api/admin", None, "").status, 404);
    assert_eq!(request(web, "POST", "/api/admin", Some(""), "say hi").status, 404);
}

/// #563: the race archive is public: its list, and each recording as a file; nothing else of the folder is served.
#[test]
fn the_race_archive_is_listed_and_downloaded() {
    use motor_net::archive;
    use motor_net::server::Finished;
    use motor_net::tape::{Tape, TapeCar};
    let dir = std::env::temp_dir().join(format!("motor-net-web-races-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let car = TapeCar { player: 1, name: "<Ann>".into(), colour: [1, 2, 3], car: 4, states: vec![[7; motor_net::proto::STATE_BYTES]; 3] };
    let tape = Tape { race: 2, track: 8, laps: 5, weather: motor_net::proto::Weather::Dry, name: "night run".into(), cars: vec![car] }.encode();
    let (file, _) = archive::keep(&dir, 5, &Finished { room: 1, race: 2, name: "night run".into(), tape: tape.clone().into() }, 1_794_903_828).unwrap();
    assert_eq!(file, "20261117-082348-night_run.MHNT");
    std::fs::write(dir.join("secret.txt"), "no").unwrap();
    let (_server, web) = server_with("", Some(dir.clone()));

    let list = request(web, "GET", "/api/races", None, "");
    assert_eq!(list.status, 200, "{}", list.body);
    assert!(list.body.starts_with(r#"[{"file":"20261117-082348-night_run.MHNT","bytes":"#), "{}", list.body);
    assert!(list.body.contains(r#""track":8,"laps":5,"name":"night run","players":[{"name":"\u003cAnn\u003e","car":4}]"#), "{}", list.body);

    let get = |path: &str| raw_bytes(web, format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes());
    let (status, head, body) = get(&format!("/api/races/{file}"));
    assert_eq!(status, 200, "{head}");
    assert_eq!(body, tape);
    assert!(head.contains("Content-Type: application/octet-stream") && head.contains("Content-Disposition: attachment; filename=\"night_run.MHNT\""), "{head}");
    assert!(head.contains("X-Content-Type-Options: nosniff"));
    // never anything but a recording of the archive
    for path in ["/api/races/secret.txt", "/api/races/..%2Fsecret.txt", "/api/races/../races/x.MHNT", "/api/races/", "/api/races/nope.MHNT"] {
        assert_eq!(get(path).0, 404, "{path}");
    }
    assert_eq!(request(web, "POST", &format!("/api/races/{file}"), None, "").status, 405);
    let _ = std::fs::remove_dir_all(&dir);

    // a server without an archive lists none
    let (_server, web) = server("");
    let list = request(web, "GET", "/api/races", None, "");
    assert_eq!((list.status, list.body.as_str()), (200, "[]"));
}

// ---- #566: accounts, sign-in, roles ----

fn hasher() -> &'static Hasher {
    static H: OnceLock<Hasher> = OnceLock::new();
    H.get_or_init(|| Hasher::new(Cost::TEST).unwrap())
}

fn account(name: &str, role: Role, password: &str) -> Account {
    Account { name: name.into(), role, hash: hasher().hash(password).unwrap(), change: None, generation: 0 }
}

/// A folder of this test's own, gone with it.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("motor-net-web-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A server whose web interface has accounts.
struct Site {
    server: ServerHandle,
    web: SocketAddr,
    users: Arc<Users>,
    _dir: Dir,
}

/// A site that believes `X-Forwarded-For` from loopback, so that a test can be several clients (`call`'s `from`),
/// each with its own limits.
fn site(test: &str, token: &str, accounts: Vec<Account>) -> Site {
    site_with(test, token, accounts, Cost::TEST, true)
}

fn site_with(test: &str, token: &str, accounts: Vec<Account>, cost: Cost, proxy: bool) -> Site {
    site_full(test, token, accounts, cost, proxy, None)
}

/// The same with the Server Settings of `settings` (#634).
fn site_full(test: &str, token: &str, accounts: Vec<Account>, cost: Cost, proxy: bool, settings: Option<SettingsFile>) -> Site {
    let dir = Dir::new(test);
    let users = Arc::new(Users::open(&dir.0.join("users.txt")).unwrap());
    users
        .edit(|l| {
            l.extend(accounts);
            Ok(())
        })
        .unwrap();
    let cfg = ServerConfig { name: "Accounts".into(), seed: Some(7), ..ServerConfig::default() };
    let mut server = spawn("127.0.0.1:0".parse().unwrap(), cfg, |_| {}).unwrap();
    let proxy = proxy.then(|| "127.0.0.1".parse().unwrap());
    let web = server.serve_web(WebConfig { bind: "127.0.0.1:0".parse().unwrap(), token: token.into(), log: LogLevel::Verbose, record_dir: None, users: Some(users.clone()), cost, proxy, hosts: Vec::new(), dev: false, settings }, |_| {}).unwrap();
    Site { server, web, users, _dir: dir }
}

/// One request as the client at `from` (what the proxy writes into `X-Forwarded-For`), with `auth` as the whole
/// `Authorization` value.
fn call(web: SocketAddr, from: &str, method: &str, path: &str, auth: Option<&str>, body: &str) -> Answer {
    let auth = auth.map(|a| format!("Authorization: {a}\r\n")).unwrap_or_default();
    raw(web, format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nX-Forwarded-For: {from}\r\n{auth}Content-Length: {}\r\n\r\n{body}", body.len()).as_bytes())
}

fn bearer(key: &str) -> String {
    format!("Bearer {key}")
}

/// Try to sign in. The server starts four password checks a second and never queues: ask again when it is busy.
fn login(web: SocketAddr, from: &str, name: &str, password: &str) -> Answer {
    for _ in 0..60 {
        let a = call(web, from, "POST", "/api/login", Some("Login"), &format!("{name}\n{password}"));
        if a.status != 503 {
            return a;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    panic!("the server stayed busy");
}

fn key_of(body: &str) -> String {
    let i = body.find(r#""key":""#).unwrap_or_else(|| panic!("a key in {body}")) + 7;
    body[i..i + 68].to_owned()
}

/// Sign in; the `Authorization` value of the sign-in.
fn sign_in(web: SocketAddr, from: &str, name: &str, password: &str) -> String {
    let a = login(web, from, name, password);
    assert_eq!(a.status, 200, "{name}: {}", a.body);
    bearer(&key_of(&a.body))
}

const WRONG_TOKEN: &str = "wrong-token-0123456789";

/// The rule that matters most: with accounts and no owner token, a request with nothing in it is nobody. (Before
/// #566 an empty token equalled a missing header, and only the 404 in front kept that from being the owner.)
#[test]
fn with_accounts_and_no_token_a_request_with_nothing_is_nobody() {
    let s = site("notoken", "", vec![account("adam", Role::Admin, "adam's password")]);
    let _p = player(&s.server, "Ann", "night run");
    // the public status says there are accounts (the page asks for a name and a password)
    let st = call(s.web, "10.1.9.9", "GET", "/api/status", None, "");
    assert!(st.status == 200 && st.body.ends_with(r#","accounts":true}"#), "{}", st.body);
    let kick = format!("kick {}", s.server.snapshot().player_named("Ann").unwrap().id);
    let unsigned = [None, Some("Bearer"), Some("Bearer "), Some("Bearer     "), Some("Bearer x"), Some("Bearer test-token-0123456789"), Some("Basic YWRhbTph"), Some("Login"), Some("bearer x"), Some("Bearer mhs_")];
    for (n, auth) in unsigned.into_iter().enumerate() {
        let from = format!("10.1.0.{n}");
        let a = call(s.web, &from, "GET", "/api/admin", auth, "");
        assert!(a.status == 401 && a.head.contains("WWW-Authenticate: Bearer"), "{auth:?}: {} {}", a.status, a.body);
        assert!(!a.body.contains("players") && !a.body.contains("127.0.0.1"), "{auth:?}: {}", a.body);
        assert_eq!(call(s.web, &from, "POST", "/api/admin", auth, &kick).status, 401, "{auth:?}");
        assert_eq!(call(s.web, &from, "POST", "/api/admin", auth, "motd taken over").status, 401, "{auth:?}");
    }
    std::thread::sleep(Duration::from_millis(250));
    let snap = s.server.snapshot();
    assert!(snap.player_named("Ann").is_some() && snap.motd.is_empty(), "nothing was done");
    // it stays 401 however often: nothing is spent on a request with nothing to check, so nothing locks
    for _ in 0..12 {
        assert_eq!(call(s.web, "10.1.1.1", "GET", "/api/admin", Some("Bearer x"), "").status, 401);
    }
    // the admin signs in from there, and is let in
    let adam = sign_in(s.web, "10.1.1.1", "adam", "adam's password");
    let a = call(s.web, "10.1.1.1", "GET", "/api/admin", Some(&adam), "");
    assert!(a.status == 200 && a.body.contains(r#""me":{"name":"adam","role":"admin","change":false}"#), "{}", a.body);
}

#[test]
fn with_no_token_and_no_account_there_is_no_admin_as_before() {
    // an accounts file with nobody in it (what the service files set up) and no token: nobody could be let in
    let s = site("nobody", "", vec![]);
    assert_eq!(call(s.web, "10.2.0.1", "GET", "/api/admin", None, "").status, 404);
    assert_eq!(call(s.web, "10.2.0.1", "POST", "/api/admin", Some("Bearer x"), "say hi").status, 404);
    // signing in is there, and lets nobody in
    let a = login(s.web, "10.2.0.1", "adam", "adam's password");
    assert_eq!((a.status, a.body.as_str()), (401, r#"{"ok":false,"text":"wrong name or password"}"#));
    assert_eq!(call(s.web, "10.2.0.1", "GET", "/api/login", None, "").status, 405);
    assert_eq!(call(s.web, "10.2.0.1", "GET", "/api/status", None, "").status, 200);
    // the same file and a token: the token is the owner, as it was
    let s = site("tokenonly", TOKEN, vec![]);
    assert_eq!(call(s.web, "10.2.0.2", "GET", "/api/admin", Some(&bearer(TOKEN)), "").status, 200);
    // without an accounts file there is no signing in or out, and a sign-in key is nobody's
    let (_server, web) = server(TOKEN);
    assert_eq!(call(web, "x", "POST", "/api/login", Some("Login"), "adam\nadam's password").status, 404);
    assert_eq!(request(web, "POST", "/api/logout", Some(TOKEN), "").status, 404);
    assert_eq!(request(web, "GET", "/api/login", None, "").status, 404);
    assert_eq!(request(web, "GET", "/api/users", Some(TOKEN), "").status, 404);
    assert_eq!(request(web, "POST", "/api/users", Some(TOKEN), "add vera viewer").status, 404);
    assert_eq!(request(web, "POST", "/api/password", Some(TOKEN), "a\nb").status, 404);
    assert_eq!(request(web, "GET", "/api/admin", Some(&format!("mhs_{}", "0".repeat(64))), "").status, 401);
    assert_eq!(request(web, "GET", "/api/admin", Some(TOKEN), "").status, 200);
}

/// "Who may do what" of #566, route by route and command by command.
#[test]
fn every_role_may_do_what_the_table_says() {
    let s = site("roles", TOKEN, vec![account("vera", Role::Viewer, "vera's password"), account("mona", Role::Moderator, "mona's password"), account("adam", Role::Admin, "adam's password")]);
    let _p = player(&s.server, "Ann", "night run");
    let ann = s.server.snapshot().player_named("Ann").unwrap().id;
    let keys = [("vera", "10.3.0.1"), ("mona", "10.3.0.2"), ("adam", "10.3.0.3")].map(|(name, from)| sign_in(s.web, from, name, &format!("{name}'s password")));
    let owner = bearer(TOKEN);
    // who, from where, as what, with which sign-in; then what they may: see addresses, moderate, set the motd
    struct Actor<'a>(&'a str, &'a str, &'a str, Option<&'a str>, [bool; 3]);
    let actors = [
        Actor("nobody", "10.3.0.0", "", None, [false, false, false]),
        Actor("vera", "10.3.0.1", "viewer", Some(&keys[0]), [false, false, false]),
        Actor("mona", "10.3.0.2", "moderator", Some(&keys[1]), [true, true, false]),
        Actor("adam", "10.3.0.3", "admin", Some(&keys[2]), [true, true, true]),
        Actor("owner", "10.3.0.4", "owner", Some(&owner), [true, true, true]),
    ];
    for Actor(who, from, role, auth, [sees, moderates, motd]) in actors {
        let signed = auth.is_some();
        let a = call(s.web, from, "GET", "/api/admin", auth, "");
        assert_eq!(a.status, if signed { 200 } else { 401 }, "{who}: {}", a.body);
        if signed {
            assert!(a.body.ends_with(&format!(r#""me":{{"name":"{who}","role":"{role}","change":false}}}}"#)), "{who}: {}", a.body);
            assert!(a.body.contains(r#""counters":{"datagrams_in":"#) && a.body.contains(r#""name":"Ann""#), "{who}: {}", a.body);
            for key in [r#""addr":"127.0.0.1:"#, r#""banned":["#] {
                assert_eq!(a.body.contains(key), sees, "{who} {key}: {}", a.body);
            }
            // every role has a log; whose lines it holds is the next check
            assert!(a.body.contains(r#""log":["#), "{who}: {}", a.body);
            assert_eq!(a.body.contains("web: "), sees, "{who}: {}", a.body);
        }
        // a command that passes its role does its work, or says why it cannot (400); one that does not is 403
        for (line, may, done) in [("kick 9999", moderates, 400), ("close 9999", moderates, 400), ("ban 192.0.2.7", moderates, 200), ("unban 192.0.2.7", moderates, 200), ("say hello all", moderates, 200), ("motd", motd, 200), ("status", moderates, 200), ("help", moderates, 200)] {
            let a = call(s.web, from, "POST", "/api/admin", auth, line);
            let want = if !signed { 401 } else if may { done } else { 403 };
            assert_eq!(a.status, want, "{who}: {line}: {}", a.body);
            match a.status {
                403 => assert_eq!(a.body, format!(r#"{{"ok":false,"text":"the role {role} may not do that","change":false}}"#)),
                400 => assert!(a.body.contains("no player 9999") || a.body.contains("no session 9999"), "{who}: {line}: {}", a.body),
                _ => {}
            }
        }
    }
    // those who may not did nothing: the player is there until a moderator's kick
    let kick = format!("kick {ann}");
    assert_eq!(call(s.web, "10.3.0.0", "POST", "/api/admin", None, &kick).status, 401);
    assert_eq!(call(s.web, "10.3.0.1", "POST", "/api/admin", Some(&keys[0]), &kick).status, 403);
    std::thread::sleep(Duration::from_millis(250));
    assert!(s.server.snapshot().player_named("Ann").is_some() && s.server.snapshot().banned.is_empty());
    let a = call(s.web, "10.3.0.2", "POST", "/api/admin", Some(&keys[1]), &kick);
    assert_eq!((a.status, a.body.as_str()), (200, format!(r#"{{"ok":true,"text":"kicked Ann ({ann})"}}"#).as_str()));
    wait_for(&s.server, |x| x.player_named("Ann").is_none());
    // and the log says who did what, from where
    let log = call(s.web, "10.3.0.4", "GET", "/api/admin", Some(&owner), "").body;
    for line in [
        r#"web: 10.3.0.2 sent \"ban 192.0.2.7\" as mona (moderator)"#,
        r#"web: 10.3.0.3 sent \"motd\" as adam (admin)"#,
        r#"web: 10.3.0.4 sent \"say\" as owner"#,
        r#"web: 10.3.0.1 may not send \"kick 9999\" as vera (viewer)"#,
        r#"web: 10.3.0.2 may not send \"motd\" as mona (moderator)"#,
        "web: vera signed in from 10.3.0.1 as viewer",
        "web: a request without a sign-in from 10.3.0.0",
    ] {
        assert!(log.contains(line), "{line} in {log}");
    }
}

/// #817: the web console's `status` prints what the program's console prints, `help` what the caller may type.
#[test]
fn the_console_words_status_and_help_answer_by_role() {
    let s = site("words", TOKEN, vec![account("vera", Role::Viewer, "vera's password"), account("mona", Role::Moderator, "mona's password"), account("adam", Role::Admin, "adam's password")]);
    let _p = player(&s.server, "Ann", "night run");
    let [vera, mona, adam] = [("vera", "10.4.0.1"), ("mona", "10.4.0.2"), ("adam", "10.4.0.3")].map(|(name, from)| (from, sign_in(s.web, from, name, &format!("{name}'s password"))));
    let post = |who: &(&str, String), line: &str| call(s.web, who.0, "POST", "/api/admin", Some(&who.1), line);
    // a viewer may not: the status holds addresses
    for line in ["status", "help"] {
        let a = post(&vera, line);
        assert!(a.status == 403 && a.body.contains("the role viewer may not do that"), "{line}: {} {}", a.status, a.body);
    }
    // a moderator gets the console's text: the header, the player with the address, the traffic
    let a = post(&mona, "status");
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.starts_with(r#"{"ok":true,"text":""#) && a.body.contains("1 players, 1 sessions") && a.body.contains(r#"\"night run\""#), "{}", a.body);
    assert!(a.body.contains("Ann") && a.body.contains("127.0.0.1:") && a.body.contains(r#"\n  in "#), "{}", a.body);
    // help lists what the role may send: records strike for a moderator, daily pin and motd only above
    let m = post(&mona, "help").body;
    assert!(m.contains("records strike NAME") && m.contains("kick ID") && !m.contains("daily pin ID") && !m.contains("motd"), "{m}");
    let ad = post(&adam, "help").body;
    let owner = call(s.web, "10.4.0.4", "POST", "/api/admin", Some(&bearer(TOKEN)), "?").body;
    for h in [&ad, &owner] {
        assert!(h.contains("daily pin ID") && h.contains("daily release NAME") && h.contains("motd [TEXT]") && h.contains("records strike NAME"), "{h}");
    }
    // quit stays on the program's own console, and nothing was stopped
    let a = post(&adam, "quit");
    assert_eq!((a.status, a.body.as_str()), (400, r#"{"ok":false,"text":"quit works only on the server's own console"}"#));
    assert!(s.server.snapshot().player_named("Ann").is_some());
}

#[test]
fn an_account_counts_as_it_is_at_each_request() {
    let s = site("now", TOKEN, vec![account("mona", Role::Moderator, "mona's password")]);
    let from = "10.4.0.1";
    let key = sign_in(s.web, from, "mona", "mona's password");
    let get = |key: &str| call(s.web, from, "GET", "/api/admin", Some(key), "");
    let post = |line: &str| call(s.web, from, "POST", "/api/admin", Some(&key), line).status;
    assert_eq!((post("ban 192.0.2.7"), post("motd hi")), (200, 403));
    // a new role counts from the next request, down and up
    let role = |r: Role| {
        s.users
            .edit(|l| {
                l[0].role = r;
                Ok(())
            })
            .unwrap()
    };
    role(Role::Viewer);
    assert_eq!(post("unban 192.0.2.7"), 403);
    let a = get(&key);
    assert!(a.status == 200 && !a.body.contains("banned") && a.body.contains(r#""role":"viewer""#), "{}", a.body);
    role(Role::Admin);
    assert_eq!(post("motd hi"), 200);
    // a new password ends the sign-in; the old password is no good any more, the new one is (the name in any case)
    s.users
        .edit(|l| {
            l[0].hash = hasher().hash("mona's new password").unwrap();
            Ok(())
        })
        .unwrap();
    assert_eq!(get(&key).status, 401);
    assert_eq!(login(s.web, from, "mona", "mona's password").status, 401);
    let key = sign_in(s.web, from, "MONA", "mona's new password");
    assert_eq!(get(&key).status, 200);
    // the account is removed; then one of the same name and password is made: the old sign-in is nobody's
    let old = s.users.find("mona").unwrap();
    s.users
        .edit(|l| {
            l.clear();
            Ok(())
        })
        .unwrap();
    assert_eq!(get(&key).status, 401);
    s.users
        .edit(|l| {
            l.push(old.clone());
            Ok(())
        })
        .unwrap();
    assert_eq!(get(&key).status, 401);
    assert_eq!(get(&sign_in(s.web, from, "mona", "mona's new password")).status, 200);
}

/// A viewer never sees an address: not a player's, not a banned one, not one in a log line.
#[test]
fn a_viewer_is_shown_no_address() {
    // no proxy here: everybody really is at 127.0.0.1
    let s = site_with("viewer", TOKEN, vec![account("vera", Role::Viewer, "vera's password")], Cost::TEST, false);
    let _p = player(&s.server, "Ann", "night run");
    assert_eq!(request(s.web, "POST", "/api/admin", Some(TOKEN), "ban 127.0.0.9").status, 200);
    assert_eq!(login(s.web, "10.5.0.1", "vera", "not her password").status, 401);
    let vera = sign_in(s.web, "10.5.0.1", "vera", "vera's password");
    let v = call(s.web, "10.5.0.1", "GET", "/api/admin", Some(&vera), "");
    assert_eq!(v.status, 200, "{}", v.body);
    assert!(v.body.contains(r#""name":"Ann""#) && v.body.contains(r#""counters":{"#) && v.body.contains(r#""role":"viewer""#), "{}", v.body);
    for never in ["127.0.0.", "10.5.0.1", "addr", "banned", "password"] {
        assert!(!v.body.contains(never), "{never} in {}", v.body);
    }
    // the log is there, with the lines that hold no address (#567): the room opened, not the connect, the ban or the sign-in
    assert!(v.body.contains(r#""log":["#) && v.body.contains("opened session"), "{}", v.body);
    assert!(!v.body.contains("connected from") && !v.body.contains("admin: banned") && !v.body.contains("web:"), "{}", v.body);
    // what a viewer is refused says nothing either
    let r = call(s.web, "10.5.0.1", "POST", "/api/admin", Some(&vera), "ban 127.0.0.1");
    assert!(r.status == 403 && !r.body.contains("127.0.0."), "{}", r.body);
    // the owner's answer has all of it: there was something to leave out
    let o = request(s.web, "GET", "/api/admin", Some(TOKEN), "");
    assert!(o.body.contains(r#""addr":"127.0.0.1:"#) && o.body.contains(r#""banned":["127.0.0.9"]"#), "{}", o.body);
    // (and what a request says about where it comes from was not believed)
    assert!(o.body.contains("web: a wrong password for vera from 127.0.0.1") && !o.body.contains("10.5.0.1"), "{}", o.body);
}

#[test]
fn keys_that_are_nobodys_spend_nothing() {
    let s = site("keys", TOKEN, vec![account("vera", Role::Viewer, "vera's password")]);
    let from = "10.6.0.1";
    let vera = sign_in(s.web, from, "vera", "vera's password");
    let mut near = vera.clone().into_bytes();
    *near.last_mut().unwrap() = if vera.ends_with('0') { b'1' } else { b'0' };
    let mut bad: Vec<String> = (0..6).map(|n| format!("Bearer mhs_{n:064x}")).collect();
    bad.extend([String::from_utf8(near).unwrap(), "Bearer mhs_".into(), "Bearer mhs_short".into(), format!("{vera}0"), format!("{vera}/../x")]);
    for auth in &bad {
        let a = call(s.web, from, "GET", "/api/admin", Some(auth), "");
        assert!(a.status == 401 && !a.body.contains("players"), "{auth}: {} {}", a.status, a.body);
    }
    // more of them than any limit has, and the good key and the owner token of that address are as good as before
    assert_eq!(call(s.web, from, "GET", "/api/admin", Some(&vera), "").status, 200);
    let o = call(s.web, from, "GET", "/api/admin", Some(&bearer(TOKEN)), "");
    assert_eq!(o.status, 200);
    // and the log has no line about them
    assert!(!o.body.contains("wrong admin token") && !o.body.contains("without a sign-in"), "{}", o.body);
}

#[test]
fn a_name_without_an_account_answers_like_a_wrong_password() {
    let s = site("alike", "", vec![account("vera", Role::Viewer, "vera's password")]);
    let wrong = |from: &str, name: &str| {
        let a = login(s.web, from, name, "not the password");
        (a.status, a.head, a.body)
    };
    let known = wrong("10.7.0.1", "vera");
    assert_eq!((known.0, known.2.as_str()), (401, r#"{"ok":false,"text":"wrong name or password"}"#));
    // a name nobody has, names nobody can have, the owner token's name, no name: the same answer, byte for byte
    for (n, name) in ["nobody", "no body!", "owner", "", "vera2", &"v".repeat(200)].into_iter().enumerate() {
        assert_eq!(wrong(&format!("10.7.1.{n}"), name), known, "{name:?}");
    }
    // the right password: a key, and who it is
    let a = login(s.web, "10.7.0.2", "vera", "vera's password");
    let key = key_of(&a.body);
    assert_eq!((a.status, a.body.as_str()), (200, format!(r#"{{"ok":true,"text":"signed in","key":"{key}","me":{{"name":"vera","role":"viewer","change":false}}}}"#).as_str()));
    assert!(key.starts_with("mhs_") && key[4..].bytes().all(|b| b.is_ascii_hexdigit()) && a.head.contains("Cache-Control: no-store"), "{key}");
    assert_ne!(key, key_of(&login(s.web, "10.7.0.2", "vera", "vera's password").body), "every sign-in has its own key");
    // a password is taken as it is: one more space is another password
    assert_eq!(login(s.web, "10.7.0.3", "vera", "vera's password ").status, 401);
    // without the header that only this page's own script can send, it is no sign-in: nothing is checked, nothing is
    // spent (seven of these would be more than the five wrong passwords an address has), and no key is given
    let from = "10.7.0.4";
    for auth in [None, Some("Bearer x"), Some("Basic YWRhbTph"), Some("Login now"), None, None, None] {
        let a = call(s.web, from, "POST", "/api/login", auth, "vera\nvera's password");
        assert!(a.status == 400 && !a.body.contains("mhs_"), "{auth:?}: {} {}", a.status, a.body);
    }
    // nor is a body that is not NAME, a new line, PASSWORD
    assert_eq!(call(s.web, from, "POST", "/api/login", Some("Login"), "vera").status, 400);
    assert_eq!(call(s.web, from, "POST", "/api/login", Some("Login"), "").status, 400);
    assert_eq!(login(s.web, from, "vera", "vera's password").status, 200);
    assert_eq!(call(s.web, from, "GET", "/api/login", Some("Login"), "").status, 405);
}

#[test]
fn wrong_passwords_slow_the_address_and_the_name_down() {
    let s = site("lock", TOKEN, vec![account("vera", Role::Viewer, "vera's password"), account("mona", Role::Moderator, "mona's password")]);
    let from = "10.8.0.1";
    let vera = sign_in(s.web, from, "vera", "vera's password");
    for _ in 0..5 {
        assert_eq!(login(s.web, from, "vera", "not her password").status, 401);
    }
    // the address has had its five: the right password waits too, for any name
    let a = login(s.web, from, "vera", "vera's password");
    assert_eq!((a.status, a.body.as_str()), (429, r#"{"ok":false,"text":"too many wrong passwords; wait"}"#));
    assert_eq!(login(s.web, from, "mona", "mona's password").status, 429);
    // who is signed in from there is not held up, and the owner token is another count
    assert_eq!(call(s.web, from, "GET", "/api/admin", Some(&vera), "").status, 200);
    assert_eq!(call(s.web, from, "GET", "/api/admin", Some(&bearer(TOKEN)), "").status, 200);
    // another address signs in (the name has had five of its ten)
    sign_in(s.web, "10.8.0.2", "vera", "vera's password");
    // ten wrong passwords for one name, from wherever: the name waits, also for the right password from a new address.
    // A name nobody has is counted in the same way.
    for n in 0..10 {
        let from = format!("10.8.1.{n}");
        assert_eq!(login(s.web, &from, "MONA", "not her password").status, 401, "{n}");
        assert_eq!(login(s.web, &from, "ghost", "not a password").status, 401, "{n}");
    }
    assert_eq!(login(s.web, "10.8.2.1", "mona", "mona's password").status, 429);
    assert_eq!(login(s.web, "10.8.2.1", "Ghost", "not a password").status, 429);
    // other names are not touched
    sign_in(s.web, "10.8.2.1", "vera", "vera's password");
    // nor is the owner token of an address whose wrong passwords are spent, and the other way round
    for _ in 0..5 {
        assert_eq!(call(s.web, "10.8.3.1", "GET", "/api/admin", Some(&bearer(WRONG_TOKEN)), "").status, 401);
    }
    assert_eq!(call(s.web, "10.8.3.1", "GET", "/api/admin", Some(&bearer(TOKEN)), "").status, 429);
    sign_in(s.web, "10.8.3.1", "vera", "vera's password");
}

#[test]
fn signing_out_ends_the_key() {
    let s = site("out", TOKEN, vec![account("vera", Role::Viewer, "vera's password")]);
    let from = "10.9.0.1";
    let (one, two) = (sign_in(s.web, from, "vera", "vera's password"), sign_in(s.web, from, "vera", "vera's password"));
    let get = |auth: &str| call(s.web, from, "GET", "/api/admin", Some(auth), "").status;
    assert_eq!((get(&one), get(&two)), (200, 200));
    let a = call(s.web, from, "POST", "/api/logout", Some(&one), "");
    assert_eq!((a.status, a.body.as_str()), (200, r#"{"ok":true,"text":"signed out"}"#));
    // that key is over, the other sign-in is not
    assert_eq!((get(&one), get(&two)), (401, 200));
    assert_eq!(call(s.web, from, "POST", "/api/logout", Some(&one), "").status, 401);
    assert_eq!(call(s.web, from, "POST", "/api/logout", None, "").status, 401);
    // the owner token is no sign-in
    assert_eq!(call(s.web, from, "POST", "/api/logout", Some(&bearer(TOKEN)), "").status, 400);
    assert_eq!(call(s.web, from, "GET", "/api/logout", Some(&two), "").status, 405);
    assert_eq!(get(&two), 200);
    let log = call(s.web, from, "GET", "/api/admin", Some(&bearer(TOKEN)), "").body;
    assert!(log.contains("web: vera signed out"), "{log}");
}

/// A start password (the account's `change`) lets its owner sign in and out and choose a password
/// (`a_start_password_is_changed_at_the_first_sign_in`), nothing else.
#[test]
fn a_start_password_can_only_sign_out() {
    let mut adam = account("adam", Role::Admin, "adam's start password");
    adam.change = Some(unix_now()); // made now, so the test never ages out of the 7 days
    let s = site("start", TOKEN, vec![adam]);
    let from = "10.10.0.1";
    let a = login(s.web, from, "adam", "adam's start password");
    assert!(a.status == 200 && a.body.ends_with(r#""me":{"name":"adam","role":"admin","change":true}}"#), "{}", a.body);
    let key = bearer(&key_of(&a.body));
    let refused = r#"{"ok":false,"text":"choose a password of your own first","change":true}"#;
    let a = call(s.web, from, "GET", "/api/admin", Some(&key), "");
    assert_eq!((a.status, a.body.as_str()), (403, refused));
    for line in ["say hi", "motd mine now", "ban 192.0.2.7", "nonsense"] {
        let a = call(s.web, from, "POST", "/api/admin", Some(&key), line);
        assert_eq!((a.status, a.body.as_str()), (403, refused), "{line}");
    }
    std::thread::sleep(Duration::from_millis(250));
    assert!(s.server.snapshot().motd.is_empty() && s.server.snapshot().banned.is_empty());
    assert_eq!(call(s.web, from, "POST", "/api/logout", Some(&key), "").status, 200);
    assert_eq!(call(s.web, from, "GET", "/api/admin", Some(&key), "").status, 401);
}

#[test]
fn an_account_says_only_so_much() {
    let s = site("say", TOKEN, vec![account("mona", Role::Moderator, "mona's password"), account("adam", Role::Admin, "adam's password")]);
    let (mona, adam) = (sign_in(s.web, "10.11.0.1", "mona", "mona's password"), sign_in(s.web, "10.11.0.2", "adam", "adam's password"));
    let say = |from: &str, auth: &str| call(s.web, from, "POST", "/api/admin", Some(auth), "say hello");
    // five at once, then one a second: of twelve in a row, no more than that pass
    let t0 = Instant::now();
    let said: Vec<Answer> = (0..12).map(|_| say("10.11.0.1", &mona)).collect();
    let passed = said.iter().filter(|a| a.status == 200).count();
    assert!(said[..5].iter().all(|a| a.status == 200) && passed <= 6 + t0.elapsed().as_secs() as usize, "{passed} in {:?}", t0.elapsed());
    let refused = said.iter().find(|a| a.status != 200).expect("one that was too many");
    assert_eq!((refused.status, refused.body.as_str()), (429, r#"{"ok":false,"text":"too many messages; wait"}"#));
    // it is her count: her other commands, another account and the owner token go on
    assert_eq!(call(s.web, "10.11.0.1", "POST", "/api/admin", Some(&mona), "ban 192.0.2.7").status, 200);
    assert_eq!(say("10.11.0.2", &adam).status, 200);
    for n in 0..7 {
        assert_eq!(say("10.11.0.3", &bearer(TOKEN)).status, 200, "{n}");
    }
}

#[test]
fn the_log_holds_no_password_no_key_and_no_name_that_is_nobodys() {
    let s = site("secrets", TOKEN, vec![account("vera", Role::Moderator, "S3cret-of-vera!")]);
    let from = "10.12.0.1";
    assert_eq!(login(s.web, from, "VERA", "Wr0ng-guess-of-mine").status, 401);
    assert_eq!(login(s.web, from, "mallory", "Mallory-s-own-guess").status, 401);
    let vera = sign_in(s.web, from, "Vera", "S3cret-of-vera!");
    assert_eq!(call(s.web, from, "POST", "/api/admin", Some(&vera), "say hello").status, 200);
    assert_eq!(call(s.web, from, "POST", "/api/admin", Some(&vera), "motd Mine-now-9").status, 403);
    assert_eq!(call(s.web, from, "POST", "/api/logout", Some(&vera), "").status, 200);
    assert_eq!(call(s.web, from, "GET", "/api/admin", Some(&bearer(WRONG_TOKEN)), "").status, 401);
    assert_eq!(call(s.web, from, "GET", "/api/admin", Some("Bearer mhs_made-up-key"), "").status, 401);
    let log = call(s.web, "10.12.0.2", "GET", "/api/admin", Some(&bearer(TOKEN)), "").body;
    for secret in ["S3cret-of-vera!", "Wr0ng-guess-of-mine", "Mallory-s-own-guess", "mallory", "mhs_", "made-up-key", TOKEN, WRONG_TOKEN, "$argon2", "Mine-now-9", "VERA", "Vera"] {
        assert!(!log.contains(secret), "{secret} in {log}");
    }
    // what is there: the name as the account spells it, whatever was typed, and where from
    for line in [
        "web: a wrong password for vera from 10.12.0.1",
        "web: a failed sign-in from 10.12.0.1",
        "web: vera signed in from 10.12.0.1 as moderator",
        r#"web: 10.12.0.1 may not send \"motd\" as vera (moderator)"#,
        "web: vera signed out",
        "web: a wrong admin token from 10.12.0.1",
    ] {
        assert!(log.contains(line), "{line} in {log}");
    }
    // the accounts file has the hash and nothing else of the password
    let file = std::fs::read_to_string(s.users.path()).unwrap();
    assert!(file.contains("vera moderator $argon2id$") && !file.contains("S3cret"), "{file}");
}

/// Password checks never queue: of many at once one is checked and the others are told to come back, and the rest
/// of the page is answered meanwhile.
#[test]
fn sign_ins_at_once_do_not_hold_the_server_up() {
    // a hash that takes a while, so that the checks really are at once
    let cost = Cost { memory_kib: 16 * 1024, passes: 2, lanes: 1 };
    let vera = Account { name: "vera".into(), role: Role::Viewer, hash: Hasher::new(cost).unwrap().hash("vera's password").unwrap(), change: None, generation: 0 };
    let s = site_with("atonce", "", vec![vera], cost, true);
    let web = s.web;
    let threads: Vec<_> = (0..8).map(|n| std::thread::spawn(move || call(web, &format!("10.13.0.{n}"), "POST", "/api/login", Some("Login"), "vera\nvera's password").status)).collect();
    let t0 = Instant::now();
    let during = call(web, "10.13.1.1", "GET", "/api/status", None, "").status;
    assert!(t0.elapsed() < Duration::from_secs(2), "the status waited {:?}", t0.elapsed());
    let codes: Vec<u16> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    // 503 = busy: the check's one place, the four starts a second, or (the status too) all eight request slots
    assert!(codes.iter().all(|c| matches!(c, 200 | 503)) && codes.contains(&200), "{codes:?}");
    assert!(matches!(during, 200 | 503), "{during}");
    // nothing is left in the way
    assert_eq!(call(web, "10.13.1.1", "GET", "/api/status", None, "").status, 200);
    sign_in(web, "10.13.1.2", "vera", "vera's password");
}

/// `WebProxy`: what a request says about where it comes from counts from the proxy's address and from nowhere else.
#[test]
fn forwarded_addresses_are_believed_from_the_proxy_only() {
    let wrong = bearer(WRONG_TOKEN);
    // nobody is the proxy: five wrong tokens "from" five addresses are five from the one they really come from
    let s = site_with("noproxy", TOKEN, vec![], Cost::TEST, false);
    for n in 0..5 {
        assert_eq!(call(s.web, &format!("10.14.0.{n}"), "GET", "/api/admin", Some(&wrong), "").status, 401);
    }
    assert_eq!(call(s.web, "10.14.1.1", "GET", "/api/admin", Some(&bearer(TOKEN)), "").status, 429);
    let log = s.server.recent_log().iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n");
    assert!(log.contains("web: a wrong admin token from 127.0.0.1") && !log.contains("10.14."), "{log}");

    // loopback is the proxy: its last word is the client, and what the client wrote before it is not believed
    let s = site("proxy", TOKEN, vec![]);
    for _ in 0..5 {
        assert_eq!(call(s.web, "192.0.2.1, 10.14.2.9", "GET", "/api/admin", Some(&wrong), "").status, 401);
    }
    assert_eq!(call(s.web, "10.14.2.9", "GET", "/api/admin", Some(&bearer(TOKEN)), "").status, 429);
    assert_eq!(call(s.web, "10.14.2.9, 192.0.2.1", "GET", "/api/admin", Some(&bearer(TOKEN)), "").status, 200);
    // a request the proxy wrote no address into, or one that is none, is the proxy's own
    assert_eq!(request(s.web, "GET", "/api/admin", Some(WRONG_TOKEN), "").status, 401);
    assert_eq!(call(s.web, "somewhere", "GET", "/api/admin", Some(&wrong), "").status, 401);
    let log = s.server.recent_log().iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n");
    assert_eq!(log.matches("web: a wrong admin token from 10.14.2.9").count(), 5, "{log}");
    assert_eq!(log.matches("web: a wrong admin token from 127.0.0.1").count(), 2, "{log}");
    assert!(!log.contains("192.0.2.1"), "{log}");
    // the request limit counts the client too: one that asks too fast is refused, the next one is not
    let codes: Vec<u16> = (0..40).map(|_| call(s.web, "10.14.3.1", "GET", "/api/status", None, "").status).collect();
    assert!(codes[..20].iter().all(|&c| c == 200) && codes[20..].contains(&429), "{codes:?}");
    assert_eq!(call(s.web, "10.14.3.2", "GET", "/api/status", None, "").status, 200);
}

// ---- #566 phase 3: managing the accounts, the first sign-in ----

/// Ask again while the server is busy: it works out one password hash at a time and never queues.
fn unbusy(mut ask: impl FnMut() -> Answer) -> Answer {
    for _ in 0..60 {
        let a = ask();
        if a.status != 503 {
            return a;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    panic!("the server stayed busy");
}

/// One change to the accounts.
fn users_post(web: SocketAddr, from: &str, auth: &str, line: &str) -> Answer {
    unbusy(|| call(web, from, "POST", "/api/users", Some(auth), line))
}

fn users_list(web: SocketAddr, from: &str, auth: &str) -> Answer {
    call(web, from, "GET", "/api/users", Some(auth), "")
}

fn new_password(web: SocketAddr, from: &str, auth: &str, old: &str, new: &str) -> Answer {
    unbusy(|| call(web, from, "POST", "/api/password", Some(auth), &format!("{old}\n{new}")))
}

/// The start password in an answer.
fn password_of(body: &str) -> String {
    let i = body.find(r#""password":""#).unwrap_or_else(|| panic!("a password in {body}")) + 12;
    body[i..i + body[i..].find('"').unwrap()].to_owned()
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

fn log_of(s: &Site) -> String {
    s.server.recent_log().iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n")
}

/// The rank rule: an admin manages viewers and moderators, the owner token everything, nobody their own account.
#[test]
fn accounts_are_managed_from_above() {
    let s = site(
        "rank",
        TOKEN,
        vec![account("adam", Role::Admin, "adam's password"), account("ada", Role::Admin, "ada's password"), account("mona", Role::Moderator, "mona's password"), account("vera", Role::Viewer, "vera's password")],
    );
    let owner = bearer(TOKEN);
    let [adam, mona, vera] = [("adam", "10.20.0.1"), ("mona", "10.20.0.2"), ("vera", "10.20.0.3")].map(|(name, from)| sign_in(s.web, from, name, &format!("{name}'s password")));
    // nobody, a viewer, a moderator: no list and no change
    assert_eq!(call(s.web, "10.20.0.9", "GET", "/api/users", None, "").status, 401);
    assert_eq!(call(s.web, "10.20.0.9", "POST", "/api/users", None, "add x1 viewer").status, 401);
    for (auth, from, role) in [(&vera, "10.20.0.3", "viewer"), (&mona, "10.20.0.2", "moderator")] {
        let a = users_list(s.web, from, auth);
        assert_eq!((a.status, a.body.as_str()), (403, format!(r#"{{"ok":false,"text":"the role {role} may not see the accounts","change":false}}"#).as_str()));
        let a = users_post(s.web, from, auth, "add x1 viewer");
        assert_eq!((a.status, a.body.as_str()), (403, format!(r#"{{"ok":false,"text":"the role {role} may not manage accounts","change":false}}"#).as_str()));
    }
    // an admin: viewers and moderators, made, changed, given a new start password, removed
    let a = users_post(s.web, "10.20.0.1", &adam, "add newbie viewer");
    assert!(a.status == 200 && a.body.starts_with(r#"{"ok":true,"text":"added newbie as viewer; the start password is shown this once and works for 7 days","password":""#), "{}", a.body);
    assert_eq!(password_of(&a.body).len(), 19);
    for (line, text) in [("role newbie moderator", "the role of newbie is moderator now"), ("role Vera moderator", "the role of vera is moderator now"), ("role vera viewer", "the role of vera is viewer now")] {
        let a = users_post(s.web, "10.20.0.1", &adam, line);
        assert_eq!((a.status, a.body.as_str()), (200, format!(r#"{{"ok":true,"text":"{text}"}}"#).as_str()), "{line}");
    }
    assert_eq!(users_post(s.web, "10.20.0.1", &adam, "reset newbie").status, 200);
    let a = users_post(s.web, "10.20.0.1", &adam, "del NEWBIE");
    assert_eq!((a.status, a.body.as_str()), (200, r#"{"ok":true,"text":"the account newbie is gone"}"#));
    // not an admin account, not the role of admin, not its own
    for line in ["add boss admin", "role vera admin", "role ada viewer", "reset ada", "del ada", "reset adam", "del adam", "role adam viewer", "role ADAM admin"] {
        let a = users_post(s.web, "10.20.0.1", &adam, line);
        assert!(a.status == 403 && a.body.ends_with(r#","change":false}"#), "{line}: {} {}", a.status, a.body);
    }
    assert!(users_post(s.web, "10.20.0.1", &adam, "del adam").body.contains("not your own account"));
    // what cannot be: a name that is there, one that is not, a bad line
    let a = users_post(s.web, "10.20.0.1", &adam, "add VERA viewer");
    assert_eq!((a.status, a.body.as_str()), (409, r#"{"ok":false,"text":"there is an account called vera already"}"#));
    let a = users_post(s.web, "10.20.0.1", &adam, "reset ghost");
    assert_eq!((a.status, a.body.as_str()), (400, r#"{"ok":false,"text":"there is no account called ghost"}"#));
    for line in ["frobnicate", "add owner viewer", "add <b> viewer", "add x1 boss", ""] {
        assert_eq!(users_post(s.web, "10.20.0.1", &adam, line).status, 400, "{line}");
    }
    // the list: who may be changed by whom, and the sign-ins open
    let a = users_list(s.web, "10.20.0.1", &adam);
    assert_eq!(a.status, 200, "{}", a.body);
    for row in [
        r#"{"name":"adam","role":"admin","change":false,"expired":false,"sessions":1,"manage":false}"#,
        r#"{"name":"ada","role":"admin","change":false,"expired":false,"sessions":0,"manage":false}"#,
        r#"{"name":"mona","role":"moderator","change":false,"expired":false,"sessions":1,"manage":true}"#,
        r#"{"name":"vera","role":"viewer","change":false,"expired":false,"sessions":1,"manage":true}"#,
    ] {
        assert!(a.body.contains(row), "{row} in {}", a.body);
    }
    assert!(a.body.starts_with(r#"{"accounts":["#) && a.body.ends_with(r#""me":{"name":"adam","role":"admin","change":false}}"#) && !a.body.contains("newbie") && !a.body.contains("argon"), "{}", a.body);
    // the owner token: admins too
    for line in ["role ada viewer", "add boss admin", "reset boss", "del boss", "role ada admin", "role adam moderator"] {
        assert_eq!(users_post(s.web, "10.20.0.4", &owner, line).status, 200, "{line}");
    }
    assert!(users_list(s.web, "10.20.0.4", &owner).body.contains(r#"{"name":"ada","role":"admin","change":false,"expired":false,"sessions":0,"manage":true}"#));
    // adam is a moderator now: from his next request on he manages nothing
    assert_eq!(users_post(s.web, "10.20.0.1", &adam, "add x2 viewer").status, 403);
    assert_eq!(users_list(s.web, "10.20.0.1", &adam).status, 403);
    // and the log says who did what to which account
    let log = log_of(&s);
    for line in [
        "web: 10.20.0.1 added the account newbie (viewer) as adam (admin)",
        "web: 10.20.0.1 set the role of vera to moderator (was viewer) as adam (admin)",
        "web: 10.20.0.1 gave newbie a new start password as adam (admin)",
        "web: 10.20.0.1 removed the account newbie (moderator) as adam (admin)",
        "web: 10.20.0.4 set the role of adam to moderator (was admin) as owner",
        r#"web: 10.20.0.1 may not "add" accounts as adam (admin)"#,
        "web: 10.20.0.2 may not change the accounts as mona (moderator)",
    ] {
        assert!(log.contains(line), "{line} in {log}");
    }
}

/// A start password lets its account choose a password and sign out, nothing else; the new password ends every
/// sign-in of the old one and gives this one a new key.
#[test]
fn a_start_password_is_changed_at_the_first_sign_in() {
    let s = site("first", TOKEN, vec![]);
    let owner = bearer(TOKEN);
    let start = password_of(&users_post(s.web, "10.21.0.9", &owner, "add vera moderator").body);
    let from = "10.21.0.1";
    let a = login(s.web, from, "vera", &start);
    assert!(a.status == 200 && a.body.ends_with(r#""me":{"name":"vera","role":"moderator","change":true}}"#), "{}", a.body);
    let (one, two) = (bearer(&key_of(&a.body)), sign_in(s.web, "10.21.0.2", "vera", &start));
    let refused = r#"{"ok":false,"text":"choose a password of your own first","change":true}"#;
    for (method, path, body) in [("GET", "/api/admin", ""), ("POST", "/api/admin", "say hi"), ("GET", "/api/users", ""), ("POST", "/api/users", "add x1 viewer")] {
        let a = call(s.web, from, method, path, Some(&one), body);
        assert_eq!((a.status, a.body.as_str()), (403, refused), "{method} {path}");
    }
    // what is not a new password
    let tries = [
        (start.as_str(), "short", 400, "the new password: 5 characters; 10 to 128"),
        (start.as_str(), "VERA", 400, "the new password: 4 characters; 10 to 128"),
        (start.as_str(), start.as_str(), 400, "the new password is the one there is now"),
        ("not-the-start-password", "vera's own password", 403, "that is not the password now"),
    ];
    for (old, new, status, text) in tries {
        let a = new_password(s.web, from, &one, old, new);
        assert!(a.status == status && a.body.contains(text), "{new}: {} {}", a.status, a.body);
    }
    assert_eq!(new_password(s.web, from, &owner, &start, "vera's own password").status, 400, "the owner token has none");
    assert_eq!(new_password(s.web, from, "Bearer x", &start, "vera's own password").status, 401);
    assert_eq!(call(s.web, from, "POST", "/api/password", Some(&one), "no line break").status, 400);
    // the right one
    let a = new_password(s.web, from, &one, &start, "vera's own password");
    assert!(a.status == 200 && a.body.ends_with(r#""me":{"name":"vera","role":"moderator","change":false}}"#), "{}", a.body);
    let three = bearer(&key_of(&a.body));
    // every key of the start password is over, the new one is a moderator's
    assert_eq!((call(s.web, from, "GET", "/api/admin", Some(&one), "").status, call(s.web, from, "GET", "/api/admin", Some(&two), "").status), (401, 401));
    let a = call(s.web, from, "GET", "/api/admin", Some(&three), "");
    assert!(a.status == 200 && a.body.contains(r#""banned":["#), "{}", a.body);
    assert_eq!(login(s.web, "10.21.0.3", "vera", &start).status, 401);
    sign_in(s.web, "10.21.0.3", "vera", "vera's own password");
    assert_eq!(s.users.find("vera").unwrap().change, None);
    assert!(log_of(&s).contains("web: vera chose a new password from 10.21.0.1"));
    // a wrong password now counts like a wrong sign-in: the address has had one of its five
    for _ in 0..4 {
        assert_eq!(new_password(s.web, from, &three, "a wrong guess here", "another password").status, 403);
    }
    assert_eq!(new_password(s.web, from, &three, "vera's own password", "another password").status, 429);
}

/// A start password signs nobody in once it is seven days old; a reset gives a new one.
#[test]
fn a_start_password_works_for_seven_days() {
    let now = unix_now();
    let mut olga = account("olga", Role::Viewer, "olga's start password");
    olga.change = Some(now - 7 * 24 * 3600 - 60);
    let mut fred = account("fred", Role::Viewer, "fred's start password");
    fred.change = Some(now - 6 * 24 * 3600);
    let s = site("week", TOKEN, vec![olga, fred]);
    let a = login(s.web, "10.22.0.1", "olga", "olga's start password");
    assert_eq!((a.status, a.body.as_str()), (403, r#"{"ok":false,"text":"this start password is more than 7 days old: ask an admin for a new one","change":false}"#));
    // only who knows it is told: a wrong one is a wrong one
    assert_eq!(login(s.web, "10.22.0.1", "olga", "a wrong password").status, 401);
    assert!(login(s.web, "10.22.0.2", "fred", "fred's start password").body.contains(r#""change":true"#));
    let list = users_list(s.web, "10.22.0.9", &bearer(TOKEN)).body;
    assert!(list.contains(r#"{"name":"olga","role":"viewer","change":true,"expired":true,"#) && list.contains(r#"{"name":"fred","role":"viewer","change":true,"expired":false,"#), "{list}");
    let start = password_of(&users_post(s.web, "10.22.0.9", &bearer(TOKEN), "reset olga").body);
    assert_eq!(login(s.web, "10.22.0.1", "olga", &start).status, 200);
    assert!(log_of(&s).contains("web: olga tried a start password more than 7 days old from 10.22.0.1"));
}

/// A reset or a removal ends the account's sign-ins, and a new account of the same name brings none back.
#[test]
fn a_reset_or_a_removal_ends_the_sign_ins() {
    let s = site("ends", TOKEN, vec![account("vera", Role::Viewer, "vera's password")]);
    let owner = bearer(TOKEN);
    let from = "10.23.0.1";
    let key = sign_in(s.web, from, "vera", "vera's password");
    let get = |auth: &str| call(s.web, from, "GET", "/api/admin", Some(auth), "").status;
    assert_eq!(get(&key), 200);
    let start = password_of(&users_post(s.web, "10.23.0.9", &owner, "reset vera").body);
    assert_eq!(get(&key), 401);
    assert!(users_list(s.web, "10.23.0.9", &owner).body.contains(r#""change":true,"expired":false,"sessions":0,"#));
    assert_eq!(login(s.web, from, "vera", "vera's password").status, 401);
    let key2 = sign_in(s.web, from, "vera", &start);
    assert!(users_list(s.web, "10.23.0.9", &owner).body.contains(r#""sessions":1,"#));
    assert_eq!(users_post(s.web, "10.23.0.9", &owner, "del vera").status, 200);
    assert_eq!(new_password(s.web, from, &key2, &start, "vera's new password").status, 401);
    // made again, same name: the old keys are nobody's
    users_post(s.web, "10.23.0.9", &owner, "add vera viewer");
    assert_eq!((get(&key), get(&key2)), (401, 401));
    assert_eq!(new_password(s.web, from, &key2, &start, "vera's new password").status, 401);
}

/// Two `add`s of one name at once make one account; the others are told it is there.
#[test]
fn adds_of_one_name_at_once_make_one_account() {
    let s = site("race", TOKEN, vec![]);
    let web = s.web;
    let threads: Vec<_> = (0..6).map(|n| std::thread::spawn(move || users_post(web, &format!("10.24.0.{n}"), &bearer(TOKEN), &format!("add {} viewer", if n % 2 == 0 { "vera" } else { "VERA" })).status)).collect();
    let mut codes: Vec<u16> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    codes.sort();
    assert_eq!(codes, [200, 409, 409, 409, 409, 409]);
    assert_eq!(s.users.snapshot().len(), 1);
    assert_eq!(motor_net::users::load(s.users.path()).unwrap().len(), 1);
}

/// A file that cannot be written changes nothing: not the accounts, not the sign-ins.
#[test]
fn a_failed_write_changes_nothing() {
    let s = site("nowrite", TOKEN, vec![account("vera", Role::Viewer, "vera's password")]);
    let owner = bearer(TOKEN);
    let vera = sign_in(s.web, "10.25.0.1", "vera", "vera's password");
    let (file, before) = (std::fs::read_to_string(s.users.path()).unwrap(), s.users.snapshot());
    // the temporary file the store writes first cannot be made: a folder is in its place
    let mut tmp = s.users.path().as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::create_dir(&tmp).unwrap();
    for line in ["add mona moderator", "role vera moderator", "reset vera", "del vera"] {
        let a = users_post(s.web, "10.25.0.9", &owner, line);
        assert_eq!((a.status, a.body.as_str()), (500, r#"{"ok":false,"text":"the accounts could not be saved; nothing changed (the server's log says why)"}"#), "{line}");
    }
    assert_eq!(new_password(s.web, "10.25.0.1", &vera, "vera's password", "vera's new password").status, 500);
    assert_eq!((std::fs::read_to_string(s.users.path()).unwrap(), s.users.snapshot()), (file, before));
    assert_eq!(call(s.web, "10.25.0.1", "GET", "/api/admin", Some(&vera), "").status, 200, "the sign-in goes on");
    assert!(log_of(&s).contains("web: the accounts did not change: cannot write"));
    std::fs::remove_dir(&tmp).unwrap();
    assert_eq!(users_post(s.web, "10.25.0.9", &owner, "add mona moderator").status, 200);
}

/// Start passwords, chosen passwords, hashes and keys are in no log line and the file has only hashes.
#[test]
fn account_edits_log_no_password_no_hash_and_no_key() {
    let s = site("quiet", TOKEN, vec![]);
    let owner = bearer(TOKEN);
    let start = password_of(&users_post(s.web, "10.26.0.9", &owner, "add vera moderator").body);
    let key = sign_in(s.web, "10.26.0.1", "vera", &start);
    let a = new_password(s.web, "10.26.0.1", &key, &start, "Vera-own-S3cret!");
    let key2 = key_of(&a.body);
    let start2 = password_of(&users_post(s.web, "10.26.0.9", &owner, "reset vera").body);
    let log = log_of(&s);
    for secret in [start.as_str(), start2.as_str(), "Vera-own-S3cret!", "$argon2", "mhs_", &key[7..], &key2[4..], TOKEN] {
        assert!(!log.contains(secret), "{secret} in {log}");
    }
    let file = std::fs::read_to_string(s.users.path()).unwrap();
    assert!(file.contains("vera moderator $argon2id$") && !file.contains(&start) && !file.contains(&start2) && !file.contains("S3cret"), "{file}");
}

// ---- #568: sign-in and limits hardening ----

/// Point 1: wrong passwords for a name, from wherever, do not keep its account out from where it signed in before.
#[test]
fn a_known_address_signs_in_while_the_name_is_spent() {
    let s = site("known", TOKEN, vec![account("adam", Role::Admin, "adam's password")]);
    let home = "10.20.0.1";
    sign_in(s.web, home, "adam", "adam's password");
    // somebody spends the name's ten wrong tries, from ten addresses
    for n in 0..10 {
        assert_eq!(login(s.web, &format!("10.20.1.{n}"), "adam", "a guess").status, 401, "{n}");
    }
    let a = login(s.web, "10.20.2.1", "adam", "adam's password");
    assert_eq!((a.status, a.body.as_str()), (429, r#"{"ok":false,"text":"too many wrong passwords; wait"}"#), "a new address waits");
    // from home adam gets in, also into the password change, which checks the password too
    let key = sign_in(s.web, home, "adam", "adam's password");
    let a = unbusy(|| new_password(s.web, home, &key, "adam's password", "adam's new password"));
    assert_eq!(a.status, 200, "{}", a.body);
    // home still has its own count of wrong tries
    for _ in 0..5 {
        assert_eq!(login(s.web, home, "adam", "a guess").status, 401);
    }
    assert_eq!(login(s.web, home, "adam", "adam's new password").status, 429);
}

/// Point 2: signing in with the right password in a loop, from one address or to one account, is limited too; and
/// strangers who use up the server's password checks do not use up those of a known place.
#[test]
fn sign_ins_are_limited_per_address_and_per_account() {
    let names = ["vera", "mona", "lena", "otto"];
    let s = site("starts", "", names.iter().map(|n| account(n, Role::Viewer, &format!("{n}'s password"))).collect());
    let pw = |n: &str| format!("{n}'s password");
    let too_many = r#"{"ok":false,"text":"too many sign-ins; wait"}"#;
    let otto_home = "10.21.1.2";
    sign_in(s.web, otto_home, "otto", &pw("otto"));
    // strangers use up the server's four checks a second (one name each, so no name's limit is in the way) ...
    let mut busy = false;
    for n in 0..40 {
        let a = call(s.web, &format!("10.21.2.{n}"), "POST", "/api/login", Some("Login"), &format!("ghost{n}\nnot a password"));
        assert!(matches!(a.status, 401 | 503), "{} {}", a.status, a.body);
        if a.status == 503 {
            busy = true;
            break;
        }
    }
    assert!(busy, "the strangers never used the checks up");
    // ... and otto, from where he signed in before, is checked at once
    let a = call(s.web, otto_home, "POST", "/api/login", Some("Login"), &format!("otto\n{}", pw("otto")));
    assert_eq!(a.status, 200, "{}", a.body);
    // one account: five good sign-ins, from five addresses, then it waits, from anywhere
    for n in 0..5 {
        sign_in(s.web, &format!("10.21.0.{n}"), "vera", &pw("vera"));
    }
    let a = login(s.web, "10.21.0.9", "vera", &pw("vera"));
    assert_eq!((a.status, a.body.as_str()), (429, too_many));
    // one address: ten sign-ins of two accounts, then it waits, for a third account too
    let from = "10.21.1.1";
    for name in ["mona", "lena"] {
        for _ in 0..5 {
            sign_in(s.web, from, name, &pw(name));
        }
    }
    let a = login(s.web, from, "otto", &pw("otto"));
    assert_eq!((a.status, a.body.as_str()), (429, too_many));
}

/// Point 3: an account's commands are limited, failed ones too, so a moderator cannot turn the page's log over.
#[test]
fn an_account_sends_only_so_many_commands() {
    let s = site("commands", TOKEN, vec![account("mona", Role::Moderator, "mona's password"), account("adam", Role::Admin, "adam's password")]);
    let mona = sign_in(s.web, "10.22.0.1", "mona", "mona's password");
    let t0 = Instant::now();
    let codes: Vec<Answer> = (0..20).map(|_| call(s.web, "10.22.0.1", "POST", "/api/admin", Some(&mona), "kick 9999")).collect();
    let passed = codes.iter().filter(|a| a.status == 400).count();
    assert!(codes[..10].iter().all(|a| a.status == 400) && passed <= 11 + t0.elapsed().as_secs() as usize / 2, "{passed} in {:?}", t0.elapsed());
    let refused = codes.iter().find(|a| a.status != 400).expect("one that was too many");
    assert_eq!((refused.status, refused.body.as_str()), (429, r#"{"ok":false,"text":"too many commands; wait"}"#));
    let log = s.server.recent_log().iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n");
    assert_eq!(log.matches("as mona (moderator)").count(), passed, "{log}");
    // an admin's account edits count the same way, the ones that are made
    let adam = sign_in(s.web, "10.22.0.2", "adam", "adam's password");
    for _ in 0..5 {
        assert_eq!(users_post(s.web, "10.22.0.2", &adam, "role nobody viewer").status, 400, "not made, not counted");
    }
    let codes: Vec<u16> = (0..12).map(|n| users_post(s.web, "10.22.0.2", &adam, ["role mona viewer", "role mona moderator"][n % 2]).status).collect();
    assert!(codes[..10].iter().all(|&c| c == 200) && codes[10..].contains(&429), "{codes:?}");
    // the owner token is not counted
    for n in 0..20 {
        assert_eq!(call(s.web, "10.22.0.3", "POST", "/api/admin", Some(&bearer(TOKEN)), "kick 9999").status, 400, "{n}");
    }
}

/// Point 4: wrong tokens from more addresses than the table holds do not keep the owner out from where the token
/// was right before, and they do not flood the log.
#[test]
fn a_full_wrong_token_table_does_not_lock_the_owner_out() {
    let s = site("table", TOKEN, vec![]);
    let (owner, wrong) = (bearer(TOKEN), bearer(WRONG_TOKEN));
    let home = "10.23.0.1";
    assert_eq!(call(s.web, home, "GET", "/api/admin", Some(&owner), "").status, 200);
    // from six threads, so that the server's accept loop is never idle and the whole flood takes seconds, not the
    // 30 s after which a bucket is full again and forgotten
    let t0 = Instant::now();
    let web = s.web;
    let flood: Vec<_> = (0..6u32)
        .map(|t| {
            let wrong = wrong.clone();
            std::thread::spawn(move || {
                let mut n = t;
                while n < motor_net::limit::ADDR_TABLE as u32 + 200 {
                    let from = std::net::Ipv4Addr::from(0x0b00_0000 + n).to_string();
                    // a slot is given back just after its answer: a 503 is asked again
                    let a = unbusy(|| call(web, &from, "GET", "/api/admin", Some(&wrong), ""));
                    assert!(matches!(a.status, 401 | 429), "{} {}", a.status, a.body);
                    n += 6;
                }
            })
        })
        .collect();
    flood.into_iter().for_each(|t| t.join().unwrap());
    let secs = t0.elapsed().as_secs() as usize;
    assert!(secs < 25, "the flood took {secs} s");
    std::thread::sleep(Duration::from_millis(1100));
    // the table is full and its shared bucket spent: a new address waits, even with the right token ...
    let a = call(s.web, "10.23.0.2", "GET", "/api/admin", Some(&owner), "");
    assert_eq!((a.status, a.body.as_str()), (429, r#"{"ok":false,"text":"too many wrong tokens; wait"}"#));
    // ... the owner's own address does not
    assert_eq!(call(s.web, home, "GET", "/api/admin", Some(&owner), "").status, 200);
    // thirty lines, then about one a second, each saying how many it stands for
    let log = s.server.recent_log().iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("\n");
    let lines = log.matches("web: a wrong admin token from").count();
    assert!((30..=32 + secs).contains(&lines), "{lines} lines in {secs} s");
    assert!(log.contains("more wrong tries not logged)"), "{log}");
}

/// Connections that have sent nothing yet: each holds a request slot until the server's read gives up (2 s).
fn idle(web: SocketAddr, n: usize) -> Vec<TcpStream> {
    let held: Vec<TcpStream> = (0..n).map(|_| TcpStream::connect(web).unwrap()).collect();
    // the accept loop looks every 20 ms
    std::thread::sleep(Duration::from_millis(250));
    held
}

#[test]
fn one_address_cannot_hold_every_request_slot() {
    let (_server, web) = server(TOKEN);
    let held = idle(web, 4);
    let a = request(web, "GET", "/api/status", None, "");
    assert_eq!((a.status, a.body.as_str()), (503, "503 busy, try again\n"), "the fifth from one address");
    // given back when they end
    drop(held);
    let t0 = Instant::now();
    loop {
        let a = request(web, "GET", "/api/status", None, "");
        if a.status == 200 {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(3), "the slots never came back: {}", a.status);
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_proxys_own_address_may_hold_more_than_four_slots() {
    let site = site("proxy_slots", TOKEN, Vec::new());
    let held = idle(site.web, 6);
    let a = call(site.web, "198.51.100.1", "GET", "/api/status", None, "");
    assert_eq!(a.status, 200, "{}", a.body);
    drop(held);
}

fn status_under(web: SocketAddr, host: Option<&str>) -> Answer {
    let host = host.map(|h| format!("Host: {h}\r\n")).unwrap_or_default();
    raw(web, format!("GET /api/status HTTP/1.1\r\n{host}\r\n").as_bytes())
}

#[test]
fn a_request_for_a_name_the_server_does_not_know_is_421() {
    let (_server, web) = server_named(TOKEN, None, &["status.example.org"]);
    let a = status_under(web, Some("evil.example"));
    assert_eq!(a.status, 421, "{}", a.body);
    assert!(a.body.contains("WebHosts") && !a.body.contains("evil"), "{}", a.body);
    assert_eq!(status_under(web, Some("evil.example:16080")).status, 421);
    // not even the API of the page is reached
    let a = raw(web, b"POST /api/admin HTTP/1.1\r\nHost: evil.example\r\nAuthorization: Bearer x\r\nContent-Length: 0\r\n\r\n");
    assert_eq!(a.status, 421, "{}", a.body);
    assert_eq!(status_under(web, None).status, 400, "no Host");
    for ok in ["127.0.0.1", "127.0.0.1:16080", "localhost:16080", "[::1]", "[::1]:16080", "status.example.org", "Status.Example.org.:443"] {
        let a = status_under(web, Some(ok));
        assert_eq!(a.status, 200, "{ok}: {}", a.body);
    }
}

#[test]
fn without_names_only_addresses_and_localhost_are_answered() {
    let (_server, web) = server(TOKEN);
    assert_eq!(status_under(web, Some("status.example.org")).status, 421);
    assert_eq!(status_under(web, Some("localhost")).status, 200);
    // the 421 is a line of the log without the name that was asked for
    let (_server, web) = server(TOKEN);
    let _ = status_under(web, Some("secret-name.example"));
    let a = request(web, "GET", "/api/admin", Some(TOKEN), "");
    assert!(a.body.contains("WebHosts") && !a.body.contains("secret-name"), "{}", a.body);
}

/// #634: the Server Settings are the owner token's alone. A save changes only the lines of its keys, the live ones
/// reach the running server, the token never comes out, and a mistake anywhere writes nothing.
#[test]
fn the_owner_changes_the_settings_file_and_the_running_server() {
    let cfg = Dir::new("settings-cfg");
    let path = cfg.0.join("motorhead-server.cfg");
    let text = "# my server\r\nName Old name\r\n\r\n# timing\r\nSeatTimeout 30\r\nLogLevel normal\r\nWebPort 16080\r\n";
    std::fs::write(&path, text).unwrap();
    let mut current = Settings::parse(text, Some(&cfg.0)).unwrap();
    current.set("WebToken", TOKEN).unwrap();
    current.set("MaxSessions", "9").unwrap();
    let file = SettingsFile { path: path.clone(), current, from_flags: vec![Settings::canon("--max-sessions")] };
    let s = site_full("settings", TOKEN, vec![account("adam", Role::Admin, "adam's password")], Cost::TEST, true, Some(file));
    let owner = bearer(TOKEN);
    let adam = sign_in(s.web, "10.6.0.1", "adam", "adam's password");
    // nobody, and an admin account, get nothing
    assert_eq!(call(s.web, "10.6.0.2", "GET", "/api/settings", None, "").status, 401);
    for method in ["GET", "POST"] {
        let a = call(s.web, "10.6.0.1", method, "/api/settings", Some(&adam), "Name x");
        assert_eq!(a.status, 403, "{method} {}", a.body);
        assert!(a.body.contains("only the owner token"), "{}", a.body);
    }
    // the owner sees every key, the token only as "set"
    let a = call(s.web, "10.6.0.3", "GET", "/api/settings", Some(&owner), "");
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(!a.body.contains(TOKEN), "the token came out: {}", a.body);
    assert!(a.body.contains(r#"{"name":"WebToken","group":"The web interface","#) && a.body.contains(r#""value":"set","edit":"read-only""#), "{}", a.body);
    assert!(a.body.contains(r#""name":"MaxSessions","#) && a.body.contains(r#""value":"9","edit":"live","choices":[],"flag":true}"#), "{}", a.body);
    assert!(a.body.contains(r#""choices":["quiet","normal","verbose"]"#) && a.body.contains(r#""exists":true"#), "{}", a.body);
    assert_eq!(a.body.matches(r#"{"name":"#).count(), 50, "{}", a.body);
    // mistakes: a read-only key, a bad value, an unknown key; the file stays as it was
    for (body, key) in [("WebPort 1", "WebPort"), ("SeatTimeout 3\nName Fine", "SeatTimeout"), ("Nope 1", ""), ("Name a\nname b", "Name")] {
        let a = call(s.web, "10.6.0.3", "POST", "/api/settings", Some(&owner), body);
        assert_eq!(a.status, 400, "{body}: {}", a.body);
        assert!(a.body.contains(&format!(r#""key":"{key}""#)), "{body}: {}", a.body);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "{body}");
    }
    let a = call(s.web, "10.6.0.3", "POST", "/api/settings", Some(&owner), "Daily On");
    assert!(a.status == 400 && a.body.contains("needs DailyDir"), "{}", a.body);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    // the same values change nothing
    let a = call(s.web, "10.6.0.3", "POST", "/api/settings", Some(&owner), "Name Old name");
    assert!(a.status == 200 && a.body.contains("nothing changed"), "{}", a.body);
    // a save: only those lines, the rest kept with its line ends; a key the file had not goes at the end
    let a = call(s.web, "10.6.0.3", "POST", "/api/settings", Some(&owner), "Name New name\nSeatTimeout 12.5\nLogLevel quiet\nMaxSessions 4");
    assert_eq!(a.status, 200, "{}", a.body);
    assert!(a.body.contains(r#""live":["Name","SeatTimeout","MaxSessions"],"restart":["LogLevel"],"flags":["MaxSessions"]"#), "{}", a.body);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "# my server\r\nName New name\r\n\r\n# timing\r\nSeatTimeout 12.5\r\nLogLevel quiet\r\nWebPort 16080\r\n\r\n# ---- Set from the web page ----\r\nMaxSessions 4\r\n"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "it may hold the token");
    }
    // the running server took the live keys
    wait_for(&s.server, |x| x.name == "New name" && x.max_sessions == 4);
    assert!(log_of(&s).contains("changed the settings as owner: Name, SeatTimeout, LogLevel, MaxSessions"), "{}", log_of(&s));
    // and the page shows what it runs with now
    let a = call(s.web, "10.6.0.3", "GET", "/api/settings", Some(&owner), "");
    assert!(a.body.contains(r#""value":"12.5","edit":"live""#) && a.body.contains(r#""value":"quiet","edit":"restart""#), "{}", a.body);
}
