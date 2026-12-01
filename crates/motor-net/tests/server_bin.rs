//! The real `motorhead-server` program (#7 phase 6b): its config file and flags, the message of the day, a ban that
//! survives a restart, and the goodbye when it is stopped. A player here is a `Client` on a real socket.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use motor_net::client::{Client, Event, Identity};
use motor_net::proto::*;
use motor_net::transport::LinkOptions;

const BIN: &str = env!("CARGO_BIN_EXE_motorhead-server");

/// A folder of the test's own, gone with it.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let d = std::env::temp_dir().join(format!("motor-net-bin-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }

    fn sub(&self, name: &str) -> PathBuf {
        let d = self.0.join(name);
        fs::create_dir_all(&d).unwrap();
        d
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A running program: its log (stderr) as it comes, its console (stdin).
struct Running {
    child: Child,
    stdin: Option<ChildStdin>,
    log: Receiver<String>,
    seen: Vec<String>,
    addr: SocketAddr,
}

impl Running {
    /// Start the program in `cwd`; returns when it says where it listens.
    fn start(args: &[&str], cwd: &Path) -> Running {
        let mut child = Command::new(BIN).args(args).current_dir(cwd).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().expect("start motorhead-server");
        let stderr = child.stderr.take().unwrap();
        let (tx, log) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let stdin = child.stdin.take();
        let mut r = Running { child, stdin, log, seen: Vec::new(), addr: "0.0.0.0:0".parse().unwrap() };
        let line = r.wait_for("listens on UDP ");
        let at = line.split("listens on UDP ").nth(1).unwrap();
        r.addr = at.split_whitespace().next().unwrap().parse().unwrap_or_else(|e| panic!("the address in {line:?}: {e}"));
        r
    }

    /// The first log line from here on that holds `needle` (10 s at most).
    fn wait_for(&mut self, needle: &str) -> String {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            match self.log.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(line) => {
                    self.seen.push(line.clone());
                    if line.contains(needle) {
                        return line;
                    }
                }
                Err(RecvTimeoutError::Timeout) => panic!("no log line with {needle:?}; the log so far:\n{}", self.seen.join("\n")),
                Err(RecvTimeoutError::Disconnected) => panic!("the program ended without a line with {needle:?}; the log:\n{}", self.seen.join("\n")),
            }
        }
    }

    /// A console command.
    fn type_line(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("the console is open");
        writeln!(stdin, "{line}").unwrap();
        stdin.flush().unwrap();
    }

    /// The program ends by itself within `secs`; its exit code.
    fn exit_code(&mut self, secs: u64) -> Option<i32> {
        let until = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < until {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn player(addr: SocketAddr, name: &str) -> (Client, Instant) {
    (Client::connect(addr, Identity::new(name, [1, 2, 3]), LinkOptions::default()).expect("a client"), Instant::now())
}

/// Poll the client until `found` takes one of its events (10 s at most); everything it got, the match last.
fn poll_for(c: &mut Client, t0: Instant, mut found: impl FnMut(&Event) -> bool) -> Vec<Event> {
    let mut got = Vec::new();
    while t0.elapsed() < Duration::from_secs(10) {
        for e in c.poll(t0.elapsed().as_millis() as u64) {
            let hit = found(&e);
            got.push(e);
            if hit {
                return got;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the event never came; got {got:?}");
}

fn create_room() -> ClientMsg {
    ClientMsg::CreateSession { name: "room".into(), password: String::new(), track: 2, laps: 3, min_players: 2, car: 1, strict: false, extra_cars: true, weather: WeatherPick::Dry }
}

#[test]
fn the_config_file_greets_the_players_and_a_ban_survives_a_restart() {
    let dir = TempDir::new("config");
    // the program runs in another folder than its config file: a relative BanFile belongs to the file's folder
    let (conf, work) = (dir.sub("conf"), dir.sub("work"));
    let cfg = conf.join("server.cfg");
    fs::write(&cfg, "# a test\nPort 0\nBind 127.0.0.1\nName Config test\nMotd Hello from the config // really\nBanFile bans.txt\nWebUsers users.txt\nMaxPerAddress 5\nSeatTimeout 10\n").unwrap();
    let args = ["--config", cfg.to_str().unwrap()];

    let mut s = Running::start(&args, &work);
    let line = s.wait_for("settings: ");
    assert!(line.contains("server.cfg"), "{line}");
    // the web accounts file (#566) is made beside the config file too, readable by the server only
    let line = s.wait_for("web account");
    assert!(line.contains("0 web accounts in ") && line.contains("users.txt"), "{line}");
    assert!(conf.join("users.txt").is_file() && !work.join("users.txt").exists());
    #[cfg(unix)]
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(conf.join("users.txt")).unwrap().permissions()) & 0o777, 0o600);
    let line = s.wait_for("banned address");
    assert!(line.contains("0 banned addresses in ") && line.contains("bans.txt"), "{line}");
    assert!(conf.join("bans.txt").is_file() && !work.join("bans.txt").exists(), "the ban file is made beside the config file");
    let (mut ann, t0) = player(s.addr, "Ann");
    let got = poll_for(&mut ann, t0, |e| matches!(e, Event::Connected { .. }));
    assert_eq!(got.last(), Some(&Event::Connected { player: 1, server_name: "Config test".into() }));
    // the room, then the message of the day
    ann.send(create_room());
    let got = poll_for(&mut ann, t0, |e| matches!(e, Event::Msg(ServerMsg::Chat { .. })));
    let chat = ServerMsg::Chat { from: None, text: "Hello from the config // really".into() };
    assert_eq!(got.last(), Some(&Event::Msg(chat)));
    assert!(got.iter().any(|e| matches!(e, Event::Msg(ServerMsg::Room(_)))), "the room came first: {got:?}");

    // a ban from the console: the player is thrown out and the address is in the file
    s.type_line("ban 127.0.0.1");
    s.wait_for("admin: banned 127.0.0.1");
    poll_for(&mut ann, t0, |e| *e == Event::Disconnected(Reason::Banned));
    let listed = fs::read_to_string(conf.join("bans.txt")).unwrap();
    assert!(listed.lines().any(|l| l == "127.0.0.1"), "{listed}");
    s.type_line("quit");
    assert_eq!(s.exit_code(10), Some(0));

    // the next run knows the ban; a flag wins over the file
    let mut again = args.to_vec();
    again.extend(["--name", "Flag wins"]);
    let mut s = Running::start(&again, &work);
    let line = s.wait_for("banned address");
    assert!(line.contains("1 banned address in "), "{line}");
    let (mut bob, t0) = player(s.addr, "Bob");
    let until = Instant::now() + Duration::from_millis(2500);
    while Instant::now() < until {
        assert!(bob.poll(t0.elapsed().as_millis() as u64).is_empty() && !bob.is_connected(), "a banned address gets no answer");
        std::thread::sleep(Duration::from_millis(10));
    }
    // the ban is lifted: the player that was asking all along gets in
    s.type_line("unban 127.0.0.1");
    let got = poll_for(&mut bob, t0, |e| matches!(e, Event::Connected { .. }));
    assert_eq!(got.last(), Some(&Event::Connected { player: 1, server_name: "Flag wins".into() }));
    let listed = fs::read_to_string(conf.join("bans.txt")).unwrap();
    assert!(!listed.lines().any(|l| l == "127.0.0.1"), "{listed}");
    s.type_line("quit");
    assert_eq!(s.exit_code(10), Some(0));
}

/// SIGTERM, which is what `systemctl stop` sends, ends the program with the goodbye. (Ctrl-C and SIGHUP do the same, but
/// a signal that was ignored where the test runs, as in a background job, stays ignored in the program: those two are
/// tried by hand.)
#[cfg(unix)]
#[test]
fn sigterm_tells_the_players_the_server_is_closing() {
    let dir = TempDir::new("sigterm");
    let mut s = Running::start(&["--port", "0", "--bind", "127.0.0.1", "--name", "Signal test", "--log-level", "quiet"], &dir.0);
    // no console, as under systemd: the input is closed and the program goes on
    drop(s.stdin.take());
    let (mut ann, t0) = player(s.addr, "Ann");
    poll_for(&mut ann, t0, |e| matches!(e, Event::Connected { .. }));
    std::thread::sleep(Duration::from_millis(300));
    assert!(s.child.try_wait().unwrap().is_none(), "it does not stop with its console");
    let asked = Instant::now();
    let status = Command::new("kill").args(["-TERM", &s.child.id().to_string()]).status().expect("kill");
    assert!(status.success());
    // at once, not after the ten seconds of silence that would end the connection
    poll_for(&mut ann, t0, |e| *e == Event::Disconnected(Reason::ServerClosed));
    assert!(asked.elapsed() < Duration::from_secs(3), "the goodbye took {:?}", asked.elapsed());
    s.wait_for("stopping: SIGTERM");
    s.wait_for("stopped");
    assert_eq!(s.exit_code(5), Some(0));
}

#[test]
fn a_bad_setting_stops_the_program_and_names_the_line() {
    let dir = TempDir::new("bad");
    let cfg = dir.0.join("server.cfg");
    fs::write(&cfg, "Port 16000\nProt 1\n").unwrap();
    let run = |args: &[&str]| Command::new(BIN).args(args).current_dir(&dir.0).stdin(Stdio::null()).output().expect("run");
    let out = run(&["--config", cfg.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(err.contains("server.cfg: line 2: unknown key \"Prot\"; the keys are Port, Bind, Name"), "{err}");
    // a flag with a value that cannot be used, an option nobody knows, a config file that is not there
    let err = String::from_utf8_lossy(&run(&["--port", "sixteen"]).stderr).into_owned();
    assert!(err.contains("--port: Port: \"sixteen\" is not a whole number from 0 to 65535"), "{err}");
    let out = run(&["--prot", "1"]);
    assert!(out.status.code() == Some(2) && String::from_utf8_lossy(&out.stderr).contains("unknown option --prot"));
    let out = run(&["--config", dir.0.join("none.cfg").to_str().unwrap()]);
    assert!(out.status.code() == Some(2) && String::from_utf8_lossy(&out.stderr).contains("cannot read "));
    // a ban file that cannot be understood is not replaced by an empty list: the program does not start
    let bans = dir.0.join("bans.txt");
    fs::write(&bans, "203.0.113.7\nnonsense\n").unwrap();
    let out = run(&["--port", "0", "--ban-file", bans.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.code() == Some(1) && err.contains("cannot read the ban file") && err.contains("line 2: \"nonsense\""), "{err}");
    assert_eq!(fs::read_to_string(&bans).unwrap(), "203.0.113.7\nnonsense\n", "the file is left as it was");
    // a web accounts file likewise (#566), and the file is left as it was
    let users = dir.0.join("users.txt");
    fs::write(&users, "alice admin not-a-hash\n").unwrap();
    let out = run(&["--port", "0", "--web-users", users.to_str().unwrap()]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.code() == Some(1) && err.contains("cannot use the web accounts file") && err.contains("line 1: alice: hash: not a password hash"), "{err}");
    assert_eq!(fs::read_to_string(&users).unwrap(), "alice admin not-a-hash\n");
    // one that cannot be written (its folder is not there)
    let out = run(&["--port", "0", "--web-users", dir.0.join("none").join("users.txt").to_str().unwrap()]);
    assert!(out.status.code() == Some(1) && String::from_utf8_lossy(&out.stderr).contains("cannot write "), "{}", String::from_utf8_lossy(&out.stderr));
    // and the program says what it is
    let out = run(&["--version"]);
    assert!(String::from_utf8_lossy(&out.stdout).starts_with(&format!("motorhead-server {} (protocol {PROTO})", motor_version::DISPLAY)));
}

/// One HTTP request to the program's web interface: the status and the body.
fn http(web: SocketAddr, method: &str, path: &str, headers: &[&str], body: &str) -> (u16, String) {
    use std::io::Read;
    let mut s = std::net::TcpStream::connect(web).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let extra: String = headers.iter().map(|h| format!("{h}\r\n")).collect();
    s.write_all(format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{extra}Content-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).unwrap();
    let mut got = String::new();
    s.read_to_string(&mut got).unwrap();
    let (head, body) = got.split_once("\r\n\r\n").expect("a head");
    (head[9..12].parse().unwrap(), body.to_owned())
}

/// #566: the real program reads its accounts file, lets an account sign in to the web interface and act by its
/// role, believes its proxy about where a request comes from, and names both in its log.
#[test]
fn an_account_signs_in_to_the_programs_web_interface() {
    use motor_net::users::{Cost, Hasher};
    let dir = TempDir::new("accounts");
    let users = dir.0.join("users.txt");
    fs::write(&users, format!("mona moderator {}\n", Hasher::new(Cost::TEST).unwrap().hash("mona's password").unwrap())).unwrap();
    // a free TCP port for the page (0 would be "off")
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port().to_string();
    let mut s = Running::start(&["--port", "0", "--bind", "127.0.0.1", "--web-port", &port, "--web-users", users.to_str().unwrap(), "--web-proxy", "127.0.0.1"], &dir.0);
    let line = s.wait_for("web interface on http://");
    assert!(line.contains("(admin actions on: the accounts, no WebToken)"), "{line}");
    s.wait_for("X-Forwarded-For is believed from the proxy at 127.0.0.1");
    assert!(s.wait_for("web account").contains("1 web account in "));
    let web: SocketAddr = format!("127.0.0.1:{port}").parse().unwrap();
    let from = "X-Forwarded-For: 203.0.113.5";

    // nobody yet
    assert_eq!(http(web, "GET", "/api/admin", &[from], "").0, 401);
    assert_eq!(http(web, "POST", "/api/admin", &[from], "say hi").0, 401);
    assert_eq!(http(web, "POST", "/api/login", &[from, "Authorization: Login"], "mona\nnot her password").0, 401);
    s.wait_for("web: a wrong password for mona from 203.0.113.5");
    // signed in: a moderator's view and a moderator's commands
    let (status, body) = http(web, "POST", "/api/login", &[from, "Authorization: Login"], "mona\nmona's password");
    assert_eq!(status, 200, "{body}");
    s.wait_for("web: mona signed in from 203.0.113.5 as moderator");
    let key = body.split(r#""key":""#).nth(1).and_then(|k| k.split('"').next()).expect("a key").to_owned();
    let auth = format!("Authorization: Bearer {key}");
    let (status, body) = http(web, "GET", "/api/admin", &[from, &auth], "");
    assert!(status == 200 && body.contains(r#""banned":[]"#) && body.ends_with(r#""me":{"name":"mona","role":"moderator","change":false}}"#), "{status} {body}");
    assert_eq!(http(web, "POST", "/api/admin", &[from, &auth], "ban 192.0.2.7").0, 200);
    s.wait_for("web: 203.0.113.5 sent \"ban 192.0.2.7\" as mona (moderator)");
    let (status, body) = http(web, "POST", "/api/admin", &[from, &auth], "motd mine");
    assert_eq!((status, body.as_str()), (403, r#"{"ok":false,"text":"the role moderator may not do that","change":false}"#));
    // signed out: the key is nobody's
    assert_eq!(http(web, "POST", "/api/logout", &[from, &auth], "").0, 200);
    s.wait_for("web: mona signed out");
    assert_eq!(http(web, "GET", "/api/admin", &[from, &auth], "").0, 401);
    // the program's own log never had the password or the key
    assert!(!s.seen.iter().any(|l| l.contains("mona's password") || l.contains("mhs_")), "{}", s.seen.join("\n"));

    // a token in the form of a sign-in key, and a proxy that is no address, stop the start
    let out = Command::new(BIN).args(["--port", "0", "--web-token", &format!("mhs_{}", "0".repeat(20))]).current_dir(&dir.0).output().unwrap();
    assert!(out.status.code() == Some(2) && String::from_utf8_lossy(&out.stderr).contains("mhs_"), "{}", String::from_utf8_lossy(&out.stderr));
    let out = Command::new(BIN).args(["--port", "0", "--web-proxy", "proxy.example.org"]).current_dir(&dir.0).output().unwrap();
    assert!(out.status.code() == Some(2) && String::from_utf8_lossy(&out.stderr).contains("is not an IP address"), "{}", String::from_utf8_lossy(&out.stderr));
}

/// #578: the weekly challenge needs its folder; with one, the program rolls the week at its start, keeps it in the
/// folder (beside a new salt), and a restart reads it back instead of rolling again.
#[test]
fn the_weekly_challenge_rolls_its_week_and_keeps_it() {
    let dir = TempDir::new("daily");
    let work = dir.sub("work");
    let out = Command::new(BIN).args(["--port", "0", "--bind", "127.0.0.1", "--daily", "on"]).current_dir(&work).stdin(Stdio::null()).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Daily On needs DailyDir"), "{}", String::from_utf8_lossy(&out.stderr));

    let args = ["--port", "0", "--bind", "127.0.0.1", "--daily", "on", "--daily-dir", "weekly"];
    let mut s = Running::start(&args, &work);
    let line = s.wait_for("weekly challenge on: ");
    assert!(line.contains("weekly (0 players, no week rolled yet)"), "{line}");
    // the server thread's roll and the program's start line may come in either order
    let roll = s.seen.iter().find(|l| l.contains("weekly challenge 20")).cloned().unwrap_or_else(|| s.wait_for("weekly challenge 20"));
    let week = roll.split("weekly challenge ").nth(1).and_then(|r| r.split(':').next()).unwrap().to_owned();
    s.type_line("quit");
    assert_eq!(s.exit_code(10), Some(0));
    let weekly = work.join("weekly");
    let salt = fs::read_to_string(weekly.join("salt")).unwrap();
    assert_eq!(salt.trim().len(), 32, "{salt}");
    let file = weekly.join("weeks").join(format!("{week}.txt"));
    let text = fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
    let track = text.lines().find_map(|l| l.strip_prefix("Track ")).unwrap().to_owned();
    assert!(roll.contains(&format!(": track {track}, ")), "{roll} / {text}");

    // the next start knows the week and the salt
    let mut s = Running::start(&args, &work);
    let line = s.wait_for("weekly challenge on: ");
    assert!(line.contains(&format!("last rolled {week}: track {track}, ")), "{line}");
    s.type_line("quit");
    assert_eq!(s.exit_code(10), Some(0));
    // the whole log, to its end
    while let Ok(l) = s.log.recv_timeout(Duration::from_secs(2)) {
        s.seen.push(l);
    }
    assert!(s.seen.last().is_some_and(|l| l.ends_with(" stopped")), "the log is read to its end: {:?}", s.seen);
    assert!(!s.seen.iter().any(|l| l.contains("weekly challenge 20")), "no second roll: {:?}", s.seen);
    assert_eq!((fs::read_to_string(&file).unwrap(), fs::read_to_string(weekly.join("salt")).unwrap()), (text, salt));
}

/// #715: the log is also a file per day beside the settings file (or in `LogDir`), a finished day is zipped at the start,
/// and `LogFiles Off` writes none.
#[test]
fn the_log_goes_into_a_file_beside_the_settings_and_an_old_day_is_zipped() {
    let dir = TempDir::new("logfiles");
    let conf = dir.sub("conf");
    let other = dir.sub("elsewhere");
    let today = {
        let (y, m, d, ..) = motor_net::archive::utc(motor_net::archive::unix(std::time::SystemTime::now()));
        format!("{y:04}-{m:02}-{d:02}")
    };
    let file = conf.join("motorhead-server.cfg");
    fs::write(&file, "Port 0\nBind 127.0.0.1\n").unwrap();
    fs::write(conf.join("motorhead-server-2020-01-02.log"), "a day long ago\n").unwrap();
    let cfg = file.to_str().unwrap();

    // no LogDir: beside the settings file, not in the working folder
    let mut s = Running::start(&["--config", cfg], &other);
    s.wait_for("log: zipped motorhead-server-2020-01-02.log");
    s.type_line("quit");
    s.wait_for("stopped");
    assert_eq!(s.exit_code(5), Some(0));
    let log = fs::read_to_string(conf.join(format!("motorhead-server-{today}.log"))).unwrap();
    assert!(log.contains("listens on UDP") && log.contains("log files in ") && log.contains("stopped"), "{log}");
    assert!(log.lines().all(|l| l.len() > 20 && l.as_bytes()[4] == b'-'), "every line is stamped:\n{log}");
    assert!(conf.join("motorhead-server-2020-01-02.zip").exists() && !conf.join("motorhead-server-2020-01-02.log").exists());
    assert!(fs::read_dir(&other).unwrap().next().is_none(), "nothing in the working folder");

    // LogDir: a relative one is meant from the settings file's folder
    fs::write(&file, "Port 0\nBind 127.0.0.1\nLogDir logs\nLogKeep 0\n").unwrap();
    let mut s = Running::start(&["--config", cfg], &other);
    s.type_line("quit");
    s.wait_for("stopped");
    assert_eq!(s.exit_code(5), Some(0));
    assert!(conf.join("logs").join(format!("motorhead-server-{today}.log")).exists());

    // off: no file
    let mut s = Running::start(&["--config", cfg, "--log-files", "off", "--log-dir", other.join("none").to_str().unwrap()], &other);
    s.type_line("quit");
    s.wait_for("stopped");
    assert_eq!(s.exit_code(5), Some(0));
    assert!(!other.join("none").exists());
}
