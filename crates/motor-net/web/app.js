// motorhead-server web interface (#414, accounts #566): the status page and, signed in, what the role may see and do.
// The DOM is built from text only (createElement + textContent); a test in web.rs refuses the HTML sinks.
// CSP: this file is the only script, there is no inline code; forms are sent by fetch (form-action 'none').
// What a role may do is the server's call: the page hides what the role may not use, the server refuses it anyway.
"use strict";

// Names of the game (Game/TrackN.trk, Game/carNN.car). A number not in the table shows as #N.
// TRACKS-BEGIN
const TRACKS = [null, "RedRock", "NolbyHills", "NeoCity", "Atlantika", "OkkunSpeedway", "Olympos", "RuhrStadt", "Goldbridge"];
// TRACKS-END
// CARS-BEGIN
const CARS = [null, "Kobra X3", "Adder Mk2", "Python V12", "Serpent", "ASC II", "Avalanche", "ASC", "Resonic", "R-Build 2", "Titan",
  "Dominator", "Python Menace", "Venom", "SuperBee"];
// CARS-END

const POLL_MS = 2000;
// the race archive (#563) changes once a race, not once a poll
const RACES_MS = 15000;
const CONFIRM_MS = 3000;
// the roles in rank order; the owner token is above every account
const RANK = { viewer: 1, moderator: 2, admin: 3, owner: 4 };
// a sign-in key (webauth.rs `is_session_key`); anything else in `auth` is the owner token
const KEY_PREFIX = "mhs_";

const $ = (id) => document.getElementById(id);
const trackName = (n) => TRACKS[n] || "#" + n;
const carName = (n) => CARS[n] || "#" + n;

let auth = ""; // the owner token or a sign-in key
let me = null; // who the server says is signed in: { name, role, change }
let forced = false; // signed in with a start password: only a new password and signing out until then
let accountsOn = null; // the server has accounts (null: not known yet)
let last = null; // the newest answer: the public status, or /api/admin
let users = null; // the newest /api/users answer (admins and the owner)
let usersShown = ""; // the accounts list as last drawn: redrawn only when it changes
let loginMode = "account"; // or "token"
let busy = false;
// the MOTD box is filled from the server once per sign-in, so a poll never overwrites what is being typed
let motdFilled = false;
// #634: the /api/settings answer the open Server Settings dialog was built from
let settingsData = null;
// ?settings (scripts, headless shots) opens the dialog once the owner token is in
let wantSettings = new URLSearchParams(location.search).has("settings");

const isKey = () => auth.startsWith(KEY_PREFIX);
const may = (role) => !!me && !forced && (RANK[me.role] || 0) >= RANK[role];

try {
  auth = sessionStorage.getItem("mh-token") || "";
} catch (e) { /* storage blocked: the sign-in lives until the page closes */ }
// A #token=... fragment (scripts, headless shots) is taken and wiped from the address bar at once. It is for the
// owner token only: a sign-in key is never put in an address.
if (location.hash.startsWith("#token=")) {
  const given = decodeURIComponent(location.hash.slice(7));
  history.replaceState(null, "", location.pathname + location.search);
  if (given.startsWith(KEY_PREFIX)) {
    // the script is deferred: the page is there already
    setResult("#token= takes the owner token, not a sign-in key", false);
  } else {
    auth = given;
    saveAuth();
  }
}

function saveAuth() {
  try {
    if (auth) sessionStorage.setItem("mh-token", auth);
    else sessionStorage.removeItem("mh-token");
  } catch (e) { /* ignore */ }
}

// ---- small DOM helpers ----
function el(tag, cls, text, ...kids) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined && text !== null && text !== "") e.textContent = String(text);
  for (const k of kids) if (k) e.append(k);
  return e;
}
const td = (text, cls) => el("td", cls || "", text);
function th(text, cls) { return el("th", cls || "", text); }

function clock(ms) { // uptime
  let s = Math.floor(ms / 1000);
  const h = Math.floor(s / 3600);
  s -= h * 3600;
  const m = Math.floor(s / 60);
  s -= m * 60;
  return h + ":" + String(m).padStart(2, "0") + ":" + String(s).padStart(2, "0");
}
function lapTime(ms) { // m:ss.mmm
  const m = Math.floor(ms / 60000);
  const s = (ms - m * 60000) / 1000;
  return m + ":" + s.toFixed(3).padStart(6, "0");
}
function ago(ms) {
  const s = Math.floor(ms / 1000);
  if (s < 60) return s + " s";
  if (s < 3600) return Math.floor(s / 60) + " min";
  return Math.floor(s / 3600) + " h";
}
function kb(n) { return (n / 1024).toFixed(1); }

function setResult(text, ok) {
  const r = $("result");
  r.className = ok === undefined ? "dim" : ok ? "ok" : "bad";
  r.textContent = text;
}
function setLive(state, text) {
  $("live").className = "live " + state;
  $("live-text").textContent = text;
}

// ---- rendering ----
function stat(label, value) { return el("div", "stat", "", el("b", "", value), el("span", "", label)); }

function renderStats(s) {
  $("srv-name").textContent = s.name;
  $("srv-version").textContent = s.version;
  document.title = s.name + " - Motorhead server";
  $("stats").replaceChildren(
    stat("uptime", clock(s.now_ms)),
    stat("players", s.players + " / " + s.max_players),
    stat("rooms", s.sessions.length + " / " + s.max_sessions),
    stat("packets in/out per s", s.load.pkts_in + " / " + s.load.pkts_out),
    stat("KB in/out per s", kb(s.load.bytes_in) + " / " + kb(s.load.bytes_out)),
  );
  const motd = $("motd");
  motd.hidden = !s.motd;
  motd.textContent = s.motd;
}

// ---- the weekly challenge (#578): the server's `daily` object, null while it is off ----
const TIERS = ["Rookie", "Club", "Pro", "Ace", "Legend"];
function leftIn(ms) { // "3d 4h", "4h 12 min", "7 min"
  const min = Math.max(0, Math.floor(ms / 60000));
  const d = Math.floor(min / 1440);
  const h = Math.floor((min % 1440) / 60);
  if (d) return d + "d " + h + "h";
  if (h) return h + "h " + (min % 60) + " min";
  return min + " min";
}
function dailyTable(table, rows, total) {
  const head = el("tr", "", "", th("#", "r"), th("Driver"), th("Time", "r"), th("Pts", "r"));
  if (!rows.length) {
    table.replaceChildren(head, el("tr", "", "", td("No time yet", "dim")));
    return;
  }
  const trs = rows.map((r) => {
    const name = td(r.name, "name");
    name.append(" ", el("span", "chip", TIERS[r.tier] || ""));
    if (!r.official) name.append(" ", el("span", "chip warn", "unofficial"));
    // blind Sunday: a time the server hides is null
    return el("tr", "", "", td(r.place, "r"), name, td(r.ms === null ? "hidden" : lapTime(r.ms), "r"), td(r.points || "", "r"));
  });
  if (total > rows.length) trs.push(el("tr", "", "", td("", "r"), td("... " + (total - rows.length) + " more", "dim")));
  table.replaceChildren(head, ...trs);
}
// #838: which files an official time needs, and for an admin the Unpin button.
function renderPin(d) {
  const box = $("daily-pin");
  if (asking(box)) return;
  const when = d.pinned ? new Date(d.pinned.at_ms).toLocaleDateString() : "";
  const line = el("span", d.pinned ? "" : "warn", d.pinned ? "Official files pinned from " + d.pinned.name + "'s game on " + when : "No files pinned: no time is official yet");
  box.replaceChildren(line);
  if (d.pinned && may("admin") && last && last.status) {
    box.append(" ", confirmButton("Unpin", "Unpin? Times stop being official", () => send("daily unpin")));
  }
}
function renderDaily(d) {
  $("daily").hidden = !d;
  if (!d) return;
  $("daily-track").textContent = trackName(d.track) + " · " + carName(d.car);
  $("daily-week").textContent = d.week;
  // #733: a wet week names its rain (a server before the field has none: dry)
  const wet = !!d.weather && d.weather !== "dry";
  $("daily-weather").hidden = !wet;
  if (wet) $("daily-weather").textContent = d.weather + " rain";
  $("daily-blind").hidden = !d.blind;
  $("daily-meta").textContent = "ends in " + leftIn(d.ends_in_ms) + " · " + d.attempts + " new attempts a day · " + d.players + " player" + (d.players === 1 ? "" : "s") +
    " known · " + d.week_drivers + " with a time this week";
  const live = $("daily-live");
  live.hidden = !d.on_track.length && !d.queued;
  live.textContent = "On track now: " + (d.on_track.map((r) => r.name + " (" + r.laps_done + "/" + r.laps + (r.best_ms ? ", best " + lapTime(r.best_ms) : "") + ")").join(", ") || "nobody") +
    (d.queued ? " · " + d.queued + " waiting" : "");
  renderPin(d);
  dailyTable($("daily-week-table"), d.week_top, d.week_drivers);
  dailyTable($("daily-today-table"), d.today_top, d.today_drivers);
}

function memberRow(m, session, now) {
  const tr = el("tr");
  const name = td(m.name, "name");
  if (m.owner) name.append(" ", el("span", "you", "★"));
  if (m.away) name.append(" ", el("span", "chip warn", "away"));
  tr.append(name, td(carName(m.car)), td(m.ping_ms + " ms", "r"));
  const racing = session.phase === "racing" || session.phase === "finishing";
  if (racing && m.finished_ms !== null) {
    tr.append(td("✓ " + lapTime(m.finished_ms), "ready"));
  } else if (racing) {
    const lap = Math.min(m.laps_done, session.laps);
    tr.append(td(lap + "/" + session.laps + (m.best_lap_ms ? " · best " + lapTime(m.best_lap_ms) : "")));
  } else if (session.phase === "loading") {
    tr.append(td(m.loaded ? "✓ loaded" : "loading...", m.loaded ? "ready" : ""));
  } else {
    tr.append(td(m.ready ? "✓ ready" : "not ready", m.ready ? "ready" : ""));
  }
  return tr;
}

function roomCard(s, now, act) {
  const card = el("div", "card");
  const head = el("div", "room-head", "", el("span", "room-name", s.name));
  if (s.locked) head.append(el("span", "chip", "locked"));
  // #412: the room's races are recorded
  if (s.record) head.append(el("span", "chip rec", "rec"));
  head.append(el("span", "chip " + (s.phase === "racing" ? "racing" : s.phase === "lobby" ? "" : "orange"), s.phase));
  if (act) {
    head.append(el("span", "grow"), confirmButton("Close", "Close the room?", () => send("close " + s.id)));
  }
  card.append(head);
  let meta = trackName(s.track) + " · " + s.laps + " laps · " + s.members.length + " player" + (s.members.length === 1 ? "" : "s") +
    " (min " + s.min_players + ") · " + s.races + " race" + (s.races === 1 ? "" : "s") + " run";
  const secs = (at) => Math.max(0, Math.ceil((at - now) / 1000)) + " s";
  if (s.phase === "countdown" && s.go_ms !== null) meta += " · GO in " + secs(s.go_ms);
  else if (s.start_at_ms !== null) meta += " · starts in " + secs(s.start_at_ms);
  card.append(el("div", "meta", meta));
  const table = el("table");
  table.append(el("tr", "", "", th("Player"), th("Car"), th("Ping", "r"), th(s.phase === "racing" || s.phase === "finishing" ? "Laps" : "State")));
  for (const m of s.members) table.append(memberRow(m, s, now));
  card.append(el("div", "scroll", "", table));
  return card;
}

function renderRooms(s, act) {
  if (!s.sessions.length) {
    $("rooms").replaceChildren(el("div", "empty card", "No rooms open."));
    return;
  }
  $("rooms").replaceChildren(...s.sessions.map((x) => roomCard(x, s.now_ms, act)));
}

// A button that asks once: the first click turns it into the question for CONFIRM_MS, the second does it.
function confirmButton(label, ask, run) {
  const b = el("button", "btn small", label);
  b.type = "button";
  let timer = 0;
  b.addEventListener("click", () => {
    if (timer) {
      clearTimeout(timer);
      timer = 0;
      run();
      return;
    }
    b.textContent = ask || "Confirm?";
    b.classList.add("confirm");
    timer = setTimeout(() => {
      timer = 0;
      b.textContent = label;
      b.classList.remove("confirm");
    }, CONFIRM_MS);
  });
  return b;
}

// A poll (every 2 s) redraws the table a confirm button is in; leave it alone while one is asking, or the question
// would be gone before the second click.
const asking = (box) => !!box.querySelector(".confirm");

// #838: the Files column: this game's track and car files against the weekly challenge's pin.
function filesCell(f) {
  const c = td("");
  if (f === null || f === undefined) c.append(el("span", "dim", "-"));
  else if (f === "none") c.append(el("span", "chip warn", "no files"));
  else if (f === "unpinned") c.append(el("span", "dim", "nothing pinned"));
  else if (f === "same") c.append(el("span", "chip racing", "same as pin"));
  else {
    const n = (k, w) => (f[k] ? f[k] + " " + w + (f[k] === 1 ? "" : "s") : "");
    c.append(el("span", "chip warn", "differs: " + [n("tracks", "track"), n("cars", "car")].filter(Boolean).join(", ")));
  }
  return c;
}

function ipOf(addr) { // "1.2.3.4:5" or "[::1]:5" -> the address alone
  if (addr.startsWith("[")) return addr.slice(1, addr.indexOf("]"));
  const i = addr.lastIndexOf(":");
  return i < 0 ? addr : addr.slice(0, i);
}

// A viewer's answer has no addresses: no Address column and no buttons then.
function renderPlayers(a, act) {
  if (asking($("players"))) return;
  const pinned = !!(a.status.daily && a.status.daily.pinned);
  const rooms = new Map(a.status.sessions.map((x) => [x.id, x.name]));
  const head = [th("Id"), th("Name")];
  if (act) head.push(th("Address"));
  head.push(th("Ping", "r"), th("Room"), th("Idle", "r"), th("Connected", "r"), th("Resends", "r"));
  const showFiles = act && a.players.some((p) => p.files !== null && p.files !== undefined);
  if (showFiles) head.push(th("Files"));
  if (act) head.push(th(""));
  const rows = [el("tr", "", "", ...head)];
  for (const p of a.players) {
    const tr = el("tr");
    const name = td(p.name, "name");
    if (p.away) name.append(" ", el("span", "chip warn", "away"));
    tr.append(td(p.id, "r"), name);
    if (act) tr.append(td(p.addr || "-"));
    tr.append(td(p.ping_ms + " ms", "r"), td(p.session === null ? "-" : rooms.get(p.session) || "#" + p.session),
      td(ago(p.idle_ms), "r"), td(ago(p.connected_ms), "r"), td(p.resends, "r"));
    if (showFiles) tr.append(filesCell(p.files));
    if (act) {
      const actions = td("", "actions");
      // #838: pin this game's files, for an admin and a game that reported files that are not the pin already
      if (may("admin") && p.files !== null && p.files !== undefined && p.files !== "none" && p.files !== "same") {
        actions.append(confirmButton("Pin files", pinned ? "Replace the pin?" : "Pin " + p.name + "'s files?", () => send("daily pin " + p.id)));
      }
      actions.append(confirmButton("Kick", "Kick?", () => send("kick " + p.id)));
      if (p.addr) {
        const ip = ipOf(p.addr);
        actions.append(confirmButton("Ban", "Ban " + ip + "?", () => send("ban " + ip)));
      }
      tr.append(actions);
    }
    rows.push(tr);
  }
  if (!a.players.length) {
    const none = td("Nobody is connected.", "dim");
    none.colSpan = head.length;
    rows.push(el("tr", "", "", none));
  }
  $("players").replaceChildren(...rows);
}

function renderBans(a) {
  const ul = $("bans");
  const banned = a.banned || [];
  if (!banned.length) {
    ul.replaceChildren(el("li", "dim", "no bans"));
    return;
  }
  ul.replaceChildren(...banned.map((ip) => {
    const li = el("li", "", ip);
    li.append(confirmButton("Unban", "Unban?", () => send("unban " + ip)));
    return li;
  }));
}

function renderCounters(a) {
  $("counters").replaceChildren(...Object.entries(a.counters).map(([k, v]) => el("div", "", "", el("span", "", k.replaceAll("_", " ")), el("b", "", v))));
}

function renderLog(a) {
  const pre = $("log");
  const atEnd = pre.scrollTop + pre.clientHeight >= pre.scrollHeight - 8;
  pre.replaceChildren(...(a.log || []).map((l) => {
    const line = el("span", l.warn ? "w" : "", l.text + "\n");
    return el("span", "", "", el("span", "t", "[" + clock(l.ms) + "] "), line);
  }));
  if (atEnd) pre.scrollTop = pre.scrollHeight;
}

// #563: the server's race archive; hidden while it is empty (or the server keeps none)
function renderRaces(list) {
  $("races-box").hidden = !list.length;
  const rows = [el("tr", "", "", th("Date"), th("Track"), th("Laps", "r"), th("Name"), th("Players"), th("Size", "r"), th(""))];
  for (const r of list) {
    const when = new Date(r.time * 1000);
    const date = when.toLocaleDateString() + " " + when.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
    const players = r.players.map((p) => p.name + " (" + carName(p.car) + ")").join(", ");
    const link = el("a", "btn small", "Download");
    link.href = "api/races/" + encodeURIComponent(r.file);
    link.download = "";
    link.title = r.file;
    rows.push(el("tr", "", "", td(date), td(trackName(r.track)), td(r.laps, "r"), td(r.name || "-", "name"), td(players, "players"),
      td(kb(r.bytes) + " KB", "r"), el("td", "actions", "", link)));
  }
  $("races").replaceChildren(...rows);
}

// The roles the caller may give: those below its own (the owner token: every role).
function rolesBelowMe() {
  const mine = RANK[me && me.role] || 0;
  return ["viewer", "moderator", "admin"].filter((r) => RANK[r] < mine);
}

function roleSelect(current, roles, onChange) {
  const sel = el("select", "small");
  for (const r of roles) {
    const o = el("option", "", r);
    o.value = r;
    sel.append(o);
  }
  sel.value = current;
  sel.addEventListener("change", () => onChange(sel.value));
  return sel;
}

// #566: the accounts, with what the caller may change (`manage` comes from the server: no rank rules here).
function renderAccounts() {
  const box = $("accounts-box");
  box.hidden = !users || !may("admin");
  if (box.hidden) {
    usersShown = "";
    return;
  }
  // a poll redraws only what changed: a confirm button or an open role list is not taken away under the mouse
  const shown = JSON.stringify([users.accounts, me && me.role]);
  if (shown === usersShown) return;
  usersShown = shown;
  const roles = rolesBelowMe();
  const rows = [el("tr", "", "", th("Name"), th("Role"), th("Password"), th("Signed in", "r"), th(""))];
  for (const a of users.accounts) {
    const name = td(a.name, "name");
    if (me && a.name === me.name) name.append(" ", el("span", "you", "(you)"));
    const role = td("");
    if (a.manage) role.append(roleSelect(a.role, roles, (r) => usersSend("role " + a.name + " " + r)));
    else role.append(el("span", "chip" + (a.role === "admin" ? " orange" : ""), a.role));
    const pw = td("");
    if (a.expired) pw.append(el("span", "chip warn", "start password, expired"));
    else if (a.change) pw.append(el("span", "chip orange", "start password"));
    else pw.append(el("span", "dim", "own"));
    const actions = td("", "actions");
    if (a.manage) {
      actions.append(
        confirmButton("New start password", "Reset " + a.name + "?", () => usersSend("reset " + a.name)),
        confirmButton("Remove", "Remove " + a.name + "?", () => usersSend("del " + a.name)),
      );
    }
    rows.push(el("tr", "", "", name, role, pw, td(a.sessions, "r"), actions));
  }
  if (!users.accounts.length) {
    const none = td("No accounts yet.", "dim");
    none.colSpan = 5;
    rows.push(el("tr", "", "", none));
  }
  $("accounts").replaceChildren(...rows);
  const add = $("add-role");
  const keep = add.value;
  add.replaceChildren(...roles.map((r) => {
    const o = el("option", "", r);
    o.value = r;
    return o;
  }));
  add.value = roles.includes(keep) ? keep : roles[0] || "";
}

// The start password of `add` / `reset`: shown this once, until Done.
function showStartPassword(name, password) {
  $("start-pw-text").textContent = "The start password of " + name + ", shown this once. It works for 7 days; " + name +
    " chooses an own password at the first sign-in.";
  $("start-pw-value").textContent = password;
  $("start-pw-copy").hidden = !(navigator.clipboard && window.isSecureContext);
  $("start-pw").hidden = false;
}
function hideStartPassword() {
  $("start-pw").hidden = true;
  $("start-pw-value").textContent = "";
}

function renderMe() {
  const signed = !!me || forced;
  $("me").hidden = !signed;
  if (signed) {
    const owner = me && me.role === "owner";
    $("me-name").textContent = owner ? "owner token" : me ? me.name : "";
    $("me-role").textContent = forced ? "new password" : owner ? "owner" : me.role;
    $("me-role").className = "chip" + (forced ? " warn" : owner || me.role === "admin" ? " orange" : me.role === "moderator" ? " racing" : "");
  }
  $("signin-toggle").hidden = signed;
  $("signout").hidden = !signed;
  $("password-toggle").hidden = !me || forced || me.role === "owner";
  const owner = !!me && !forced && me.role === "owner";
  $("settings-open").hidden = !owner;
  if (!owner && $("settings").open) $("settings").close();
  $("signin-toggle").classList.toggle("on", !$("login-form").hidden);
  $("password-toggle").classList.toggle("on", !forced && !$("password-form").hidden);
}

function render() {
  renderMe();
  if (!last) return;
  const signed = may("viewer");
  const act = may("moderator");
  const s = last.status || last;
  renderStats(s);
  renderDaily(s.daily);
  renderRooms(s, act && !!last.status);
  $("admin").hidden = !signed || !last.status;
  if (signed && last.status) {
    renderPlayers(last, act && Array.isArray(last.banned));
    $("mod-tools").hidden = !act;
    $("motd-form").hidden = !may("admin");
    $("log-box").hidden = false; // a viewer's log holds only the lines without addresses (#567)
    $("log-title").textContent = act ? "Console" : "Log";
    $("console-form").hidden = !act;
    renderLog(last);
    if (act) renderBans(last);
    renderCounters(last);
    if (may("admin") && !motdFilled) {
      $("motd-input").value = s.motd;
      motdFilled = true;
    }
  } else {
    motdFilled = false;
  }
  renderAccounts();
}

// ---- the sign-in forms ----
function showLogin(open) {
  const f = $("login-form");
  f.hidden = !open;
  if (!open) return;
  $("password-form").hidden = true;
  if (accountsOn === false) loginMode = "token";
  $("login-account").hidden = loginMode !== "account";
  $("login-token").hidden = loginMode !== "token";
  $("login-switch").hidden = !accountsOn;
  $("login-switch").textContent = loginMode === "account" ? "Use the owner token" : "Use a name and password";
  $("login-title").textContent = loginMode === "account" ? "Sign in" : "Owner token";
  (loginMode === "account" ? $("login-name") : $("token-input")).focus();
  renderMe();
}

function showPassword(open) {
  $("password-form").hidden = !open;
  for (const id of ["pw-now", "pw-new", "pw-again"]) $(id).value = "";
  if (open) {
    $("login-form").hidden = true;
    $("password-title").textContent = forced ? "Choose your own password" : "Change your password";
    $("password-why").hidden = !forced;
    $("pw-cancel").hidden = forced;
    $("pw-now").placeholder = forced ? "Start password" : "Password now";
    $("pw-now").focus();
  }
  renderMe();
}

// Back to the public page; `why` goes to the status line.
function signedOut(why, ok) {
  auth = "";
  me = null;
  forced = false;
  users = null;
  clearConsole();
  saveAuth();
  hideStartPassword();
  $("password-form").hidden = true;
  if (why) setResult(why, ok === undefined ? false : ok);
  render();
}

// A refusal of the server that says the password must be changed first.
function mustChange() {
  if (!forced) {
    forced = true;
    users = null;
    showPassword(true);
    setResult("choose your own password first", false);
  }
}

// ---- talking to the server ----
const bearer = () => ({ Authorization: "Bearer " + auth });

async function answerOf(r) {
  try {
    return await r.json();
  } catch (e) {
    return { ok: false, text: "HTTP " + r.status };
  }
}

async function poll() {
  if (busy || document.hidden) return;
  busy = true;
  try {
    let data = null;
    if (auth && !forced) {
      const r = await fetch("api/admin", { cache: "no-store", headers: bearer() });
      if (r.status === 401) {
        signedOut(isKey() ? "the sign-in has ended: sign in again" : "token wrong, signed out");
      } else if (r.status === 404) {
        signedOut("this server has no admin part");
      } else if (r.status === 403) {
        const a = await answerOf(r);
        if (a.change) mustChange();
        else setResult(a.text, false);
      } else if (r.status === 429) {
        setResult("too many requests or wrong tokens: wait about 30 s", false);
      } else if (r.ok) {
        data = await r.json();
        if (!me && data.me.role === "owner") setResult("signed in with the owner token", true);
        me = data.me;
        if (may("admin")) await pollUsers();
        else users = null;
      } else {
        throw new Error("HTTP " + r.status);
      }
    }
    if (!data) {
      const r = await fetch("api/status", { cache: "no-store" });
      if (!r.ok) throw new Error("HTTP " + r.status);
      data = await r.json();
      accountsOn = !!data.accounts;
    }
    last = data;
    setLive("ok", "live");
    render();
    if (wantSettings && me && me.role === "owner") {
      wantSettings = false;
      openSettings();
    }
  } catch (e) {
    setLive("bad", "no answer");
  } finally {
    busy = false;
  }
}

// The accounts list for an admin or the owner token; the owner token on a server without accounts gets 404.
async function pollUsers() {
  const r = await fetch("api/users", { cache: "no-store", headers: bearer() });
  if (r.status === 404) {
    accountsOn = false;
    users = null;
  } else if (r.ok) {
    accountsOn = true;
    users = await r.json();
  }
}

// One console command to /api/admin. Answers { ok, text }; `quiet` leaves the status bar alone (the console shows it).
async function send(line, quiet) {
  let a;
  try {
    const r = await fetch("api/admin", { method: "POST", cache: "no-store", headers: bearer(), body: line });
    if (r.status === 401) {
      signedOut(isKey() ? "the sign-in has ended: sign in again" : "token wrong, signed out");
      return { ok: false, text: "signed out" };
    }
    a = await answerOf(r);
    if (r.status === 403 && a.change) {
      mustChange();
      return { ok: false, text: "choose your own password first" };
    }
    if (!quiet) setResult(line.split(" ")[0] + ": " + a.text, a.ok);
  } catch (e) {
    a = { ok: false, text: "no answer: " + e.message };
    if (!quiet) setResult(a.text, false);
  }
  poll();
  return a;
}

// One account change to /api/users; `add` and `reset` answer with a start password.
async function usersSend(line) {
  try {
    const r = await fetch("api/users", { method: "POST", cache: "no-store", headers: bearer(), body: line });
    if (r.status === 401) {
      signedOut("the sign-in has ended: sign in again");
      return;
    }
    const a = await answerOf(r);
    if (r.status === 403 && a.change) {
      mustChange();
      return;
    }
    setResult(a.text, a.ok);
    if (a.ok && a.password) showStartPassword(line.split(" ")[1], a.password);
  } catch (e) {
    setResult("no answer: " + e.message, false);
  }
  usersShown = "";
  poll();
}

async function signIn(name, password) {
  setResult("signing in...");
  try {
    const r = await fetch("api/login", { method: "POST", cache: "no-store", headers: { Authorization: "Login" }, body: name + "\n" + password });
    if (r.status === 404) {
      accountsOn = false;
      loginMode = "token";
      showLogin(true);
      setResult("this server has no accounts: sign in with the owner token", false);
      return;
    }
    const a = await answerOf(r);
    if (r.status === 503) {
      setResult("the server is busy: try again in a moment", false);
      return;
    }
    if (!r.ok || !a.key) {
      setResult(a.text, false);
      return;
    }
    auth = a.key;
    me = a.me;
    forced = !!(a.me && a.me.change);
    saveAuth();
    $("login-form").hidden = true;
    if (forced) showPassword(true);
    setResult(forced ? "signed in with a start password: choose your own" : "signed in as " + me.name + " (" + me.role + ")", true);
  } catch (e) {
    setResult("no answer: " + e.message, false);
  }
  poll();
}

async function signOut() {
  if (isKey()) {
    // the sign-in ends on the server too, not only on this page
    try {
      await fetch("api/logout", { method: "POST", cache: "no-store", headers: bearer() });
    } catch (e) { /* the key is forgotten here anyway */ }
  }
  last = null;
  signedOut("signed out", true);
  poll();
}

async function changePassword(now, next) {
  setResult("changing the password...");
  try {
    const r = await fetch("api/password", { method: "POST", cache: "no-store", headers: bearer(), body: now + "\n" + next });
    if (r.status === 401) {
      signedOut("the sign-in has ended: sign in again");
      return;
    }
    const a = await answerOf(r);
    if (!r.ok) {
      setResult(a.text, false);
      return;
    }
    // every sign-in of the account has ended; the answer has a new key for this page
    if (!a.key) {
      signedOut(a.text, true);
      showLogin(true);
      return;
    }
    auth = a.key;
    me = a.me;
    forced = false;
    saveAuth();
    showPassword(false);
    setResult(a.text, true);
  } catch (e) {
    setResult("no answer: " + e.message, false);
  }
  poll();
}

// ---- #634: Server Settings, every key of motorhead-server.cfg, for the owner token ----
const EDIT_CHIP = {
  live: ["live", "chip racing", "Takes effect at once when saved (timing and recording: in rooms made from then on)"],
  restart: ["after restart", "chip orange", "Saved to the file; the server takes it at its next start"],
  "read-only": ["read-only", "chip", "Change it in the settings file and restart the server"],
};

function settingsResult(text, ok) {
  const r = $("settings-result");
  r.className = ok === undefined ? "dim" : ok ? "ok" : "bad";
  r.textContent = text;
}

function settingControl(k) {
  if (k.edit === "read-only") {
    const shown = k.name === "WebToken" ? (k.value ? "set (not shown)" : "not set") : k.value || "none";
    return el("span", "ro" + (k.value ? "" : " none"), shown);
  }
  let c;
  if (k.choices.length) {
    c = el("select");
    for (const v of k.choices) {
      const o = el("option", "", v);
      o.value = v;
      c.append(o);
    }
  } else {
    c = el("input");
    c.spellcheck = false;
    c.autocomplete = "off";
  }
  c.value = k.value;
  c.dataset.key = k.name;
  c.setAttribute("aria-label", k.name);
  const changed = () => {
    const row = c.closest(".set-row");
    row.classList.toggle("changed", c.value !== k.value);
    row.classList.remove("bad");
    row.querySelector(".set-err").hidden = true;
  };
  c.addEventListener("input", changed);
  c.addEventListener("change", changed);
  return c;
}

function renderSettings() {
  const d = settingsData;
  $("settings-path").textContent = d.exists ? d.path : "no settings file yet: saving makes " + d.path;
  const body = [];
  let group = null;
  for (const k of d.keys) {
    if (k.group !== group) {
      group = k.group;
      body.push(el("h2", "", group || "Other"));
    }
    const [word, cls, tip] = EDIT_CHIP[k.edit];
    const chip = el("span", cls, word);
    chip.title = tip;
    const name = el("div", "set-name", "", el("i", "dot"), el("span", "", k.name), chip);
    if (k.flag) {
      const f = el("span", "chip warn", "command line");
      f.title = "Also set on the command line (--" + k.name.replace(/([a-z])([A-Z])/g, "$1-$2").toLowerCase() + "), which wins over the file at the next start";
      name.append(f);
    }
    const row = el("div", "set-row", "", name, el("div", "set-ctl", "", settingControl(k)), el("div", "set-help", k.help));
    const err = el("div", "set-err");
    err.hidden = true;
    row.append(err);
    row.dataset.key = k.name;
    row.dataset.find = (k.name + " " + k.help).toLowerCase();
    body.push(row);
  }
  $("settings-body").replaceChildren(...body);
  filterSettings();
}

function filterSettings() {
  const want = $("settings-search").value.trim().toLowerCase();
  for (const row of $("settings-body").querySelectorAll(".set-row")) row.hidden = !!want && !row.dataset.find.includes(want);
  // a group whose keys are all hidden hides its header too
  for (const h of $("settings-body").querySelectorAll("h2")) {
    let n = h.nextElementSibling;
    let any = false;
    while (n && n.tagName !== "H2") {
      if (!n.hidden) any = true;
      n = n.nextElementSibling;
    }
    h.hidden = !any;
  }
}

// The settings from the server; `keep` leaves the result line as it is (after a save).
async function loadSettings(keep) {
  const r = await fetch("api/settings", { cache: "no-store", headers: bearer() });
  if (r.status === 401) {
    signedOut("token wrong, signed out");
    return false;
  }
  const a = await answerOf(r);
  if (!r.ok) {
    setResult("settings: " + (a.text || "HTTP " + r.status), false);
    return false;
  }
  settingsData = a;
  renderSettings();
  if (!keep) settingsResult("Changed fields get an orange dot. Only they are saved.");
  return true;
}

async function openSettings() {
  try {
    $("settings-search").value = "";
    if (await loadSettings(false)) $("settings").showModal();
  } catch (e) {
    setResult("no answer: " + e.message, false);
  }
}

async function saveSettings() {
  const lines = [];
  for (const row of $("settings-body").querySelectorAll(".set-row.changed")) {
    const c = row.querySelector("[data-key]");
    lines.push(c.dataset.key + " " + c.value);
  }
  if (!lines.length) {
    settingsResult("nothing changed", true);
    return;
  }
  settingsResult("saving...");
  try {
    const r = await fetch("api/settings", { method: "POST", cache: "no-store", headers: bearer(), body: lines.join("\n") });
    if (r.status === 401) {
      signedOut("token wrong, signed out");
      return;
    }
    const a = await answerOf(r);
    if (!r.ok || a.errors) {
      for (const e of a.errors || []) {
        const row = e.key && $("settings-body").querySelector('.set-row[data-key="' + e.key + '"]');
        if (!row) continue;
        row.classList.add("bad");
        const err = row.querySelector(".set-err");
        err.textContent = e.text;
        err.hidden = false;
      }
      settingsResult(a.text || "HTTP " + r.status, false);
      return;
    }
    let text = a.text;
    if (a.live && a.live.length) text += " · now: " + a.live.join(", ");
    if (a.restart && a.restart.length) text += " · after a restart: " + a.restart.join(", ");
    if (a.flags && a.flags.length) text += " · the command line still sets " + a.flags.join(", ");
    settingsResult(text, a.ok);
    setResult("settings: " + text, a.ok);
    await loadSettings(true);
  } catch (e) {
    settingsResult("no answer: " + e.message, false);
  }
  poll();
}

$("settings-open").addEventListener("click", openSettings);
$("settings-close").addEventListener("click", () => $("settings").close());
$("settings-cancel").addEventListener("click", () => $("settings").close());
$("settings-save").addEventListener("click", saveSettings);
$("settings-search").addEventListener("input", filterSettings);

// ---- console (#817) ----
// A command line under the log: any command of the server's console (`help` lists them) goes to /api/admin, and the
// answer, `status` with its addresses too, is the transcript below. Up / Down recall the commands of this tab.
const CONSOLE_KEEP = 40;
let cmdHistory = []; // not `history`: that is the window's
let cmdAt = 0; // the command shown; cmdHistory.length = the line being typed, kept in cmdDraft
let cmdDraft = "";
try {
  cmdHistory = JSON.parse(sessionStorage.getItem("mh-console") || "[]").filter((l) => typeof l === "string").slice(-CONSOLE_KEEP);
} catch (e) { /* storage blocked or not ours: no recall */ }
cmdAt = cmdHistory.length;

function consoleEcho(line, a) {
  const out = $("console-out");
  out.hidden = false;
  out.append(el("span", "t", "> " + line + "\n"), el("span", a.ok ? "" : "w", a.text + "\n"));
  while (out.childNodes.length > 2 * CONSOLE_KEEP) out.firstChild.remove();
  out.scrollTop = out.scrollHeight;
}

// The transcript may hold addresses: it goes with the sign-in.
function clearConsole() {
  $("console-out").replaceChildren();
  $("console-out").hidden = true;
}

$("console-form").addEventListener("submit", async (ev) => {
  ev.preventDefault();
  const input = $("console-input");
  const line = input.value.trim();
  if (!line) return;
  input.value = "";
  if (cmdHistory[cmdHistory.length - 1] !== line) cmdHistory.push(line);
  cmdHistory = cmdHistory.slice(-CONSOLE_KEEP);
  cmdAt = cmdHistory.length;
  try { sessionStorage.setItem("mh-console", JSON.stringify(cmdHistory)); } catch (e) { /* not kept */ }
  consoleEcho(line, await send(line, true));
});
$("console-input").addEventListener("keydown", (ev) => {
  const input = ev.target;
  if (ev.key === "Escape") {
    input.value = "";
    cmdAt = cmdHistory.length;
  } else if ((ev.key === "ArrowUp" || ev.key === "ArrowDown") && cmdHistory.length) {
    ev.preventDefault();
    if (cmdAt === cmdHistory.length) cmdDraft = input.value;
    cmdAt = Math.max(0, Math.min(cmdHistory.length, cmdAt + (ev.key === "ArrowUp" ? -1 : 1)));
    input.value = cmdAt === cmdHistory.length ? cmdDraft : cmdHistory[cmdAt];
  }
});

// ---- controls ----
function form(id, input, make) {
  $(id).addEventListener("submit", (ev) => {
    ev.preventDefault();
    const v = $(input).value.trim();
    const line = make(v);
    if (line) {
      send(line);
      if (id !== "motd-form") $(input).value = "";
    }
  });
}
form("ban-form", "ban-input", (v) => v && "ban " + v);
form("say-form", "say-input", (v) => v && "say " + v);
form("motd-form", "motd-input", (v) => "motd " + v);

$("signin-toggle").addEventListener("click", () => showLogin($("login-form").hidden));
$("login-switch").addEventListener("click", () => {
  loginMode = loginMode === "account" ? "token" : "account";
  showLogin(true);
});
$("login-form").addEventListener("submit", (ev) => {
  ev.preventDefault();
  if (loginMode === "account") {
    const name = $("login-name").value.trim();
    // a password is never trimmed: the server takes it as it is
    const password = $("login-password").value;
    $("login-password").value = "";
    if (name && password) signIn(name, password);
    return;
  }
  const v = $("token-input").value.trim();
  $("token-input").value = "";
  if (!v) return;
  if (v.startsWith(KEY_PREFIX)) {
    setResult("that is a sign-in key, not the owner token", false);
    return;
  }
  auth = v;
  forced = false;
  saveAuth();
  $("login-form").hidden = true;
  setResult("checking the token...");
  poll();
});
$("signout").addEventListener("click", signOut);
$("password-toggle").addEventListener("click", () => showPassword($("password-form").hidden));
$("pw-cancel").addEventListener("click", () => showPassword(false));
$("password-form").addEventListener("submit", (ev) => {
  ev.preventDefault();
  const now = $("pw-now").value;
  const next = $("pw-new").value;
  if (!now || !next) return;
  if (next !== $("pw-again").value) {
    setResult("the two new passwords are not the same", false);
    return;
  }
  for (const id of ["pw-now", "pw-new", "pw-again"]) $(id).value = "";
  changePassword(now, next);
});
$("add-form").addEventListener("submit", (ev) => {
  ev.preventDefault();
  const name = $("add-name").value.trim();
  const role = $("add-role").value;
  if (!name || !role) return;
  $("add-name").value = "";
  usersSend("add " + name + " " + role);
});
$("start-pw-done").addEventListener("click", hideStartPassword);
$("start-pw-copy").addEventListener("click", () => {
  navigator.clipboard.writeText($("start-pw-value").textContent).then(() => setResult("copied", true), () => setResult("could not copy", false));
});
document.addEventListener("visibilitychange", poll);
document.addEventListener("visibilitychange", pollRaces);

async function pollRaces() {
  if (document.hidden) return;
  try {
    const r = await fetch("api/races", { cache: "no-store" });
    if (r.ok) renderRaces(await r.json());
  } catch (e) { /* the status poll says when the server does not answer */ }
}

poll();
pollRaces();
setInterval(poll, POLL_MS);
setInterval(pollRaces, RACES_MS);
