//! motornetbot's window (#820): motorview's Glass UI around the bot fleet. A top bar (brand, where the server is, Start /
//! Stop), a dock card with the form (room, bots, test extras), the bots' table (Add bot, a remove button per row) and the
//! log with its chat line on the stage, a status bar.
//! The fleet runs on a worker thread at 60 Hz (a race load never stalls the window); the form is turned into the same
//! command-line flags `fleet::Config::parse` reads, so there is one parser. DEBUG tool: the game does not use it.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::{Align, Color32, Frame, Layout, Margin, RichText, Sense, Vec2};
use motorview::gui::{wheel_slider, Gui};
use motorview::icons as ic;
use motorview::netplay::NetStage;
use motorview::theme;
use motorview::tune::{section, section_open};
use motorview::ui::{Assets, Canvas};
use motorview::{device, glass_ui, instance, png, render::Gpu};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use crate::fleet::{BotView, Config, Fleet, Sink, HZ};

/// The window's own flags (`main` takes them out of the command line).
pub struct Args {
    /// `--gui`, or `--shot`
    pub wanted: bool,
    pub shot: Option<PathBuf>,
    pub size: (u32, u32),
    /// `--shot-after`: seconds the bots of the flags run before the picture
    pub shot_after: f64,
    /// `--shot-do SECS:ACTION`: what is done in the window while they run
    pub shot_do: Vec<(f64, Act)>,
}

/// An action of the window while the bots run, as `--shot-do` names it.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// `add`
    Add,
    /// `remove:N`: the table's row N (1 = the first)
    Remove(usize),
    /// `say:TEXT`
    Say(String),
}

impl Act {
    /// `SECS:add`, `SECS:remove:N` or `SECS:say:TEXT`.
    pub fn parse(v: &str) -> Result<(f64, Act), String> {
        let bad = || format!("--shot-do {v}: SECS:add, SECS:remove:ROW or SECS:say:TEXT");
        let (at, what) = v.split_once(':').ok_or_else(bad)?;
        let at = at.parse::<f64>().ok().filter(|s| *s >= 0.0).ok_or_else(bad)?;
        let (what, rest) = what.split_once(':').unwrap_or((what, ""));
        let act = match what {
            "add" => Act::Add,
            "remove" => Act::Remove(rest.parse().ok().filter(|n| *n >= 1).ok_or_else(bad)?),
            "say" if !rest.is_empty() => Act::Say(rest.into()),
            _ => return Err(bad()),
        };
        Ok((at, act))
    }
}

impl Default for Args {
    fn default() -> Args {
        Args { wanted: false, shot: None, size: (1400, 860), shot_after: 0.0, shot_do: Vec::new() }
    }
}

/// The dock card's default width, points.
const DOCK_W: f32 = 380.0;
/// The log keeps this many lines.
const LOG_LINES: usize = 3000;
/// How long Stop waits for the bots to say goodbye.
const STOP_WAIT: Duration = Duration::from_millis(1500);
/// A table row's lead (the remove button and the driver's colour), the chat line's height and its Send button's room.
const LEAD_W: f32 = 44.0;
const CHAT_H: f32 = 30.0;
const SEND_W: f32 = 80.0;
/// Under this window width, points, the (locked) form dock is put away while the bots run.
const NARROW_W: f32 = 900.0;

const TRACKS: [&str; 8] = ["RedRock", "NolbyHills", "NeoCity", "Atlantika", "OkkunSpeedway", "Olympos", "RuhrStadt", "Goldbridge"];
const CARS: [&str; 14] = ["Kobra X3", "Adder Mk2", "Python V12", "Serpent", "ASC II", "Avalanche", "ASC", "Resonic", "R-Build 2", "Titan", "Dominator", "Python Menace", "Venom", "SuperBee"];
/// the command-line words, in the order of the segmented controls
const DIFFS: [&str; 4] = ["beginner", "easy", "medium", "hard"];
const STYLES: [&str; 2] = ["rivals", "classic"];
const WEATHERS: [&str; 4] = ["dry", "light", "heavy", "random"];

// ---- the form

#[derive(Clone, PartialEq)]
struct Form {
    /// false = a server at `server`, true = this process hosts one at `host_port`
    host: bool,
    server: String,
    host_port: u32,
    /// 0 = the first open room, 1 = a room by its name, 2 = create one
    room: usize,
    room_name: String,
    password: String,
    track: usize,
    laps: u32,
    min_players: u32,
    weather: usize,
    count: u32,
    difficulty: usize,
    style: usize,
    /// 0 = cars 1, 2, 3, ...; else the car's number
    car: usize,
    names: String,
    lag: f32,
    loss: f32,
    say: String,
    echo: bool,
    /// seconds between the first bot's horn (0 = off)
    horn: f32,
    load_delay: f32,
}

impl Default for Form {
    fn default() -> Form {
        Form {
            host: false,
            server: "127.0.0.1".into(),
            host_port: u32::from(motor_net::proto::DEFAULT_PORT),
            room: 0,
            room_name: String::new(),
            password: String::new(),
            track: 1,
            laps: 3,
            min_players: 2,
            weather: 0,
            count: 3,
            difficulty: 2,
            style: 0,
            car: 0,
            names: String::new(),
            lag: 0.0,
            loss: 0.0,
            say: String::new(),
            echo: false,
            horn: 0.0,
            load_delay: 0.0,
        }
    }
}

impl Form {
    /// The form's first values from a command line (`--gui` with flags): only the words the form has.
    fn from_args(args: &[String]) -> Form {
        let mut f = Form::default();
        let pos = |list: &[&str], v: &str| list.iter().position(|w| w.eq_ignore_ascii_case(v));
        let mut it = args.iter().peekable();
        while let Some(a) = it.next() {
            let val = |it: &mut std::iter::Peekable<std::slice::Iter<String>>| it.next().cloned().unwrap_or_default();
            match a.as_str() {
                "--net-server" => (f.host, f.server) = (false, val(&mut it)),
                "--net-host" => (f.host, f.host_port) = (true, val(&mut it).parse().unwrap_or(f.host_port)),
                "--net-join-any" => f.room = 0,
                "--net-join" => match it.next_if(|n| !n.starts_with("--")) {
                    Some(n) => (f.room, f.room_name) = (1, n.clone()),
                    None => f.room = 0,
                },
                "--net-create" => (f.room, f.room_name) = (2, val(&mut it)),
                "--net-track" => f.track = val(&mut it).parse::<usize>().ok().filter(|t| (1..=8).contains(t)).unwrap_or(f.track),
                "--net-laps" => f.laps = val(&mut it).parse().unwrap_or(f.laps),
                "--net-min-players" => f.min_players = val(&mut it).parse().unwrap_or(f.min_players),
                "--net-weather" => f.weather = pos(&WEATHERS, &val(&mut it)).unwrap_or(f.weather),
                "--net-password" => f.password = val(&mut it),
                "--net-lag" => f.lag = val(&mut it).parse().unwrap_or(f.lag),
                "--net-loss" => f.loss = val(&mut it).parse().unwrap_or(f.loss),
                "--count" => f.count = val(&mut it).parse().unwrap_or(f.count),
                "--difficulty" => f.difficulty = pos(&DIFFS, &val(&mut it)).unwrap_or(f.difficulty),
                "--ai-style" => f.style = pos(&STYLES, &val(&mut it)).unwrap_or(f.style),
                "--car" => f.car = val(&mut it).parse::<usize>().ok().filter(|c| (1..=CARS.len()).contains(c)).unwrap_or(0),
                "--names" => f.names = val(&mut it),
                "--say" => f.say = val(&mut it),
                "--echo" => f.echo = true,
                "--horn" => f.horn = val(&mut it).parse().unwrap_or(0.0),
                "--load-delay" => f.load_delay = val(&mut it).parse().unwrap_or(0.0),
                _ => {}
            }
        }
        f
    }

    /// Why the form cannot start yet.
    fn problem(&self) -> Option<&'static str> {
        match (self.room, self.room_name.trim().is_empty()) {
            (1, true) => Some("give the room's name"),
            (2, true) => Some("give the new room a name"),
            _ => None,
        }
    }

    /// The command line this form stands for (`fleet::Config::parse`).
    fn to_args(&self, root: Option<&PathBuf>) -> Vec<String> {
        let mut a: Vec<String> = Vec::new();
        a.extend(root.map(|r| r.display().to_string()));
        if self.host {
            a.extend(["--net-host".into(), self.host_port.to_string()]);
        } else {
            a.extend(["--net-server".into(), self.server.trim().to_string()]);
        }
        let name = self.room_name.trim().to_string();
        match self.room {
            0 => a.push("--net-join-any".into()),
            1 => a.extend(["--net-join".into(), name]),
            _ => a.extend([
                "--net-create".into(),
                name,
                "--net-track".into(),
                self.track.to_string(),
                "--net-laps".into(),
                self.laps.to_string(),
                "--net-min-players".into(),
                self.min_players.to_string(),
                "--net-weather".into(),
                WEATHERS[self.weather].into(),
            ]),
        }
        if !self.password.is_empty() {
            a.extend(["--net-password".into(), self.password.clone()]);
        }
        a.extend(["--count".into(), self.count.to_string(), "--difficulty".into(), DIFFS[self.difficulty].into(), "--ai-style".into(), STYLES[self.style].into()]);
        if self.car > 0 {
            a.extend(["--car".into(), self.car.to_string()]);
        }
        if !self.names.trim().is_empty() {
            a.extend(["--names".into(), self.names.trim().to_string()]);
        }
        if self.lag > 0.0 {
            a.extend(["--net-lag".into(), format!("{}", self.lag as u32)]);
        }
        if self.loss > 0.0 {
            a.extend(["--net-loss".into(), format!("{}", self.loss)]);
        }
        if !self.say.trim().is_empty() {
            a.extend(["--say".into(), self.say.trim().to_string()]);
        }
        if self.echo {
            a.push("--echo".into());
        }
        if self.horn > 0.3 {
            a.extend(["--horn".into(), format!("{}", self.horn)]);
        }
        if self.load_delay > 0.0 {
            a.extend(["--load-delay".into(), format!("{}", self.load_delay as u32)]);
        }
        // the bots stay in their room for every race, whatever way they found it
        a.push("--stay".into());
        a
    }
}

// ---- the worker

#[derive(Clone, Copy, PartialEq, Debug)]
enum Run {
    Idle,
    Starting,
    Running,
    Stopping,
}

/// What the worker publishes for the window.
struct Shared {
    run: Run,
    bots: Vec<BotView>,
    /// why no bot can be added now (`Fleet::full`)
    full: Option<&'static str>,
    /// who a chat line is said by (`Fleet::speaker`)
    speaker: Option<String>,
    /// why the last start failed, or how the last run ended
    note: Option<String>,
}

enum Cmd {
    /// every bot says goodbye
    Stop,
    /// one more bot
    Add,
    /// the bot of this id leaves
    Remove(u32),
    /// a chat line
    Say(String),
}

struct Worker {
    cmd: Sender<Cmd>,
    lines: Receiver<String>,
    shared: Arc<Mutex<Shared>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Worker {
    fn spawn(args: Vec<String>) -> Worker {
        let (cmd, cmd_rx) = channel::<Cmd>();
        let (tx, lines) = channel::<String>();
        let shared = Arc::new(Mutex::new(Shared { run: Run::Starting, bots: Vec::new(), full: None, speaker: None, note: None }));
        let sh = shared.clone();
        let thread = std::thread::spawn(move || {
            let set = |run: Run, note: Option<String>| {
                let mut s = sh.lock().unwrap();
                s.run = run;
                if note.is_some() {
                    s.note = note;
                }
            };
            let tx = Mutex::new(tx);
            let sink: Sink = Arc::new(move |l| {
                let _ = tx.lock().unwrap().send(l);
            });
            let mut fleet = match Config::parse(args).and_then(|c| Fleet::start(c, sink.clone())) {
                Ok(f) => f,
                Err(e) => {
                    sink(e.clone());
                    return set(Run::Idle, Some(e));
                }
            };
            set(Run::Running, None);
            let frame = Duration::from_secs_f32(1.0 / HZ);
            let mut next = Instant::now();
            let mut stopping: Option<Instant> = None;
            loop {
                while let Ok(c) = cmd_rx.try_recv() {
                    // once stopping, nothing else is taken
                    if stopping.is_some() {
                        continue;
                    }
                    match c {
                        Cmd::Stop => {
                            fleet.close_all();
                            stopping = Some(Instant::now());
                            set(Run::Stopping, None);
                        }
                        Cmd::Add => {
                            if let Err(e) = fleet.add_bot() {
                                sink(format!("cannot add a bot: {e}"));
                            }
                        }
                        Cmd::Remove(id) => fleet.remove_bot(id),
                        Cmd::Say(text) => {
                            if !fleet.say(&text) {
                                sink(format!("cannot say {text:?}: no bot is in a room"));
                            }
                        }
                    }
                }
                let over = fleet.step();
                {
                    let mut s = sh.lock().unwrap();
                    s.bots = fleet.view();
                    s.full = fleet.full();
                    s.speaker = fleet.speaker().map(str::to_string);
                }
                if over || stopping.is_some_and(|t| t.elapsed() > STOP_WAIT) {
                    break;
                }
                next += frame;
                match next.checked_duration_since(Instant::now()) {
                    Some(d) => std::thread::sleep(d),
                    None => next = Instant::now(),
                }
            }
            let bad = fleet.finish();
            let note = if stopping.is_some() { "stopped" } else if bad { "ended badly" } else { "every bot is gone" };
            set(Run::Idle, Some(note.into()));
        });
        Worker { cmd, lines, shared, thread: Some(thread) }
    }

    fn send(&self, c: Cmd) {
        // a worker that is over takes nothing
        let _ = self.cmd.send(c);
    }
}

// ---- the window's state

struct State {
    form: Form,
    root: Option<PathBuf>,
    worker: Option<Worker>,
    run: Run,
    bots: Vec<BotView>,
    full: Option<&'static str>,
    speaker: Option<String>,
    /// the chat line being typed
    chat: String,
    lines: VecDeque<String>,
    /// the dock's property search, the log's filter
    search: String,
    log_filter: String,
    dock: bool,
    /// the dock was put away for this run (`NARROW_W`)
    dock_away: bool,
    status: String,
    /// the cars the install has (the patch cars 11-14 only if it has them)
    cars: usize,
}

impl State {
    fn new(args: &[String], root: Option<PathBuf>) -> State {
        let have = |n: usize| {
            let base = root.clone().or_else(motor_data::fs::default_install_root);
            base.is_some_and(|b| b.join("Game").join(format!("car{n:02}.car")).exists() || b.join("game").join(format!("car{n:02}.car")).exists())
        };
        let cars = if have(11) { CARS.len() } else { 10 };
        State { form: Form::from_args(args), root, worker: None, run: Run::Idle, bots: Vec::new(), full: None, speaker: None, chat: String::new(), lines: VecDeque::new(), search: String::new(), log_filter: String::new(), dock: true, dock_away: false, status: String::new(), cars }
    }

    /// Start the bots from the form.
    fn start(&mut self) {
        if self.worker.is_some() {
            return;
        }
        if let Some(p) = self.form.problem() {
            self.status = p.into();
            return;
        }
        self.lines.clear();
        self.bots.clear();
        self.status.clear();
        self.worker = Some(Worker::spawn(self.form.to_args(self.root.as_ref())));
        self.run = Run::Starting;
    }

    /// Hand `c` to the running bots.
    fn send(&self, c: Cmd) {
        if let Some(w) = &self.worker {
            w.send(c);
        }
    }

    /// Say the chat line that is typed (kept while nobody can say it).
    fn say(&mut self) {
        let text = self.chat.trim().to_string();
        if !text.is_empty() && self.speaker.is_some() {
            self.send(Cmd::Say(text));
            self.chat.clear();
        }
    }

    /// A `--shot-do` action, as the button or the field does it.
    fn act(&mut self, a: &Act) {
        match a {
            Act::Add => self.send(Cmd::Add),
            Act::Remove(row) => {
                if let Some(b) = self.bots.get(row - 1) {
                    self.send(Cmd::Remove(b.id));
                }
            }
            Act::Say(text) => {
                self.chat.clone_from(text);
                self.say();
            }
        }
    }

    /// Take what the worker has published; drop the worker once it is over.
    fn poll(&mut self) {
        let Some(w) = &mut self.worker else { return };
        while let Ok(l) = w.lines.try_recv() {
            self.lines.push_back(l);
            if self.lines.len() > LOG_LINES {
                self.lines.pop_front();
            }
        }
        let (run, note) = {
            let s = w.shared.lock().unwrap();
            self.bots.clone_from(&s.bots);
            (self.full, self.speaker) = (s.full, s.speaker.clone());
            (s.run, s.note.clone())
        };
        self.run = run;
        if run == Run::Idle {
            if let Some(t) = w.thread.take() {
                let _ = t.join();
            }
            // what is left in the channel
            while let Ok(l) = w.lines.try_recv() {
                self.lines.push_back(l);
            }
            self.worker = None;
            (self.full, self.speaker) = (None, None);
            self.bots.iter_mut().for_each(|b| b.clock_ms = None);
            if let Some(n) = note {
                self.status = n;
            }
        }
    }

    fn running(&self) -> bool {
        self.worker.is_some()
    }

    /// Stop and wait (the window is closing).
    fn shutdown(&mut self) {
        if let Some(mut w) = self.worker.take() {
            w.send(Cmd::Stop);
            if let Some(t) = w.thread.take() {
                let _ = t.join();
            }
        }
    }

    // ---- the panels

    fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        glass_ui::begin(&ctx, false);
        self.poll();
        // a narrow window gives the bots the width of the locked form; F11 brings it back, Stop does too
        match (self.running(), self.dock_away) {
            (true, false) if ui.available_width() < NARROW_W => (self.dock, self.dock_away) = (false, true),
            (false, true) => (self.dock, self.dock_away) = (true, false),
            _ => {}
        }
        self.top_bar(ui);
        self.status_bar(ui);
        if self.dock {
            self.dock_card(ui);
        }
        self.stage(ui);
        if !ctx.egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::F11)) {
            self.dock ^= true;
        }
    }

    /// The top bar card: brand, the server, Start / Stop.
    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let compact = ui.available_width() < 1000.0;
        egui::Panel::top("netbot_bar").frame(Frame::NONE).show(ui, |ui| {
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                ui.add_space(12.0);
                let inner = ui.available_width() - 12.0 - 2.0;
                let card = glass_ui::glass_frame(&ctx).show(ui, |ui| {
                    let rect = egui::Rect::from_min_size(ui.cursor().min, Vec2::new(inner, 46.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)), |ui| {
                        ui.set_min_size(rect.size());
                        ui.add_space(16.0);
                        let orbitron = egui::FontId::new(15.0, egui::FontFamily::Name(theme::BRAND_FAMILY.into()));
                        ui.label(RichText::new("N").font(orbitron.clone()).color(theme::ORANGE));
                        ui.label(RichText::new("ET BOTS").font(orbitron).color(theme::PLATE));
                        if !compact {
                            ui.add_space(8.0);
                            ui.label(RichText::new(motor_version::VERSION).font(theme::glass_font(11.0)).color(theme::VERSION));
                        }
                        ui.add_space(14.0);
                        glass_ui::vsep(ui, 28.0);
                        ui.add_space(12.0);
                        let locked = self.running();
                        ui.add_enabled_ui(!locked, |ui| {
                            let opts = [glass_ui::SegOpt { icon: ic::SERVER, text: "Server" }, glass_ui::SegOpt { icon: ic::MONITOR, text: "Host here" }];
                            if let Some(i) = glass_ui::seg(ui, &opts, self.form.host as usize, None) {
                                self.form.host = i == 1;
                            }
                            ui.add_space(8.0);
                            if self.form.host {
                                ui.allocate_ui(Vec2::new(if compact { 110.0 } else { 140.0 }, 30.0), |ui| {
                                    let mut port = self.form.host_port.to_string();
                                    glass_ui::search_with(ui, &mut port, "port", ic::SERVER).on_hover_text("--net-host: the server runs in this process, on this UDP port (0 = any)");
                                    port.retain(|c| c.is_ascii_digit());
                                    self.form.host_port = port.parse().unwrap_or(0).min(65535);
                                });
                            } else {
                                ui.allocate_ui(Vec2::new(if compact { 190.0 } else { 260.0 }, 30.0), |ui| {
                                    glass_ui::search_with(ui, &mut self.form.server, "HOST[:PORT]", ic::SERVER).on_hover_text("--net-server: the multiplayer server the bots connect to");
                                });
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add_space(8.0);
                            if glass_ui::ibtn_shape(ui, self.dock, glass_ui::dock_icon).on_hover_text("form dock  [F11]").clicked() {
                                self.dock ^= true;
                            }
                            ui.spacing_mut().item_spacing.x = 0.0;
                            let label = |s: &'static str| (!compact).then_some(s);
                            match self.run {
                                Run::Idle => {
                                    let can = self.form.problem().is_none();
                                    ui.add_enabled_ui(can, |ui| {
                                        if glass_ui::tab(ui, ic::PLAY, label("Start"), false, false, 46.0).on_hover_text("connect the bots and race").clicked() {
                                            self.start();
                                        }
                                    });
                                }
                                _ => {
                                    let stopping = self.run == Run::Stopping;
                                    ui.add_enabled_ui(!stopping, |ui| {
                                        if glass_ui::tab(ui, ic::SQUARE, label("Stop"), false, false, 46.0).on_hover_text("every bot says goodbye and leaves").clicked() {
                                            self.send(Cmd::Stop);
                                        }
                                    });
                                }
                            }
                        });
                    });
                });
                glass_ui::finish(&ctx, &card.response);
            });
            ui.add_space(8.0);
        });
    }

    /// The status bar: key hints, the run, the last result.
    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::Panel::bottom("netbot_status")
            .exact_size(28.0 + 20.0)
            .show_separator_line(false)
            .frame(Frame::NONE.inner_margin(Margin { left: 12, right: 12, top: 10, bottom: 10 }))
            .show(ui, |ui| {
                let card = glass_ui::glass_frame(&ctx).corner_radius(9).inner_margin(Margin::symmetric(14, 0)).show(ui, |ui| {
                    ui.set_height(26.0);
                    ui.set_width(ui.available_width());
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        glass_ui::hint_row(ui, &glass_ui::hint("[F11] form dock  [Enter] say the chat line"));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            let racing = self.bots.iter().filter(|b| b.stage == NetStage::Racing).count();
                            let (what, col) = match self.run {
                                Run::Idle => ("IDLE", theme::DIM),
                                Run::Starting => ("CONNECTING", theme::ORANGE),
                                Run::Running => ("RUNNING", theme::S1),
                                Run::Stopping => ("STOPPING", theme::ORANGE),
                            };
                            ui.label(RichText::new(what).font(theme::glass_font(13.0)).color(col));
                            glass_ui::status_sep(ui);
                            ui.label(RichText::new(format!("{} bot(s) · {racing} racing", self.bots.len())).font(egui::FontId::monospace(12.0)).color(theme::WHITE));
                            if !self.status.is_empty() {
                                glass_ui::status_sep(ui);
                                ui.label(RichText::new(&self.status).size(13.0).color(theme::TEXT));
                                let (dot, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                                ui.painter().circle_filled(dot.center(), 5.5, Color32::from_rgb(0x7c, 0xf0, 0xa8).gamma_multiply(0.25));
                                ui.painter().circle_filled(dot.center(), 3.5, Color32::from_rgb(0x7c, 0xf0, 0xa8));
                            }
                        });
                    });
                });
                glass_ui::finish(&ctx, &card.response);
            });
    }

    /// The dock card: the form, locked while the bots run.
    fn dock_card(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        glass_ui::set_filter(&ctx, &self.search);
        glass_ui::set_reset_all(&ctx, false);
        let (mut close, mut reset_all) = (false, false);
        egui::Panel::left("netbot_dock")
            .resizable(true)
            .default_size(DOCK_W)
            .size_range(300.0..=640.0)
            .show_separator_line(false)
            .frame(Frame::NONE.inner_margin(Margin { left: 12, right: 0, top: 0, bottom: 10 }))
            .show(ui, |ui| {
                let card = glass_ui::glass_frame(&ctx).inner_margin(Margin::symmetric(10, 10)).show(ui, |ui| {
                    ui.set_min_size(ui.available_size());
                    let sub = if self.running() { "running: the form is locked" } else { "" };
                    (reset_all, close) = glass_ui::dock_header(ui, ic::BOT, "Bots", sub, false);
                    ui.add_space(8.0);
                    glass_ui::search(ui, &mut self.search, "find a setting");
                    ui.add_space(4.0);
                    glass_ui::set_reset_all(&ctx, reset_all);
                    let locked = self.running();
                    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                        ui.add_enabled_ui(!locked, |ui| self.params(ui));
                    });
                });
                glass_ui::finish(&ctx, &card.response);
            });
        self.dock &= !close;
    }

    fn params(&mut self, ui: &mut egui::Ui) {
        let d = Form::default();
        let f = &mut self.form;
        let cars = self.cars;
        if section(ui, ic::USERS, "Room", true, |ui| {
            glass_prow(ui, "Room", f.room != d.room, |ui| {
                let opts = [glass_ui::SegOpt { icon: "", text: "First open" }, glass_ui::SegOpt { icon: "", text: "By name" }, glass_ui::SegOpt { icon: "", text: "Create" }];
                if let Some(i) = glass_ui::seg(ui, &opts, f.room, None) {
                    f.room = i;
                }
            });
            if f.room > 0 {
                text_row(ui, if f.room == 1 { "Room name" } else { "New room's name" }, &mut f.room_name, &d.room_name, "the room");
            }
            text_row(ui, "Password", &mut f.password, &d.password, "none");
            if f.room == 2 {
                glass_prow(ui, "Track", f.track != d.track, |ui| {
                    let names: Vec<String> = TRACKS.iter().enumerate().map(|(i, n)| format!("{:02}  {n}", i + 1)).collect();
                    let names: Vec<&str> = names.iter().map(String::as_str).collect();
                    if let Some(i) = glass_ui::choice_dropdown(ui, 190.0, "track", &names, f.track - 1) {
                        f.track = i + 1;
                    }
                });
                int_row(ui, "Laps", &mut f.laps, d.laps, 1..=20);
                int_row(ui, "Min players", &mut f.min_players, d.min_players, 1..=8);
                glass_prow(ui, "Weather", f.weather != d.weather, |ui| {
                    let opts: Vec<glass_ui::SegOpt> = WEATHERS.iter().map(|w| glass_ui::SegOpt { icon: "", text: w }).collect();
                    if let Some(i) = glass_ui::seg(ui, &opts, f.weather, None) {
                        f.weather = i;
                    }
                });
            }
        }) {
            (f.room, f.room_name, f.password, f.track, f.laps, f.min_players, f.weather) = (d.room, d.room_name.clone(), d.password.clone(), d.track, d.laps, d.min_players, d.weather);
        }
        if section(ui, ic::BOT, "Bots", true, |ui| {
            int_row(ui, "Count", &mut f.count, d.count, 1..=motor_net::proto::MAX_PLAYERS as u32);
            glass_prow(ui, "Difficulty", f.difficulty != d.difficulty, |ui| {
                let opts: Vec<glass_ui::SegOpt> = DIFFS.iter().map(|w| glass_ui::SegOpt { icon: "", text: w }).collect();
                if let Some(i) = glass_ui::seg(ui, &opts, f.difficulty, None) {
                    f.difficulty = i;
                }
            });
            glass_prow(ui, "AI style", f.style != d.style, |ui| {
                let opts: Vec<glass_ui::SegOpt> = STYLES.iter().map(|w| glass_ui::SegOpt { icon: "", text: w }).collect();
                if let Some(i) = glass_ui::seg(ui, &opts, f.style, None) {
                    f.style = i;
                }
            });
            glass_prow(ui, "Car", f.car != d.car, |ui| {
                let mut names: Vec<String> = vec!["Mixed (1, 2, 3, ...)".into()];
                names.extend(CARS.iter().take(cars).enumerate().map(|(i, n)| format!("{:02}  {n}", i + 1)));
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                if let Some(i) = glass_ui::choice_dropdown(ui, 190.0, "car", &names, f.car) {
                    f.car = i;
                }
            });
            text_row(ui, "Names", &mut f.names, &d.names, "A,B,C (League drivers)");
        }) {
            (f.count, f.difficulty, f.style, f.car, f.names) = (d.count, d.difficulty, d.style, d.car, d.names.clone());
        }
        if section_open(ui, ic::WRENCH, "Test", true, false, |ui| {
            glass_ui::caption(ui, "for testing the server and the game");
            float_row(ui, "Lag", &mut f.lag, d.lag, 0.0..=2000.0, " ms");
            float_row(ui, "Packet loss", &mut f.loss, d.loss, 0.0..=60.0, " %");
            text_row(ui, "Say", &mut f.say, &d.say, "the first bot says it every 8 s");
            glass_prow(ui, "Echo", f.echo != d.echo, |ui| {
                ui.checkbox(&mut f.echo, "").on_hover_text("the first bot answers a human's chat line");
            });
            float_row(ui, "Horn every", &mut f.horn, d.horn, 0.0..=60.0, " s");
            float_row(ui, "Load delay", &mut f.load_delay, d.load_delay, 0.0..=20000.0, " ms");
        }) {
            (f.lag, f.loss, f.say, f.echo, f.horn, f.load_delay) = (d.lag, d.loss, d.say.clone(), d.echo, d.horn, d.load_delay);
        }
    }

    /// The stage: the bots' table over the log and its chat line.
    fn stage(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default().frame(Frame::NONE.inner_margin(Margin { left: 12, right: 12, top: 0, bottom: 8 })).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            // a small window: the table scrolls, the log and the chat line keep their room
            let table_h = (ui.available_height() * 0.52 - 50.0).max(50.0);
            let table = glass_ui::glass_frame(&ctx).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.table_head(ui);
                // a narrow window scrolls the table sideways
                egui::ScrollArea::both().id_salt("bots_table").max_height(table_h).auto_shrink([false, true]).show(ui, |ui| self.table(ui));
            });
            glass_ui::finish(&ctx, &table.response);
            let log = glass_ui::glass_frame(&ctx).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                self.log(ui);
            });
            glass_ui::finish(&ctx, &log.response);
        });
    }

    /// The table card's first line: the caption and Add bot.
    fn table_head(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            glass_ui::cap_label(ui, "bots");
            ui.label(RichText::new(self.bots.len().to_string()).size(11.0).color(theme::DIM));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (can, why) = match (self.run, self.full) {
                    (Run::Running, None) => (true, "one more bot joins the others' room (a race that runs takes it in next time)"),
                    (Run::Running, Some(why)) => (false, why),
                    _ => (false, "press Start first"),
                };
                let r = ui.add_enabled_ui(can, |ui| glass_ui::text_btn(ui, ic::USER_PLUS, "Add bot", false)).inner;
                if r.on_hover_text(why).on_disabled_hover_text(why).clicked() {
                    self.send(Cmd::Add);
                }
            });
        });
    }

    fn table(&mut self, ui: &mut egui::Ui) {
        // bot, car, stage, room, lap and clock, last (the rest)
        let cols: [f32; 6] = if ui.available_width() < 800.0 { [110.0, 32.0, 96.0, 140.0, 120.0, 0.0] } else { [150.0, 56.0, 130.0, 220.0, 150.0, 0.0] };
        ui.spacing_mut().item_spacing.y = 0.0;
        let head = ["bot", "car", "stage", "room", "lap · clock", "last"];
        ui.horizontal(|ui| {
            ui.add_space(LEAD_W + ui.spacing().item_spacing.x);
            for (w, h) in cols.iter().zip(head) {
                cell(ui, *w, |ui| {
                    glass_ui::cap_label(ui, h);
                });
            }
        });
        if self.bots.is_empty() {
            let text = if self.running() { "connecting..." } else { "No bots. Fill in the form and press Start." };
            ui.add_space(6.0);
            ui.label(RichText::new(text).size(13.0).color(theme::DIM));
            ui.add_space(6.0);
            return;
        }
        let can_remove = self.run == Run::Running;
        let mut remove = None;
        for b in &self.bots {
            ui.horizontal(|ui| {
                ui.set_height(28.0);
                // the row's lead: remove, then the driver's colour
                let (lead, _) = ui.allocate_exact_size(Vec2::new(LEAD_W, 28.0), Sense::hover());
                let x = egui::Rect::from_min_size(lead.min + Vec2::new(0.0, 3.0), Vec2::splat(22.0));
                let button = egui::Button::new(RichText::new(ic::CLOSE).size(12.0).color(theme::DIM)).frame(false);
                if ui.add_enabled_ui(can_remove, |ui| ui.put(x, button)).inner.on_hover_text("remove this bot: it says goodbye and leaves").clicked() {
                    remove = Some(b.id);
                }
                let dot = egui::pos2(lead.right() - 9.0, lead.center().y);
                let c = Color32::from_rgb(b.colour[0], b.colour[1], b.colour[2]);
                ui.painter().circle_filled(dot, 5.5, c.gamma_multiply(0.3));
                ui.painter().circle_filled(dot, 3.5, c);
                let (stage, col) = if b.waiting { ("next race", theme::ORANGE_TEXT) } else { stage_label(b.stage) };
                let room = b.room.as_ref().map_or(String::new(), |(id, n)| format!("#{id}  {n}"));
                let progress = match b.clock_ms {
                    Some(ms) => format!("lap {} · {}", b.lap, motor_sim::race::fmt_ms(ms.max(0.0) as u32)),
                    None => String::new(),
                };
                let cells: [(&str, Color32); 5] = [(&b.name, theme::NAME), (&format!("{:02}", b.car), theme::TEXT), (stage, col), (&room, theme::TEXT), (&progress, theme::WHITE)];
                for (i, (t, c)) in cells.iter().enumerate() {
                    cell(ui, cols[i], |ui| {
                        ui.add(egui::Label::new(RichText::new(*t).size(14.0).color(*c)).truncate());
                    });
                }
                ui.label(RichText::new(b.last).size(12.0).color(theme::DIM));
            });
        }
        if let Some(id) = remove {
            self.send(Cmd::Remove(id));
        }
    }

    fn log(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            glass_ui::cap_label(ui, "log");
            ui.label(RichText::new(format!("{} lines", self.lines.len())).size(11.0).color(theme::DIM));
            ui.add_space(8.0);
            let w = ui.available_width().min(320.0);
            ui.allocate_ui(Vec2::new(w, 30.0), |ui| {
                glass_ui::search_with(ui, &mut self.log_filter, "filter the log", ic::FILTER);
            });
        });
        ui.add_space(4.0);
        let needle = self.log_filter.to_lowercase();
        let shown: Vec<&String> = self.lines.iter().filter(|l| needle.is_empty() || l.to_lowercase().contains(&needle)).collect();
        let font = egui::FontId::monospace(12.0);
        let row_h = ui.fonts_mut(|f| f.row_height(&font)) + 2.0;
        let h = (ui.available_height() - CHAT_H - ui.spacing().item_spacing.y).max(row_h);
        egui::ScrollArea::both().id_salt("log").max_height(h).min_scrolled_height(h).auto_shrink([false, false]).stick_to_bottom(true).show_rows(ui, row_h, shown.len(), |ui, range| {
            for l in &shown[range] {
                let col = if l.starts_with("[server") {
                    theme::DIM
                } else if l.contains("refused") || l.contains("cannot") || l.contains("dropped") || l.contains("gone") {
                    theme::ORANGE_TEXT
                } else {
                    theme::TEXT
                };
                ui.add(egui::Label::new(RichText::new(l.as_str()).font(font.clone()).color(col)).wrap_mode(egui::TextWrapMode::Extend));
            }
        });
        self.chat_line(ui);
    }

    /// The chat line under the log: Enter or Send says it as the first bot that is in a room.
    fn chat_line(&mut self, ui: &mut egui::Ui) {
        let hint = match &self.speaker {
            Some(n) => format!("say as {n}"),
            None => "chat: no bot is in a room".into(),
        };
        let can = self.speaker.is_some();
        ui.horizontal(|ui| {
            ui.set_height(CHAT_H);
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_enabled_ui(can, |ui| {
                let w = (ui.available_width() - SEND_W).max(80.0);
                let field = ui.allocate_ui(Vec2::new(w, CHAT_H), |ui| glass_ui::search_with(ui, &mut self.chat, &hint, ic::SEND)).inner;
                if self.chat.chars().count() > motor_net::proto::CHAT_CHARS {
                    self.chat = self.chat.chars().take(motor_net::proto::CHAT_CHARS).collect();
                }
                let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let clicked = glass_ui::text_btn(ui, ic::SEND, "Send", false).clicked();
                if entered || clicked {
                    self.say();
                    // the next line can be typed at once
                    field.request_focus();
                }
            });
        });
    }
}

/// A fixed-width table cell (`w` 0 = the rest of the row).
fn cell(ui: &mut egui::Ui, w: f32, body: impl FnOnce(&mut egui::Ui)) {
    let w = if w > 0.0 { w } else { ui.available_width() };
    ui.allocate_ui_with_layout(Vec2::new(w, 28.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(w);
        ui.set_max_width(w);
        body(ui);
    });
}

fn stage_label(s: NetStage) -> (&'static str, Color32) {
    match s {
        NetStage::Connecting => ("connecting", theme::DIM),
        NetStage::Browsing => ("looking for a room", theme::ORANGE_TEXT),
        NetStage::InRoom => ("in the lobby", theme::TEXT),
        NetStage::Loading => ("loading", theme::ORANGE),
        NetStage::Racing => ("racing", theme::S1),
        NetStage::Done => ("results in", theme::WHITE),
        NetStage::Gone(_) => ("gone", theme::DIM),
    }
}

/// A property row of the dock (the label, the orange dot when `modified`).
fn glass_prow(ui: &mut egui::Ui, label: &str, modified: bool, ctl: impl FnOnce(&mut egui::Ui)) {
    glass_ui::prow(ui, label, modified, None, ctl);
}

fn text_row(ui: &mut egui::Ui, label: &str, v: &mut String, d: &String, hint: &str) {
    glass_prow(ui, label, v != d, |ui| {
        ui.add(egui::TextEdit::singleline(v).hint_text(hint).desired_width(190.0));
    });
}

fn int_row(ui: &mut egui::Ui, label: &str, v: &mut u32, d: u32, range: std::ops::RangeInclusive<u32>) {
    glass_prow(ui, label, *v != d, |ui| {
        ui.spacing_mut().slider_width = 130.0;
        wheel_slider(ui, v, range, |s| s);
    });
}

fn float_row(ui: &mut egui::Ui, label: &str, v: &mut f32, d: f32, range: std::ops::RangeInclusive<f32>, unit: &str) {
    glass_prow(ui, label, *v != d, |ui| {
        glass_ui::num_w(ui, 90.0, v, 1.0, Some(range), unit);
    });
}

// ---- window

struct Win {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    gui: Gui,
}

struct App {
    st: State,
    assets: Assets,
    win: Option<Win>,
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.win.is_some() {
            return;
        }
        let attrs = motorview::app_icon::apply_with(Window::default_attributes(), "motorhead-motornetbot", include_bytes!("../../../../../assets/icon/tools/motorview/motorview-256.png"));
        let window = Arc::new(el.create_window(attrs.with_title("Net Bots").with_inner_size(winit::dpi::LogicalSize::new(1400, 860)).with_min_inner_size(winit::dpi::LogicalSize::new(720, 480))).expect("create window"));
        let inst = instance();
        let surface = inst.create_surface(window.clone()).expect("create surface");
        let adapter = pollster::block_on(inst.request_adapter(&wgpu::RequestAdapterOptions { compatible_surface: Some(&surface), ..Default::default() })).expect("no GPU adapter");
        let (dev, queue) = pollster::block_on(device(&adapter, false)).unwrap_or_else(|e| motorview::exit_unsupported(&e));
        let size = window.inner_size();
        let mut config = surface.get_default_config(&adapter, size.width.max(1), size.height.max(1)).expect("surface config");
        config.present_mode = wgpu::PresentMode::AutoVsync;
        // gamma-space output, like the game: no sRGB encode on write
        if let Some(f) = surface.get_capabilities(&adapter).formats.into_iter().find(|f| !f.is_srgb()) {
            config.format = f;
        }
        surface.configure(&dev, &config);
        let mut gpu = Gpu::new(&adapter, dev, queue, config.format);
        gpu.load_ui(&self.assets.atlas);
        let gui = Gui::new(&gpu.device, config.format, Some(&window));
        window.request_redraw();
        self.win = Some(Win { window, surface, config, gpu, gui });
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, ev: WindowEvent) {
        let Some(w) = self.win.as_mut() else { return };
        w.gui.on_event(&w.window, &ev);
        match ev {
            WindowEvent::CloseRequested => {
                // the bots say goodbye first
                self.st.shutdown();
                el.exit();
            }
            WindowEvent::Resized(s) => {
                (w.config.width, w.config.height) = (s.width.max(1), s.height.max(1));
                w.surface.configure(&w.gpu.device, &w.config);
            }
            WindowEvent::RedrawRequested => {
                let frame = match w.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
                    wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => return w.surface.configure(&w.gpu.device, &w.config),
                    _ => return,
                };
                let size = (w.config.width, w.config.height);
                let painted = w.gui.run(&w.window, |ui| self.st.ui(ui));
                let target = frame.texture.create_view(&Default::default());
                let mut enc = w.gpu.device.create_command_encoder(&Default::default());
                w.gpu.draw_ui(&mut enc, &target, size, Canvas::window(size), &[], Some(GROUND), Some(self.assets.sdf()));
                if let Some(p) = painted {
                    w.gui.paint(&w.gpu.device, &w.gpu.queue, &mut enc, &target, size, p);
                }
                w.gpu.queue.submit([enc.finish()]);
                w.gpu.queue.present(frame);
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _: &ActiveEventLoop) {
        if let Some(w) = &self.win {
            w.window.request_redraw();
        }
    }
}

/// The ground under the cards (revshop's).
const GROUND: [f64; 3] = [0.17, 0.17, 0.17];

fn shot(st: &mut State, assets: &Assets, path: &std::path::Path, size: (u32, u32)) -> Result<(), String> {
    let inst = instance();
    let adapter = pollster::block_on(inst.request_adapter(&Default::default())).map_err(|e| format!("no GPU adapter: {e}"))?;
    let (dev, queue) = pollster::block_on(device(&adapter, false))?;
    let mut gpu = Gpu::new(&adapter, dev, queue, wgpu::TextureFormat::Rgba8Unorm);
    gpu.load_ui(&assets.atlas);
    let mut gui = Gui::new(&gpu.device, wgpu::TextureFormat::Rgba8Unorm, None);
    let painted = gui.run_headless(size, |ui| st.ui(ui));
    let mut painted = Some(painted);
    let px = gpu.offscreen(size.0, size.1, |g, enc, target, _| {
        g.draw_ui(enc, target, size, Canvas::window(size), &[], Some(GROUND), Some(assets.sdf()));
        if let Some(p) = painted.take() {
            gui.paint(&g.device, &g.queue, enc, target, size, p);
        }
    });
    png::write(path, size.0, size.1, &px).map_err(|e| e.to_string())?;
    println!("wrote {}", path.display());
    Ok(())
}

pub fn run(args: Vec<String>, cfg: Config, win: Args) -> Result<(), String> {
    let wants_net = cfg.wants_net();
    let mut st = State::new(&args, cfg.root);
    let assets = Assets::font_only(std::path::Path::new(""));
    if let Some(path) = win.shot {
        // the bots of the flags run for `--shot-after` seconds first
        if wants_net && win.shot_after > 0.0 {
            st.start();
            let begin = Instant::now();
            let mut todo = win.shot_do.clone();
            todo.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut todo = todo.into_iter().peekable();
            while begin.elapsed().as_secs_f64() < win.shot_after {
                std::thread::sleep(Duration::from_millis(50));
                st.poll();
                while let Some((_, a)) = todo.next_if(|(at, _)| *at <= begin.elapsed().as_secs_f64()) {
                    st.act(&a);
                }
            }
            st.poll();
        }
        let r = shot(&mut st, &assets, &path, win.size);
        st.shutdown();
        return r;
    }
    let el = EventLoop::new().map_err(|e| e.to_string())?;
    el.set_control_flow(ControlFlow::Poll);
    let mut app = App { st, assets, win: None };
    el.run_app(&mut app).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every room mode of the form is a command line `Config::parse` takes, and the form's values come back from it.
    #[test]
    fn form_is_a_command_line() {
        for room in 0..3 {
            let f = Form { room, room_name: "Lobby".into(), host: room == 2, count: 4, difficulty: 3, style: 1, car: 5, track: 6, laps: 2, weather: 2, names: "Ann,Bo".into(), lag: 40.0, echo: true, horn: 5.0, ..Form::default() };
            let args = f.to_args(None);
            let cfg = Config::parse(args.clone()).unwrap_or_else(|e| panic!("{args:?}: {e}"));
            assert!(cfg.wants_net());
            assert_eq!((cfg.count, cfg.car, cfg.names.len(), cfg.echo), (4, Some(5), 2, true));
            assert!(cfg.stay);
            let back = Form::from_args(&args);
            assert_eq!(back.to_args(None), args, "room {room}");
        }
    }

    #[test]
    fn shot_actions_parse() {
        assert_eq!(Act::parse("2:add"), Ok((2.0, Act::Add)));
        assert_eq!(Act::parse("0.5:remove:3"), Ok((0.5, Act::Remove(3))));
        assert_eq!(Act::parse("4:say:go: now"), Ok((4.0, Act::Say("go: now".into()))));
        assert!(Act::parse("add").is_err() && Act::parse("1:remove:0").is_err() && Act::parse("1:say:").is_err());
    }

    #[test]
    fn a_named_room_needs_its_name() {
        assert!(Form { room: 1, ..Form::default() }.problem().is_some());
        assert!(Form { room: 2, room_name: " ".into(), ..Form::default() }.problem().is_some());
        assert!(Form::default().problem().is_none());
    }
}
