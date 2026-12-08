# Hosting a Motorhead server

`motorhead-server` is the program behind Motorhead's Internet races. It lists the race rooms, passes the cars from
one player to the others and keeps the start and the finish fair. It needs no game data and no graphics, and almost
no CPU: a small VPS or a spare PC at home will do. Linux, FreeBSD and Windows 11 (x86-64).

Players reach it from the game's Multi player page (Remaster menu): the INTERNET tab takes the server's address, and
its rooms appear. For a race with friends that does not need a server that stays up, HOST ON THIS PC on the same page
runs the same server inside the game.

## What you need

- **A machine that is on while people race.** One full room of 8 players uses about 1.1 Mbit/s of upload; every room
  at the same time uses that much again. Memory and processor are hardly worth a number.
- **One UDP port that can be reached from the Internet,** 16000 unless you change it. UDP, not TCP. A VPS has a public
  address already. At home you forward the port on your router, and it only works if your provider gives you your
  own public IPv4 address (not one shared with other customers). If the router cannot forward ports, rent the VPS.
- **The same version as the players.** A game and a server of different versions refuse each other: the player is told
  that the server runs a different version. When you update the game, update the server too.

The download holds the program, this guide as `README.md`, the settings file `motorhead-server.cfg`, and for Linux
the service file `motorhead-server.service` (FreeBSD: the rc.d script `motorhead_server.rc`).

## Quick start

1. Unpack the download somewhere. Open `motorhead-server.cfg` in a text editor and change `Name` (and `Motd`). Every
   other value is a sensible default.
2. Start the program in that folder: `./motorhead-server` (Linux, FreeBSD) or `motorhead-server.exe` (Windows). It prints
   where it listens, which settings file it read and, with a ban file, how many bans it knows:

   ```
   2026-11-17 08:23:48 motorhead-server 0.9.3 "My Motorhead server" listens on UDP 0.0.0.0:16000 (protocol 4; up to 32 sessions, 128 players)
   2026-11-17 08:23:48 settings: /srv/motorhead/motorhead-server.cfg
   2026-11-17 08:23:48 0 banned addresses in /srv/motorhead/bans.txt
   ```
3. Open the port (next part).
4. In the game: MULTI PLAYER, INTERNET, type `your.address:16000` (the port can be left out when it is 16000). The
   game remembers the address. Ask a friend outside your own network to try it as well: that is the real test.

## Opening the port

The port has to get through every door between the Internet and the program:

- **A VPS's own firewall** (the provider's panel calls it a firewall or security group): allow inbound UDP 16000.
- **The machine's firewall.** Ubuntu and Debian with ufw: `sudo ufw allow 16000/udp`. Fedora and others with
  firewalld: `sudo firewall-cmd --permanent --add-port=16000/udp && sudo firewall-cmd --reload`. Windows (an
  administrator's console): `netsh advfirewall firewall add rule name="Motorhead server" dir=in action=allow protocol=UDP localport=16000`.
  FreeBSD with pf: add `pass in proto udp to port 16000` to `/etc/pf.conf` and run `service pf reload` (with ipfw:
  `ipfw add allow udp from any to me 16000`).
- **A home router:** forward UDP 16000 to the machine, and give that machine a fixed address in the router so that the
  forward does not stop working when it changes. A free dynamic-DNS name saves your friends from typing an address
  that changes.

On Linux `ss -ulpn | grep 16000` shows that the program is listening (FreeBSD: `sockstat -4l -P udp | grep 16000`). If the game says the server did not answer, the
trouble is almost always one of these doors, and almost always the router or the provider's firewall.

## Linux with systemd

The service file runs the server as a temporary user of its own that can write one folder and use one UDP socket,
nothing else, and starts it again after a crash. As root (or with `sudo`), in the folder you unpacked the download to:

```sh
install -d /opt/motorhead-server /etc/motorhead-server
install -m 755 motorhead-server /opt/motorhead-server/
install -m 644 motorhead-server.cfg /etc/motorhead-server/
install -m 644 motorhead-server.service /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now motorhead-server
```

Then `systemctl status motorhead-server` and `journalctl -u motorhead-server -f` show how it is doing. Change the
settings in `/etc/motorhead-server/motorhead-server.cfg` and `systemctl restart motorhead-server`. The ban list is
kept in `/var/lib/motorhead-server/bans.txt` and the web page's accounts in `/var/lib/motorhead-server/users.txt`:
the service file puts them there whatever `BanFile` and `WebUsers` say; the log files (see "Log files") go to
`/var/lib/motorhead-server/logs` the same way.

- **From a source checkout,** `scripts/deploy-server.sh user@host --install` does all of the above over SSH, for the
  server and the Discord poster of "Discord feed" (`--no-discord`: the server only, `--no-server`: the poster only,
  `--dev`: the development pair of "Two servers on one machine"). It runs both services as the system user
  `motorhead` instead of `DynamicUser`, installs the program as `/opt/motorhead/motorhead-server` and writes
  `/etc/motorhead-server/motorhead-server.cfg` from the sample with `Port`, `WebPort` 16080, a new `WebToken` (shown at
  the end), `Name` (`--name TEXT`) and, with the poster, `Daily On`, `DailyDir` and `FeedFile` in the state folder.
  A unit or settings file that is already there is replaced and kept beside it as `.bak`; the script lists them, with
  the ports and data folders that change, and asks first. `--dry-run` writes the files into a local folder to read
  and changes nothing on the host. Change the other settings afterwards in the file or on the web page.
- **Updating:** replace `/opt/motorhead-server/motorhead-server` and restart the service (from a source checkout,
  `scripts/deploy-server.sh user@host` builds, uploads and restarts it and the Discord poster for you, without touching
  their settings; the same `--no-discord`, `--no-server` and `--dev`, `--dir` names another install folder).
  Everybody connected is told that the server is closing, and their games say SERVER CLOSED at once (`--no-server`
  updates only the poster and closes nothing).
- **Stopping** (`systemctl stop`) does the same: the service is stopped with SIGTERM, and the server tells every
  player goodbye before it ends.
- **A mistake in the settings** is not retried: the service stays stopped and the journal names the line.
- **Below port 1024:** the service file explains the two lines to change; the default port needs nothing.
- **No console.** A service has no keyboard, so the commands of the console part below are not available. To have
  them, run the program by hand instead of the service, where you can type to it (in `tmux` or `screen`), as an
  ordinary user and with a settings file whose `BanFile` is in a folder that user can write. To ban an address and keep
  the service, stop it, add the address to `/var/lib/motorhead-server/bans.txt` as root (one address per line) and
  start it again.

### Two servers on one machine

A development server can run beside the production one (to try a new build with real games without touching the live
server's bans, accounts, weekly challenge or race archive). They share nothing but the program's source; give the
second one its own:

| | Production | Development |
|---|---|---|
| Unit | `motorhead-server.service` | `motorhead-server-dev.service` |
| Program and settings | `/opt/motorhead-server/` | `/opt/motorhead-dev/` |
| State folder | `/var/lib/motorhead-server/` | `/var/lib/motorhead-server-dev/` |
| `Port` (UDP) | 16000 | 16001 |
| `WebPort` (TCP) | 16080 | 16081 |
| Poster unit (if used) | `motorhead-discord.service` | `motorhead-discord-dev.service` |
| Poster program | `/opt/motorhead-discord/` | `/opt/motorhead-discord-dev/` |
| Poster settings | `/etc/motorhead-discord/` | `/etc/motorhead-discord-dev/` |
| Poster state folder | `/var/lib/motorhead-discord/` | `/var/lib/motorhead-discord-dev/` |

Copy the unit file and change the unit's name in its comments, `ExecStart` (program, `--config`, and the state folder
in `--ban-file`, `--web-users`, `--log-dir`), `ReadWritePaths`, `StateDirectory` and `WorkingDirectory`. In the settings
change `Port`, `WebPort`, `Name` (so the server list tells them apart), a `WebToken` of its own, and every path under the
state folder (`RecordDir`, `DailyDir`): a path in the production folder is read-only for the other unit, and the server
then stops at its start and says so. Open UDP 16001 in the firewall and the router. A reverse proxy for the dev web
page needs its own site name pointing at `127.0.0.1:16081` (`WebHosts` for Caddy, see "Plain HTTP").
A second poster (see "Discord feed") gets a copy of its unit file the same way: change `ExecStart` (program and
`--config`), `After`, `StateDirectory` and `WorkingDirectory`. In its settings point `FeedFile` at the development
server's feed and `StateFile` at its own state folder, and use another channel's `WebhookUrl`, so that test posts stay
out of the live channel.

`scripts/deploy-server.sh user@host --install --dev [--art DIR]` sets the second pair up in one go (program in
`/opt/motorhead-dev/`, settings in `/etc/motorhead-server-dev/` and `/etc/motorhead-discord-dev/`, ports 16001 and
16081, `Name` "Motorhead server (dev)"; it asks for the dev channel's webhook). Afterwards
`scripts/deploy-server.sh user@host --dev` updates the second units (server and poster); without `--dev` it works on
production.
Players add `HOST:16001` to the game's server list.

## FreeBSD with rc.d

The rc.d script runs the server as an ordinary user of its own (`motorhead`) under `daemon(8)`: it is started at boot,
started again five seconds after a crash, and its log goes to syslog. As root, in the folder you unpacked the download
to (the program is built for FreeBSD 14 on x86-64 and runs on 14 and 15; on ARM64, build it yourself, see below):

```sh
pw useradd motorhead -d /nonexistent -s /usr/sbin/nologin -c "Motorhead server"
install -d /usr/local/etc/motorhead-server
install -m 755 motorhead-server /usr/local/sbin/
install -m 644 motorhead-server.cfg /usr/local/etc/motorhead-server/
install -m 755 motorhead_server.rc /usr/local/etc/rc.d/motorhead_server
sysrc motorhead_server_enable=YES
service motorhead_server start
```

Then `service motorhead_server status` and `tail -f /var/log/messages | grep motorhead-server` show how it is doing.
Change the settings in `/usr/local/etc/motorhead-server/motorhead-server.cfg` and `service motorhead_server restart`.
The ban list is kept in `/var/db/motorhead-server/bans.txt` and the web page's accounts in
`/var/db/motorhead-server/users.txt`: the script puts them there whatever `BanFile` and `WebUsers` say.

- **Updating:** replace `/usr/local/sbin/motorhead-server` and restart the service. Everybody connected is told that
  the server is closing, as under Linux. `service motorhead_server stop` sends SIGTERM and does the same.
- **A mistake in the settings** makes the script try again every five seconds: read the log, which names the line.
- **Other settings of the service** (`sysrc motorhead_server_user=...`, `motorhead_server_config=...`,
  `motorhead_server_flags="--port 16001"`) are the variables at the top of the script.
- **Building it on FreeBSD yourself:** `pkg install rust git`, clone the source, then
  `cargo build --release -p motor-net --bin motorhead-server`; the program is `target/release/motorhead-server`. (Without
  git the version shows `nogit` after the number; set `MOTOR_GIT_HASH` to put the commit there. If the Rust of `pkg` is
  too old for the source, install a current one with `rustup` instead.)
- **No console,** as under Linux: to type commands, run the program by hand in `tmux`.

## Windows

1. Unzip the download, for example to `C:\MotorheadServer`, and edit `motorhead-server.cfg` with Notepad.
2. Allow the port in the firewall (the `netsh` line above), or say yes when Windows asks the first time.
3. Run `motorhead-server.exe` in a Command Prompt or PowerShell window opened in that folder, or double-click it. The
   window is the console. `Ctrl+C` or closing the window stops the server after the players were told goodbye. To keep
   the log in a file, nothing is needed: the server writes it beside `motorhead-server.cfg` (see "Log files").

To start it with the machine and without anybody logged in, use Task Scheduler ("Create Task", "Run whether user is
logged on or not", trigger "At startup", action "Start a program" with the folder as "Start in"), or a service wrapper.
A task that is ended from Task Scheduler may end the program without its goodbye; the players' games then notice
after ten to thirty seconds. `Bind ::` listens for IPv6 only on Windows: run a second server for IPv4.

## The settings

`motorhead-server.cfg` has the full explanation of every key in its comments. The program reads, in this order,
`--config FILE`, `motorhead-server.cfg` in the folder it is started in, or `motorhead-server.cfg` next to the program.
One `Key value` per line; a line that starts with `#` or `//` is a comment. Nothing is cut off the end of a line, so
the message of the day may hold a web address. A flag is a key in lower case with dashes and wins over the file:
`--max-sessions 8` is `MaxSessions 8`. A key or value the server cannot use stops it from starting, with the line.

| Key | Default | What it does |
|---|---|---|
| `Port` | 16000 | The UDP port. |
| `Bind` | 0.0.0.0 | The address to listen on: every IPv4 interface. `::` is every IPv6 one (on Linux usually IPv4 too; on FreeBSD and Windows IPv6 only). |
| `Name` | Motorhead server | Shown in the game's server list, up to 32 characters. |
| `Motd` | none | A line from the server in the chat of a room, for each player who enters it, up to 120 characters. |
| `MaxSessions` | 32 | Rooms at the same time. |
| `MaxClients` | 128 | Connected players, in a room or only looking. |
| `MaxPerAddress` | 8 | Connections from one address: a family behind one router. |
| `BanFile` | none | Where bans are kept between runs. Relative paths are meant from the settings file's folder. |
| `LogLevel` | normal | `quiet`: start, stop, your commands and warnings, no names and addresses of ordinary play. `normal`: also who connects and leaves, rooms and races. `verbose`: also every handshake and refusal. |
| `LogStats` | 60 | Seconds between the `stats` log lines (0 = off), see "Reading the stats line" below. Shown at `normal` and `verbose`. |
| `LogFiles` | On | The log also goes into a file per UTC day (see "Log files"). |
| `LogDir` | the settings file's folder | The folder of the log files; relative paths are meant from the settings file's folder. |
| `LogKeep` | 90 | Days a zipped log is kept (0 = for ever). |
| `Telemetry` | On | Lines about car states that cannot be right, and one line per race and weekly run (see "Reading the telemetry lines"). Shown at `normal` and `verbose`. |
| `SeatTimeout` | 30 | Seconds a player who went quiet keeps the seat in a room (5 to 30; the game itself gives up after 30). |
| `RejoinTimeout` | 90 | Seconds the car of a racer whose game was closed or crashed stays in the running race, counted from the last time the game was heard (30 to 300). Started again within this time, the game can take its place back. |
| `ReadyDelay` | 5 | Seconds from "everybody is ready" to the race loading. |
| `LoadTimeout` | 60 | Seconds the start waits for a game that is still loading; it is left out of the race after that. A game that said it builds its shaders (the log line "builds its shaders") may also be silent this long, instead of `SeatTimeout`: its screen can stop while the shaders compile. |
| `StartLead` | 13 | Seconds from "everybody has loaded" to GO. The game's fly-by and countdown take 12: leave it. |
| `FinishTimeout` | 60 | Seconds a race goes on after the first car has finished. |
| `MinLap` | 5 | A lap shorter than this many seconds is not believed (0 = off). |
| `Record` | On | Whether the owner of a room can switch race recording on. The server keeps the last recorded race of each room in memory and sends it to the players who save it. |
| `RecordMaxMb` | 8 | A recording stops at this size in MB (1 to 256); 8 cars take about 0.5 MB a minute. |
| `RecordDir` | none | The race archive: every recorded race is also kept as a file here (`DATE-NAME.MHNT`, the date in UTC), and the web interface lists them for anyone to download. Relative paths are meant from the settings file's folder; the folder is made if needed, and one that cannot be written stops the server at its start. None = in memory only. |
| `RecordKeep` | 20 | The archive keeps this many recorded races, the newest (1 to 1000). |
| `TapeRate` | 256 | KB per second a recording is sent to one player at most. |
| `WebPort` | 0 | The TCP port of the web interface; 0 = off. See [The web interface](#the-web-interface). |
| `WebBind` | 127.0.0.1 | Where the web interface listens: this machine only. |
| `WebToken` | none | The web interface's owner token, 16 to 128 characters without spaces: it may do everything, also with accounts. None = nobody can sign in with a token. |
| `WebUsers` | none | The file of the web page's accounts (see [Accounts](#accounts)), resolved like `BanFile`. Read at start and written back at once (only the server's user may read it); a line it cannot understand or a file it cannot write stops the server. None = no accounts. The service files set it. |
| `WebProxy` | none | The address of a reverse proxy in front of the web interface: from that address only, the visitor's address is taken from `X-Forwarded-For`. See [Limits](#limits-of-the-web-interface). |
| `WebHosts` | none | The names the web page may be opened under besides IP addresses and `localhost`, separated by spaces or commas (`status.example.org`, no port). A request for any other name gets "421". Behind Caddy, the site's name goes here; nginx as in the guide needs nothing. See [Limits](#limits-of-the-web-interface). |
| `WebDev` | Off | On for a development server: its web page's tab icon is the blue dev rack instead of the orange one (`/favicon.ico`, `/icon.png`). |

The weekly challenge (#578) gives every player the same track, car and weather for one UTC week. A server with `Daily On` rolls
each week's track, car and weather and keeps them, its players, their times and their reputation in `DailyDir`. It has a permanent weekly
room (the WEEKLY CHALLENGE card on the game's INTERNET tab, the first line of the Classic page's list) where players run
their attempts, and the `daily` commands below. The server keeps every player's best lap of the week in `DailyDir/tapes/`
and sends each run a LEADER and a MY BEST ghost car from them.

| Key | Default | What it does |
|---|---|---|
| `Daily` | Off | The weekly challenge: one track, car and weather for everybody for a UTC week (Monday 00:00 to Monday 00:00). On needs `DailyDir`. |
| `DailyTracks` | 1 2 3 4 5 6 7 8 | The tracks a week may roll, separated by spaces or commas. A track does not come back within 3 weeks while the list has others. A week already rolled keeps its track when you change the list. |
| `DailyCars` | 1 2 3 4 5 6 7 8 9 10 | The cars a week may roll (1 to 14; 11 to 14 are the patch 3.0 cars not every install has). |
| `DailyRain` | 25 | A week rolls wet this often, in percent (0 to 100; 0 = always dry): light or heavy rain, half each, the same for every run of the week. RedRock (track 1) is never wet. A week already rolled keeps its weather; weeks rolled before the server had this key are dry. The log, `daily`, `daily reroll` and the web page name the weather (the page only for a wet week). |
| `DailyAttempts` | 10 | New attempts every UTC day (1 to 50). |
| `DailyBank` | 30 | The most attempts a player can have saved up (1 to 350, at least `DailyAttempts`). |
| `DailyBlind` | On | In the week's last 24 hours a new top-10 time shows only as a place until the week closes. |
| `DailyTapeMb` | 64 | Disk the best-lap ghosts may take, in MB (1 to 4096); a lap takes about 100 KB. Over it, older weeks' records go first, then this week's slowest laps; this week's top 3 always stay. |
| `DailyDir` | none | The weekly challenge's folder, resolved like `BanFile`: its `salt` (keep it: the players are known by it), `players.txt` (with each player's attempt bank), `weeks/` (one file per week: the roll and every day's results), `reputation.txt`, `reference.txt` (after `daily pin`), `aliases.txt` (after `name move`, #865) and `tapes/` (one best lap per player and week; a finished week keeps its top 3 as a record). Made at the start if it is not there; a file in it the server cannot read stops the start, except a tape, which is left out and named in the log. A tape is a race recording: copy it into the game's `Demos` folder to watch it in the Ghost list. |
| `DailyMax` | 32 | Players in the weekly room at most (1 to 1024). |
| `DailyGrace` | 30 | Minutes a run that started before midnight (or Monday 00:00) still counts for the old day (or week) (0 to 240). |
| `FeedFile` | none | A feed of what happens in the weekly challenge, for a Discord poster (`motorhead-discord`, #784): a new week, a lap that takes a place in the top 10 or improves the leader's time, blind Sunday, the week's final top 10 with tier promotions, a season's podium. One JSON line each is appended to this file, resolved like `BanFile`; its folder is made at the start, and a file the server cannot append to stops the start. Needs `Daily On`. Names only, never keys or addresses, and nothing blind Sunday hides. The server remembers the last 500 events of the file, so a restart tells nothing twice. Empty = no feed. Setting up the poster: "Discord feed" below. |
| `ReserveNames` | Off | #865: a name belongs to the first player key (the game's `player.key`) that uses it on this server, in every room: another key, or a game without a key, that comes with it is refused at connect ("name taken"). Names compare without case and with runs of spaces as one. The default name `Player` stays free for everybody and is never claimed. A name with other characters than the game's name field takes (printable ASCII and space) is refused. A claim lapses 90 days after the player's last visit (or last weekly lap); `name release NAME` frees it at once, `name move NAME CODE` gives it to a player's new key (see "Giving a name back"). Keeps the keys' hashes and the claims in `DailyDir` (`salt`, `players.txt`, the weekly challenge's own files), so it needs `DailyDir`, with `Daily` On or Off. With it, records are kept by key even with `Daily Off` (times from before the switch stay under the name, as separate rows). Changed at the next start. |
| `Records` | Off | Keep the official race times and weekly laps for a leaderboard (`RecordsDir/records.txt`). A time is official with the default tuning and an allowed install's track and car files (the 1998 release or patch 3.0, #864) or the weekly challenge's pinned ones (`Daily On` and `daily pin ID`); no pin is needed for the allowed installs. The players' names are kept and published on the web interface (`/api/records`, [records-api.md](records-api.md)), never their addresses or keys. |
| `RecordsDir` | none | The records' folder, resolved like `BanFile` (under the shipped systemd service give a folder in its state folder, `/var/lib/motorhead-server/records`: the settings file's folder is read-only there). Needed while `Records` is On. Made at the start if it is not there. `records.txt` is one line per official finisher or weekly lap, appended as they come; a line the server cannot read is skipped and counted in the start log. |
| `RecordsTop` | 10 | The places each table of `/api/records` gives, the fastest first (1 to 100). |
| `Upload` | Off | Write each official race, and each official weekly-challenge lap, as a report file (one JSON document with the recording, #835; a weekly lap is a one-lap report with its ghost tape) into `UploadDir`, for the uploader to send to the leaderboard site (`motorhead-upload` sends them on, see "Upload to motorhead.cc"). Official as for `Records`: the default tuning and an allowed install's or the pinned files. While it is On every race is recorded (as with `/record`, capped by `RecordMaxMb`), but only a race the owner named with `/record` goes to the race archive and to the players. A room takes the setting when it is made. |
| `UploadDir` | none | The report files' folder, resolved like `BanFile` (under the shipped systemd service give a folder in its state folder). Needed while `Upload` is On; made at the start. One `<race id>.json` per official race, written as `<race id>.tmp` and renamed, so a reader never sees half a file. Each document holds the schema 1.0 fields (race id, start time, track, laps, conditions, results, the recording in base64) without the site's API key. A race's recording is about 0.5 MB a minute before the base64's third. |

The game makes a small `player.key` file beside its settings.cfg at its first start: the player's identity on servers
with the weekly challenge or `ReserveNames On` (the server keeps only a hash of it). Losing it means starting again under a new
identity; a player who plays on a second PC copies the file there.

**What the key does not stop** (#865): the game sends the key itself, unencrypted, and the same key to every server. Someone who reads
the player's traffic, or the operator of any server the player visits, can copy it and be that player elsewhere. Names are claimed
per server, and look-alike letters (`l` and `I`, `0` and `O`) count as different. Anybody can make new keys and take names nobody
uses yet. Signing instead of sending the key is #866.

**A player who lost the key file** (new PC, deleted file) starts again as a new player: no reputation, a fresh first day of attempts, and
the weekly room (or, with `ReserveNames On`, the server at connect) says the name is taken (`NameTaken`) as long as the old key holds it.
An unused claim lapses by itself after 90 days without a weekly lap (with `ReserveNames On`: without a visit). Back up `DailyDir` with its `salt`: the server
knows players only by a hash made with it, so a lost `salt` makes every player a stranger.

**Giving a name back** (#865, `ReserveNames On`). The server cannot give the old key back, but it can move the name, with
the weekly standing and attempts, reputation, ghosts and leaderboard times, to the player's new key:

1. The player connects with the new key and the old name. The NAME TAKEN screen shows a code (`YOUR CODE · 3F9A-C21B`);
   the player sends it to you.
2. Check who is asking by your own means (the code is not a secret: it only says which key was refused). Moving a name to
   the wrong person gives them the real player's history.
3. `name codes` lists the codes the server got since its start (the newest 32): name, code, how long ago, and why.
4. `name move NAME CODE`. The new key is that player from now on; the old key, and any earlier key moved to it, no
   longer counts on this server (it is refused with NAME TAKEN). Both keys' connections end. It is kept in
   `DailyDir/aliases.txt`; nothing else is rewritten.

Each server is a separate move: the player asks every server's admin. A name that lapsed (90 days unused) and that another key
took is logged with that key's code (`names: NAME was free ...`); if it was the same player, `name move NAME CODE` merges the old history
into the new key (what the new key did between the takeover and the move is left behind). A move is refused for a code the
server does not know, for a key that holds a name of its own, and for a key that has been moved already. `name release NAME`
(also `daily release NAME`) just frees a name, without its history; on a server with the weekly challenge but without
`ReserveNames`, that is the only way (there are no codes).

`--verbose` is `--log-level verbose`; `--version` and `--help` do what they say.

## The console

Where you can type to the program (a window, `tmux`), these commands work. What they did is in the log.

| Command | |
|---|---|
| `status` | The players, the rooms and who is in them (the weekly room too), the traffic and what the limits dropped. |
| `help` | The commands. |
| `say TEXT` | A line from the server in the chat of everybody connected. |
| `motd TEXT` | A new message of the day from now on; `motd` alone switches it off. Until the next start: put it in the settings file to keep it. |
| `kick ID` | Disconnects a player. The IDs are the ones `status` shows. |
| `close ID` | Closes a room, and everybody in it is sent back to the list. |
| `ban IP` | Disconnects the address and refuses it from now on, also after a restart when `BanFile` is set. An IPv6 address bans its whole /64. |
| `unban IP` | Lifts a ban. |
| `daily` | The weekly challenge in one line: the week, track, car and weather, the time left, who is in the room and on the track, the top 3 of the week and of today. |
| `daily strike NAME` | The player's times of this week no longer count (the attempts stay used), and nobody chases that lap as a ghost any more. A day that is already over gives its points again without them. |
| `daily replay NAME` | The player's best lap of this week, the one its ghost drives: its time and file. With `RecordDir` it also goes into the race archive, where the web page lists it for download. |
| `daily reroll` | Another track and car for this week, with a new weather draw for the new track. Only before anybody has used an attempt this week. |
| `daily pin ID` | The track and car files of this connected player's game become the reference: from the next run on, a time set with them is official too, besides the allowed installs' (1998, patch 3.0; #864); other files make it unofficial. |
| `daily unpin` | Takes the pin away (the web page's **Unpin** button, #838): only the allowed installs' files are official then. |
| `daily release NAME` | Frees a name in the weekly challenge (with `ReserveNames On`: on the whole server, also with `Daily Off`). Same as `name release NAME`. |
| `name codes` | The codes of player keys refused a name at connect, or that took over a lapsed name, newest first (#865; kept in memory, the last 32). No addresses. Admin role. |
| `name move NAME CODE` | Moves the name, with its weekly standing, reputation, ghosts and times, to the key of the code; the old key no longer counts on this server (see "Giving a name back"). Admin role. |
| `name release NAME` | Frees a name (as `daily release NAME`), without moving its history. Admin role. |
| `records strike NAME` | Every record of the player now called NAME (any case) is gone, from the leaderboard and from `records.txt` (`Records On`; moderator role). |
| `quit` | Stops the server after telling the players. |

An example of `status` during a race (the addresses are made up):

```
My Motorhead server (0.9.3), up 22 s: 4 players, 1 sessions
  session 1 "night run": track 2, 2 laps, Racing, 0 races
        1 Ann             car  1   31 ms  slot 3, lap 0 key 65 (owner)  203.0.113.20:36025
        2 Bob             car  2   48 ms  slot 2, lap 0 key 64  198.51.100.7:56861
        3 Cat             car  3   22 ms  slot 1, lap 0 key 62  203.0.113.88:42454
        4 Dan             car  4  120 ms  slot 0, lap 0 key 61  192.0.2.14:50063
  in 1618 datagrams / 143 KB, out 1788 / 362 KB, 0 bad, 0 resends
  now in 8.2 KB/s, out 20.8 KB/s; 0 over a rate limit, 0 closed for it, 0 re-binds
  4 connects, 0 refused, 0 timeouts, 1 races started, 0 finished, 4494 states relayed
```

## Rooms: who is in them

- **The owner can remove a player.** The creator of a room (the crown in the room) presses K, picks a player and
  confirms. The player is sent back to the list and cannot join that room again. `kick` on the console does the
  same for a player in any room, without the room's say.
- **The weather** (protocol 10). The owner picks a room's weather with the room's WEATHER row or `/weather`: dry (a new
  room's), light rain, heavy rain or random.
  The server sends the race's weather with the grid, so every player drives the same. A random room is decided by the
  server at each race's loading: RedRock never, every other track one race in four, light or heavy rain half each; the
  room is told ("RANDOM WEATHER: HEAVY RAIN"). The log's race line names it (`race 3: track 2, 3 laps, weather heavy`).
  A recorded race keeps it, so the archive's `.MHNT` files play back wet.
- **The owner's chat commands** (protocol 3). In the room's chat or in a race, the owner types `/kick NAME` (or
  `/kick #ID`, when two players have the same name: the game lists the ids), `/laps N`, `/track N` or the track's name
  (`/track nolbyhills`, the start of a name is enough), `/weather dry`, `light`, `heavy` or `random` and `/password TEXT`
  (`/password` alone removes it). `/laps`, `/track` and `/weather` work in the room only and un-ready everybody, as the
  room's own buttons do; `/kick` and `/password` work in
  any phase. A new password keeps the players already inside and applies to the next join; the room is told
  "PASSWORD CHANGED" or "PASSWORD REMOVED" (never the word) and the browser's lock follows. `/help` lists them for
  everybody; a command from a player who is not the owner only gets a line on that player's own screen. A line that
  starts with `//` is sent as chat with one `/`.
- **Games that differ.** Every game drives its own car and shows the others' from what they send, so games with other
  track or car files or other physics tuning (`tune.cfg`) would race each other without knowing it. A game reports a
  short hash of its track and car files and of its changed physics values when it connects, and the server compares
  them with those of the room's creator. A room made with DATA CHECK on WARN (the default) lets such a game in and
  puts a warning mark on the player in the room, with a line in the chat saying what differs. On REFUSE the game is
  turned away with "game data differs".
- **Cars that somebody lacks.** The cars 11 to 14 come with patch 3.0, so not every install has them. A car cannot be
  picked unless everybody in the room has it, and a player who lacks a car somebody has picked cannot join.
- **Extra cars off (protocol 9, #705).** The creator of a session, and whoever owns it later, can switch the four patch 3.0
  cars off (EXTRA CARS in the create form and in the room). Nobody can then pick one; a player who joins with one
  selected, or has it when the owner switches them off, gets the lowest car everybody has instead. There is no
  server-wide switch; the session list does not show it. Protocol 12 (#787): the room also tells the games which cars it can
  drive (a game without the patch 3.0 cars in the room takes them off everybody's list), so the selector skips them.
- The hashes come from the game itself: they help honest players find out why a race feels wrong, and are no
  protection against a game that lies.

## The web interface

The server can answer on a TCP port with a web page and a few JSON addresses. It is off unless `WebPort` is set.
Who may see and do more than the public status signs in, with an account (name and password) or with the owner token.

| Address | Who | What |
|---|---|---|
| `/` | everybody | The status page (see below). |
| `/api/status` | everybody | The rooms, who is in them (name, car, ping, ready, lap, finish), the players connected, the traffic per second and the message of the day. With the weekly challenge, `daily`: the week, track, car, `weather` (`dry`, `light` or `heavy`), attempts a day, the time left, the room, the runs on the track and the top 10 of the week and of today (a time blind Sunday hides is `null`). No addresses and no log. |
| `/api/admin` (GET) | signed in | Shaped by the role: the status, every connection (name, ping, room, idle time) and the counters; a moderator, an admin and the owner token also get each connection's address, the bans and the last 200 lines of the log (at the `LogLevel`). All get `me`: the name, the role and whether the password must be changed. |
| `/api/admin` (POST) | moderator, admin, token | One console command in the body: `kick ID`, `close ID`, `ban IP`, `unban IP`, `say TEXT`, `daily`, `daily strike NAME`, `daily replay NAME`, `records strike NAME` (moderator and up), `motd TEXT`, `daily reroll`, `daily pin ID`, `daily release NAME`, `name codes`, `name move NAME CODE`, `name release NAME` (admin and up). Also the console's `status` and `help` (moderator and up; `status` shows addresses); `quit` is the program's own console only. The answer is `{"ok", "text"}`. |
| `/api/login`, `/api/logout` (POST) | accounts | Sign in with a name and a password for a sign-in key; sign out ends it. |
| `/api/password` (POST) | an account | Change your own password. |
| `/api/users` (GET, POST) | admin, token | The accounts; add one, change its role, give it a new start password, remove it. |
| `/api/settings` (GET, POST) | token | The keys of the settings file: GET gives each key's value, group, help and whether it is live, after restart or read-only (`WebToken` only as `set`); POST takes `Key value` lines, as the file has them. See **Server Settings** below. |
| `/api/races` | everybody | The race archive (`RecordDir`), the newest first: file, size, date, track, laps, the recording's name and each player's name and car. `[]` without an archive. |
| `/api/races/FILE` | everybody | One recording of the archive, as a file to save (`NAME.MHNT`, without the date). At most 2 downloads at a time; nothing but the archive's own `.MHNT` files is served. |
| `/api/records`, `/api/records/meta` | everybody | The leaderboard (`Records On`; else "404"): the best laps and race times per track, for another web site to show. May be cached for a minute. Parameters and fields: [records-api.md](records-api.md). |

```
WebPort 16080
WebToken 3f9c0d6b1e2a4b8c7d5e6f708192a3b4c5d6e7f8091a2b3c
```

**The page.** Open `http://HOST:16080/` in a browser. It refreshes every 2 seconds, and stops while its tab is hidden. Everybody sees
the server name and version, the uptime, players and rooms against their limits, the packets and KB per second, the message of
the day, and a card for each room (track, laps, phase, and each player's car, ping, ready state, laps or finish time).
On a server with the weekly challenge a **Weekly challenge** card comes first (#578): the week's track and car (and "light rain" or "heavy rain" in a wet week), the time left, the
attempts a day, who is on the track now, and the tables THIS WEEK and TODAY (place, driver with the reputation tier, time, the
points the place earns), the top 10 of each; during blind Sunday a hidden time reads "hidden". It is not on a server without one.
With a race archive (`RecordDir`) a **Recorded races** table follows (date, track, laps, name, players and cars, size) with a
**Download** button on each; it is read every 15 seconds and hidden while it is empty. A player drops a downloaded `.MHNT`
into the game's `Demos` folder to watch the race or drive against it in Ghost mode.
**Sign in** asks for a name and a password on a server with accounts (**Use the owner token** switches to the token), and for
the token on a server without. The sign-in is kept for this tab only (the browser's session storage); the top bar then shows
who is signed in and as what, **Password** (change your own) and **Sign out**. What the page adds depends on the role:

- **Viewer:** every connection (name, ping, room, idle and connected time, resends, no address) and the counters.
- **Moderator:** also each connection's address with **Kick** / **Ban**, **Close** on each room, the bans with **Unban**,
  **Ban IP**, **Say** and the **Console**: the log with a command line under it (below). The Connections table also gets a
  **Files** column (#838): each game's track and car files against the allowed installs and the weekly challenge's pin
  (allowed / differs / no files).
- **Admin:** also **Set MOTD**, the **Accounts** card (below), and the weekly challenge's pin (#838): **Pin files** on each
  Connections row whose game is not the pin already, and **Unpin** on the Weekly challenge card
  ([how to pin](records-api.md#pinning-the-reference-files-daily-pin-id)).
- **Owner token:** everything; with accounts also admin accounts in the **Accounts** card, and **Server Settings**.

**Console** (moderator and up, #817). The log card has a command line: any command of [the console](#the-console) except
`quit` works there, with the role the account has (`daily pin`, `daily unpin`, `daily release`, `daily reroll`, `name move`, `records strike`, ... as well as
`status` and `help`). The answer shows under the line, in a transcript of this tab's last commands; **Up** / **Down** recall
earlier ones and **Esc** clears the line. The transcript and the recalled commands go when you sign out (the transcript holds
addresses), the recalled commands also when the tab closes. A viewer sees the log without the line. A command is logged and
rate-limited as the buttons' are; `status` and `help` only read, so they leave no line.

**Server Settings** (owner token only, #634). The button at the right end of the uptime row opens every key of the settings
file, in the file's groups and with its comments as help. Each key is marked:

- **live**: saved, and the running server takes it at once: `Name`, `Motd`, `MaxSessions`, `MaxClients`, `MaxPerAddress`,
  `SeatTimeout`, `RejoinTimeout`, and for rooms made from then on `ReadyDelay`, `LoadTimeout`, `StartLead`, `FinishTimeout`,
  `MinLap`, `Record`, `RecordMaxMb`, `Telemetry` (weekly runs from their start); `TapeRate`. Running rooms keep their rules, and lower limits turn new arrivals away
  without kicking anybody.
- **after restart**: saved, taken at the next start: `LogLevel`, `LogStats`, `RecordKeep` and the weekly challenge's keys.
- **read-only**: shown, changed only in the file: where the server listens (`Port`, `Bind`), the files and folders
  (`BanFile`, `RecordDir`, `DailyDir`, `WebUsers`) and the web interface's own keys (`WebPort`, `WebBind`, `WebProxy`,
  `WebHosts`; `WebToken` shows only whether one is set). A browser cannot point the server's writes elsewhere or lock its
  owner out.
- **command line**: the key is also given as a flag, which wins over the file at the next start.

A changed field gets an orange dot, and **Save** sends only those. Every value is checked first, and so is the whole file the
server would start from. A mistake (named at its field) saves nothing. The file is rewritten in place: only the lines of the
changed keys, comments and the rest kept, a key it did not have added at its end, and readable by the server's user only
(it may hold the token). A server started without a settings file makes `motorhead-server.cfg` in its working folder.
`http://HOST:16080/?settings#token=TOKEN` opens it at once (headless screenshots).

### Saving the settings from the web page

A save writes a temporary file beside the settings file and moves it over the old one, so the server's user needs to write
in the file's **folder**, not only to the file. Under systemd the shipped unit allows writing in `/var/lib/motorhead-server`
only (`ProtectSystem=strict`), and a save anywhere else fails with `Read-only file system (os error 30)` however the file
is owned. Two ways out:

- keep the settings in the state folder: `--config /var/lib/motorhead-server/motorhead-server.cfg` in `ExecStart`; or
- allow the settings file's folder, in a drop-in (`systemctl edit motorhead-server`):

```
[Service]
ReadWritePaths=/etc/motorhead-server
```

  then `chown` the folder to the user the service runs as (a fixed `User=`/`Group=` instead of `DynamicUser=yes`, which has
  no name to `chown` to) and `systemctl restart motorhead-server`.

On FreeBSD and Windows the folder only has to be writable by the server's user.

A destructive button asks once more (it turns orange: click again within 3 seconds). A sign-in that has ended (12 hours,
a restart of the server, the account removed or given a new start password) or a wrong token signs the page out. For
scripts and headless screenshots the address `http://HOST:16080/#token=TOKEN` signs in with the owner token and wipes it
from the address bar at once; do not paste such an address into chats or keep it in the history. It takes the owner
token only, never a sign-in key.
The page runs no code from anywhere else, and a player's name is only ever shown as text.

Make the token with `openssl rand -hex 24` (or any long random text without spaces; it may not start with `mhs_`).
The token, or a sign-in key, goes in an `Authorization` header:

```sh
curl http://127.0.0.1:16080/api/status
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:16080/api/admin
curl -H "Authorization: Bearer $TOKEN" --data "kick 3" http://127.0.0.1:16080/api/admin
```

### Accounts

With `WebUsers` set (the service files do), people sign in with their own name and password instead of sharing the
token. The token stays the owner's key: with it you make the first accounts, and it is the way back in.

| | not signed in | viewer | moderator | admin | owner token |
|---|---|---|---|---|---|
| Status, rooms, recorded races, downloads | yes | yes | yes | yes | yes |
| Connections (no addresses), counters | | yes | yes | yes | yes |
| Log lines without addresses (rooms, races, who joins and leaves a room, kicks) | | yes | yes | yes | yes |
| Addresses, ban list, the whole log | | | yes | yes | yes |
| Kick, close room, ban, unban, say | | | yes | yes | yes |
| Message of the day | | | | yes | yes |
| Viewer and moderator accounts | | | | yes | yes |
| Admin accounts | | | | | yes |
| Change own password | | yes | yes | yes | |

**Making accounts.** Sign in with the owner token (or as an admin), open the **Accounts** card, type a name (1 to 24
letters, digits, `_`, `.` or `-`, a letter first; `owner` is taken), pick the role and press **Add**. The server makes a
**start password** and shows it once, in an orange box: give it to the person (not by chat in a public room), then
press **Done**. Each row has the role (a list to change it), whether the account still has its start password, how
many sign-ins it has open, **New start password** (the old password and every sign-in of the account end) and
**Remove**. An admin manages viewers and moderators; admin accounts are the owner token's. Nobody changes or removes
their own account here.

**The first sign-in.** Whoever signs in with a start password gets **Choose your own password** and nothing else: the
start password, the new one twice, **Change password**. A password is 10 to 128 characters (letters, digits, spaces and
the signs of a keyboard), not the name, not the one there is now. A start password stops working 7 days after it was
made; then an admin gives a new one. Later, **Password** in the top bar changes it the same way; every other sign-in of
the account ends then.

**Sign-ins** end after 12 hours, at **Sign out**, and when the server restarts. Wrong passwords slow down: 5 per address,
then one try every 30 seconds, and 10 per name, then one a minute. Nothing locks for good. From an address where an
account signed in during the last 30 days, the name's count does not apply to it, so somebody guessing at your name
cannot keep you out from home (the server forgets these addresses when it restarts). Sign-ins, right or wrong, are also
limited: 10 per address, then one every 5 seconds, and 5 good ones per account, then one every 10 seconds. An account
may send 10 commands, then one every 2 seconds ("too many commands; wait"); the owner token is not limited. The log names who signed
in, who kicked, banned or changed an account, and from where; it never holds a password, a hash, a key or the token.

**The accounts file** (`users.txt`) holds one account a line: the name, the role and an Argon2id hash of the password
(plus `change=TIME` while it is a start password). It is written only by the server, readable by the server's user only.
Keep it with the ban list in your backups.

From a script the same works with `curl`:

```sh
# sign in: the header Authorization: Login and the body NAME, a line break, PASSWORD; the answer has "key":"mhs_..."
printf 'vera\n%s' "$PASSWORD" | curl -H "Authorization: Login" --data-binary @- http://127.0.0.1:16080/api/login
curl -H "Authorization: Bearer $KEY" http://127.0.0.1:16080/api/admin
curl -H "Authorization: Bearer $KEY" -X POST http://127.0.0.1:16080/api/logout
# accounts, with the owner token or an admin's key: add NAME ROLE | role NAME ROLE | reset NAME | del NAME
curl -H "Authorization: Bearer $TOKEN" --data "add vera viewer" http://127.0.0.1:16080/api/users
```

**Locked out.** If the admin password is lost, sign in with the owner token and give the account a new start
password. If the token is gone too, put a new `WebToken` in the settings file and restart the server.

**Keep the token secret:**
- Keep the settings file readable by the server's user only. When you run the server under your own user, or under
  the user `motorhead` (the FreeBSD script), `chmod 600` the file and make that user its owner. The systemd unit runs
  as a user that only exists while the server runs (`DynamicUser`), so it cannot own the file, and the file must stay
  readable for everybody. Set a token there only on a machine where nobody else has an account.
- Do not give it as `--web-token`, because every user of the machine can read a command line.
- The log never contains the token. It notes every missing or wrong one with the address.
- The same goes for the accounts file: the service files keep it in their own state folder, readable by the server's
  user only.

**Plain HTTP.** The web interface does not encrypt, so `WebBind` stays on 127.0.0.1 (this machine only). The server
warns at start if it is on another address with a token or accounts set: passwords and keys would cross the network
readable. To reach it from elsewhere, use one of these:

- **An SSH tunnel**, the simplest: run `ssh -L 16080:127.0.0.1:16080 you@your-server` on your own computer, then open
  http://127.0.0.1:16080/ there.
- **Caddy**, which gets the certificate by itself:

  ```
  status.example.org {
      reverse_proxy 127.0.0.1:16080
  }
  ```
- **nginx** with a certificate you already have (Let's Encrypt via certbot, for example):

  ```
  server {
      listen 443 ssl;
      server_name status.example.org;
      ssl_certificate     /etc/letsencrypt/live/status.example.org/fullchain.pem;
      ssl_certificate_key /etc/letsencrypt/live/status.example.org/privkey.pem;
      location / {
          proxy_pass http://127.0.0.1:16080;
      }
  }
  ```

  To publish only the status and keep signing in to the tunnel, add
  `location ~ ^/api/(admin|login|logout|password|users)$ { return 404; }`.

  Behind a proxy, set `WebProxy 127.0.0.1` (the proxy's address as the server sees it), or every visitor counts as the
  proxy: one person's wrong passwords would slow everybody down. Caddy sends `X-Forwarded-For` by itself; in nginx add
  `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;` to the `location`.

  Caddy also passes the site's name on in `Host`, and the server answers "421" to a name it does not know: set
  `WebHosts status.example.org`. nginx's `proxy_pass http://127.0.0.1:16080;` as above sends `127.0.0.1:16080`, which is
  always known, so nothing is needed there (do not add `proxy_set_header Host $host;` without adding the name).

<a id="limits-of-the-web-interface"></a>
**Limits.** At most 16 requests are served at once (4 from one address; a proxy's own address is not held to the 4),
and each must arrive within 3 seconds. A reply that a slow reader does not take within 2 minutes is cut. An address may make 10
requests a second (a burst of 20). After 5 wrong tokens it gets "429 Too Many Requests" for a while, even with the
right token: one more try every 30 seconds (wrong passwords: see [Accounts](#accounts)). From an address where the
token was right before, only that address's own wrong tries count, so a flood of wrong tokens from many addresses does
not keep the owner out. The log keeps 30 lines about wrong tokens and passwords, then one a second; a line then says
how many were left out. An IPv6 visitor counts by the /56 of their address (one home). Behind a proxy every request comes from the proxy, so these limits are
shared by all of its visitors, unless `WebProxy` names the proxy's address: then the server takes each visitor's
address from the last entry of `X-Forwarded-For`, in requests from that address only. From anybody else the header is
not believed.

The page opens only under an IP address, `localhost` or a name in `WebHosts`: anything else is "421". Without it, a page
on another site could be pointed at the server's address by its DNS name and use a visitor's browser to try
passwords from the visitor's address. A request without a `Host` header is 400.

The page shows player names and chat-safe text only as text. A name like `<script>` is shown as it is, never run.

## Discord feed

With the weekly challenge on (`Daily On`), a second program, `motorhead-discord`, can post what happens in it to a
channel of your Discord server, as it happens:

- **a new week** (always a picture card: the week, the track and its map, the car, the weather, attempts a day, when
  the week ends);
- **a new leader**: "Name takes the lead: 1:23.45 (-0.31 s)", as a card (the default) or as text;
- **a climb** into the top 5 (or another `PlacesTop`): "Name climbs to P4", as text (the default) or as a card;
- **blind Sunday starts**, **the week's final** (top 10, tier promotions), **a season is over** (its podium): text.

Nothing that blind Sunday hides is ever posted. The server itself never talks to Discord: it only appends one line per
event to its `FeedFile`, and the poster, on the same machine, reads that file and sends the posts. The webhook address
(the secret that lets anybody post to the channel) is only in the poster's settings.

The cards show the car and the track map as the game draws them. The server's machine has no game data and no
graphics card, so you make this art once on a PC with the game and copy it over (the "art pack"). It is made from
your game data: keep it on your own machines.

### Setting it up

1. **A webhook in Discord.** In the channel's settings: Integrations, Webhooks, New Webhook; give it a name and a
   picture, then Copy Webhook URL. You need the right to manage webhooks on that channel.
2. **The server writes the feed.** In `motorhead-server.cfg`: `Daily On` and `FeedFile` (see "The settings"). Under
   systemd it has to be in the state folder: `FeedFile /var/lib/motorhead-server/feed.txt`. Restart the server; the new
   week is the first line of the file at once.
3. **The art pack,** on a PC with the game installed (Linux or Windows), in the game's folder:

   ```sh
   ./motorhead --card-art art          # motorhead.exe --card-art art on Windows
   ```

   It takes a few seconds, opens no window, and writes `art/` with a picture of every car (`car01.png` ...), every
   track map (`track1.png` ... `track8.png`) and `art.txt`, about 6 MB. Copy the whole folder to the server's machine
   (for example `scp -r art you@server:` and then into `/opt/motorhead-discord/art`). Make it again only when a car or a
   map of your install changes; the poster reads it anew for each card, so it needs no restart.
4. **The poster** is not in the downloads: build it from the source, on the server's machine or on a Linux PC of the
   same kind. It needs Rust (`rustup`) and a C compiler (`gcc` or `clang`; the HTTPS part is partly C):

   ```sh
   cargo build --release -p motor-discord
   ```

   The program is `target/release/motorhead-discord`. Build it from the same version as the server, and update both
   together. A program built on a newer Linux than the server's does not start there
   (``version `GLIBC_2.xx' not found``): build on the server, or cross-build against an older glibc with
   [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) (needs `zig`):
   `cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.35 -p motor-discord`, which writes
   `target/x86_64-unknown-linux-gnu/release/motorhead-discord` (2.35 is Ubuntu 22.04; `ldd --version` on the server
   shows its own). `scripts/deploy-server.sh` builds this way.
5. **Its settings:** copy `docs/server/motorhead-discord.cfg`, put the webhook address after `WebhookUrl`, and check
   `FeedFile`, `StateFile` and `ArtDir` (the table below). The file holds the secret: `chmod 600` (or `640` with the
   service's group).
6. **Try it** before it posts:

   ```sh
   motorhead-discord --card weekly week.png --art /opt/motorhead-discord/art   # a sample card, to look at
   motorhead-discord --config motorhead-discord.cfg --dry-run --once          # what it would post now, posts nothing
   ```

   `--dry-run` prints the messages (and the size of each card) instead of sending them and remembers nothing, so the
   real run afterwards still posts them. At its first start the poster passes over lines older than a day: a new
   poster does not post last month.
7. **Run it** as a service (next part), or by hand in `tmux` (`motorhead-discord --config FILE`). It checks the feed
   every 2 seconds.

| Key | Default | What it does |
|---|---|---|
| `WebhookUrl` | none | The channel's webhook address. A secret: never printed by the program. Not needed for `--dry-run`. |
| `FeedFile` | none (required) | The server's `FeedFile`. |
| `StateFile` | `motorhead-discord.state` | How far the feed is read and the last 500 posts, so a restart posts nothing twice. Written after every post. |
| `Posts` | all | The kinds to post, from `weekly leader places blind final season`. |
| `PlacesTop` | 5 | A climb is posted when it ends in this many places (1 to 10). A climb to P1 is a `leader` post. |
| `ArtDir` | none | The art pack's folder. Without it, or with a file missing, the cards have no car and no map (the log says `card: ...`). |
| `LeaderStyle` | card | A new leader as a `card` or as `text`. |
| `PlacesStyle` | text | A climb as a `card` or as `text`. |

A path that is not absolute is meant from the settings file's folder. Flags: `--config FILE`, `--once` (post what is
new, then end), `--dry-run`, `--card weekly|leader|places OUT.png [--art DIR]`, `--version`, `--help`.

### The poster under systemd

The service file `docs/server/motorhead-discord.service` runs it like the server's: hardened, started again after a
crash. One thing changes for the server: the poster has to read the server's `FeedFile`, and the server's own service
runs as a temporary user (`DynamicUser`) whose files no other service can read. So both run as one ordinary system
user, `motorhead`. As root, in the folder with the poster, its settings and the art pack:

```sh
useradd --system --no-create-home --shell /usr/sbin/nologin motorhead
# in /etc/systemd/system/motorhead-server.service, replace the line DynamicUser=yes with these two:
#   User=motorhead
#   Group=motorhead
# and let that user read the server's settings file, or the server stops with "Permission denied":
chgrp motorhead /etc/motorhead-server/motorhead-server.cfg && chmod g+r /etc/motorhead-server/motorhead-server.cfg
install -d /opt/motorhead-discord /etc/motorhead-discord
install -m 755 motorhead-discord /opt/motorhead-discord/
cp -r art /opt/motorhead-discord/
install -m 640 -g motorhead motorhead-discord.cfg /etc/motorhead-discord/
install -m 644 motorhead-discord.service /etc/systemd/system/
systemctl daemon-reload
systemctl restart motorhead-server
systemctl enable --now motorhead-discord
```

At that restart systemd moves the server's state folder (bans, accounts, logs, the weekly challenge) back from the
temporary user's hidden place and gives it to `motorhead` by itself; nothing is lost (`ls -l /var/lib/motorhead-server`
shows `motorhead` as the owner of the files). `journalctl -u motorhead-discord -f` shows the poster's log.
Updating it: replace `/opt/motorhead-discord/motorhead-discord` and `systemctl restart motorhead-discord`
(`scripts/deploy-server.sh user@host` does it together with the server, `--no-server` alone; settings and art pack
stay as they are).

From a source checkout, `scripts/deploy-server.sh user@host --install --art DIR` does all of this for the server and
the poster (it asks for the webhook, hidden, and keeps every replaced file as `.bak`); `--install --no-server --art
DIR` sets up only the poster beside a server that is already there, reads that server's `FeedFile`, and warns if it
has none. If that server still runs as `DynamicUser`, the poster cannot read its feed: it is installed but not
started, and the script prints the commands that change the server's user. Without a webhook it is not started either.

**FreeBSD:** the rc.d script already runs the server as `motorhead`. Build the poster there (`pkg install rust`, as for
the server) and run it as that user under `daemon(8)`:
`daemon -u motorhead -r -S -T motorhead-discord /usr/local/sbin/motorhead-discord --config /usr/local/etc/motorhead-discord.cfg`
(with `FeedFile /var/db/motorhead-server/feed.txt` and a `StateFile` in a folder `motorhead` can write).
**Windows:** run `motorhead-discord.exe` in a console window beside the server, or as a Task Scheduler task "at
startup" with the settings file named by `--config`.

### When the poster does not post

- **It stopped, and the log says the webhook was refused (401, 403 or 404):** the webhook was deleted or the address is
  wrong. Make a new one, put it in the settings and start the poster again. Nothing is lost: the line it could not post
  is still the next one.
- **It does not start, ``version `GLIBC_2.xx' not found``:** it was built on a newer Linux than this one. Build it as
  in step 4 of "Setting it up".
- **"waiting for FILE":** the feed does not exist yet. Is `Daily On` set, and is `FeedFile` the same file in both
  settings?
- **Discord is busy (429) or away (5xx, no network):** it waits as long as Discord asks, or 2, 4, 8 ... up to 300 seconds,
  and posts it then. No post is skipped for that.
- **A card without the car or the map, and `card: ...` in the log:** `ArtDir` is wrong or the pack lacks that file.
  Make the art pack again. A card Discord refuses is posted as text instead.
- **A post came twice or never:** the `StateFile` was deleted or is shared with another poster. Give each poster its own.

## Upload to motorhead.cc

A server can report its official races to the leaderboard site (#835; the format is [upload-api.md](upload-api.md)).
Like the Discord poster, a second program does the talking: `motorhead-server` only writes one JSON file per official race
into its `UploadDir` (with `Upload On`), and `motorhead-upload`, on the same machine, adds the server's API key and sends
each file by HTTPS. The server holds no key and never waits for the site: if the site is down the files wait in the
outbox and go when it is back.

### Setting it up

1. **The key.** The site gives each server an API key and knows the server by its name: the server's `Name` setting has
   to be the name the key was made for (the site answers `403 Unknown server or invalid API key` otherwise). Only
   players whose game is current (it sends its team, gearbox and controller) are reported; a bot is not.
2. **The server writes the files.** In `motorhead-server.cfg`: `Upload On`, `UploadDir` (under systemd a folder in the
   state folder: `UploadDir /var/lib/motorhead-server/outbox`), `Daily On` and `DailyDir`. Every room race is then
   recorded (as with `/record`, capped by `RecordMaxMb`), but only a race the owner named with `/record` goes to the
   race archive and the players; the recording of the others is only in the report.
3. **No pin needed for unmodified games.** A race is official when the players' track and car files are an allowed
   install's (1998 or patch 3.0, #864) and the tuning is the default. For other data, join the server with the game
   files to trust and run `daily pin ID` on the console (as for `Records`).
4. **The uploader** is built from the source like the poster (see "Discord feed", step 4): `cargo build --release -p
   motor-upload` gives `target/release/motorhead-upload` (cross-build with `-p motor-upload` as there).
5. **Its settings:** copy `docs/server/motorhead-upload.cfg`, put the site's address after `UploadUrl` and the key after
   `ApiKey`, and check `OutboxDir` (the server's `UploadDir`). The file holds the key: `chmod 640` with the service's
   group, or `600` (the program warns when everyone can read it).
6. **Try it:** `motorhead-upload --config motorhead-upload.cfg --dry-run --once` lists what is waiting (race, mode, track,
   rows, size) and sends and moves nothing. Then run it as a service (`docs/server/motorhead-upload.service`, the same
   fixed user `motorhead` as the poster, see "The poster under systemd"), or by hand.

| Key | Default | What it does |
|---|---|---|
| `UploadUrl` | none | The site's address for race reports (`https://...`). Not needed for `--dry-run`. |
| `ApiKey` | none | The server's key at the site. A secret: never printed. Not needed for `--dry-run`. |
| `OutboxDir` | none (required) | The server's `UploadDir`. Sent files go to `sent/`, refused ones to `rejected/`, inside it. |
| `SentKeep` | 100 | How many sent files stay in `sent/` (0 deletes them at once). |

Flags: `--config FILE`, `--once` (send what is waiting, then end; it gives up on a file after 6 failed tries), `--dry-run`,
`--version`, `--help`. It looks at the outbox every 5 seconds.

`scripts/deploy-server.sh user@host` updates the uploader together with the server when its service is already there;
`--install` sets it up (it asks for the site's address and the key, hidden; the server gets `Upload On`, `Daily On` and
`DailyDir`), `--no-upload` leaves it out. Without an address and key it is installed but not started and `Upload` stays Off.

### When it does not send

- **It stopped, and the log says the site does not take reports (401, 403, 404):** the address, the key or the server's
  `Name` is wrong. Fix the settings and start it again; nothing is lost, the files are still in the outbox.
- **A file is in `rejected/`:** the site refused that report; the log line has its message. Fix what it names and move the
  file back into the outbox to try again. A `413` means the site's request size limit is smaller than the report (a
  10-lap race with its recording is a few MB).
- **The outbox stays empty after a race:** `Upload` is Off in the room (a room takes it when it is made), or the players'
  files are neither an allowed install's nor the pinned ones (the server's log has an `upload:` line for each race).
- **"waiting for FOLDER":** the outbox does not exist yet; is `UploadDir` the same folder in both settings?
- **The site is busy (429) or away (5xx, no network):** it waits as the site asks, or 1, 2, 4 ... up to 300 seconds.

## What the server limits, and what it trusts

A server on a public address gets junk and floods, so everything is limited before it is read, and nothing needs
configuring. A connection may send 200 datagrams a second (a game sends about 35) and is closed after five seconds
above that. An address that has no connection yet may send 20 a second. A player may chat once a second (a burst of
five), create or join a room once every two seconds (a burst of four, which also stops password guessing) and
refresh the list four times a second. An address that floods does not slow anybody else's race. `status` counts what
was dropped.

**Status queries.** The game's Multi page asks every saved server how it is, without joining it, so each row shows its
dot, ping and name. The server answers with its name, the number of sessions and players and whether it runs the weekly
challenge. The query takes no player slot and writes nothing to the log; `status` counts the answers as "status
queries". The answer is never longer than the question, and one address gets at most 4 answers a second (everybody
together 200), so the server cannot be used to flood someone else. A server older than this answers the question as a
connection of another protocol version: the game still shows it as up with its ping, but without its name. Update the
server to have the name shown.

- **Nothing is encrypted.** A room's password only keeps people out of the room: whoever can read the traffic can
  read the rest. Do not use a password you use anywhere else.
- **Every game drives its own car and reports its own times.** The server checks that a time is possible: a lap
  shorter than `MinLap` and a finish before the laps could have been driven are not taken, and a finish reported long
  after it happened is moved up to the race clock. It cannot know that a game is honest. It is a server for friends and
  for clubs; `kick` and `ban` are there for the rest.
- **The server needs no privileges.** Do not run it as root; the service file does not.
- **It keeps nothing but the ban list, the web accounts, the log files and the race archive** (when `RecordDir` is set). Chat, names and results are forgotten when a room closes. The log has what
  you let it have (`LogLevel`).

## Log files

The log goes to the console (the journal, syslog) as before, and also into a file per day, `motorhead-server-YYYY-MM-DD.log`,
in the folder of the settings file (`LogDir` names another; with no settings file, the working folder). Every line is
stamped with its UTC time, and the day is UTC too. A little after 00:00 UTC the finished day's file becomes
`motorhead-server-YYYY-MM-DD.zip` (one file inside; Explorer, `unzip` and 7-Zip open it), and zips older than `LogKeep`
days are deleted. A server that was off at midnight zips the days it finds at its next start. Only files with these
names are ever zipped or deleted: nothing else in the folder is touched. `LogFiles Off` writes no files.

The folder must be one the server may write to: it is made at the start, and one that cannot be written stops the start
with its name. Under the systemd unit and the FreeBSD script `/etc` is read-only, so they pass `--log-dir` (the state
folder's `logs`). If a file cannot be written later (a full disk), the server says so once on the console, goes on
logging there, and tries the file again every minute.

## Reading the stats line

Every `LogStats` seconds (60 by default; not at all while nobody is on and nothing changed) the log has one line:

```
2026-11-26 20:14:00 stats players 14/128 sessions 3 racing 2 | in 41.2 KB/s 820 pkt/s out 96.0 KB/s 1900 pkt/s | +3 connects +1 timeouts +52 resends +0 limited +0 flooders +0 bad +0 refused | loop max 2.1 ms avg 0.30 ms capped 0
```

- `players 14/128`: connections with a name, of `MaxClients`. `sessions 3 racing 2`: rooms, and those that are in a race.
- `in` / `out`: the traffic of the last ten seconds, in KB and datagrams per second.
- `+N ...`: what happened since the line before: connections made, connections that timed out, datagrams sent again
  (a bad link), datagrams or messages dropped by a rate limit, connections closed for flooding, malformed datagrams
  and connection attempts turned away. A stress test shows here when it starts to go wrong.
- `loop`: one pass of the server (datagrams in, timers, the log written) took this long, the worst and the average.
  `capped` counts the passes that took the most datagrams a pass takes and may have left more waiting: the server did
  not keep up. A pass over 50 ms is also a warning of its own (`the server loop fell behind`), at most one in 10 s.

A player's `is gone` line ends with how its link did, for example `(ping 48 ms, 12 resends, 14 min)`; a time under two
minutes is in seconds. Leaving a room without closing the game is a line of its own (`left session N`), and so is the room
passing to another owner (`session N: NAME is now the owner`).

Memory and CPU are the system's to tell (`systemctl status motorhead-server`, `systemd-cgtop`).

## Reading the telemetry lines

The server sees every car's state that it relays: where the car is, how fast it goes, whether its wheels touch the
ground. It has no track, so it cannot see walls or the road, but it can see cars that do what no car does. With
`Telemetry On` (the default) it writes a line for each such moment, at most 10 of each kind per race, and one line at
the end of every race:

```
2026-11-28 20:14:03 session 3: race 2: one-sided hit at 1:12.300: ANNA knocked 5.2 m/s away from BOB, BOB felt 0.6 m/s
2026-11-28 20:15:40 session 3: race 2 telemetry: 0 overlaps, 1 one-sided hit, 0 teleports, 0 speeds, 0 falls; longest silence BOB 1400 ms; state lag median 48 ms, worst BOB 190 ms
```

- `inside each other for 0.6 s`: two cars overlapped well into each other for a while. Every game moves only its own
  car out of a crash, so this means the two games did not agree on where the cars were.
- `one-sided hit`: a car was knocked away from the car beside it, but the other car hardly moved (`felt`). Each game
  works out a crash for its own car, and the two screens show the cars a little apart (the ping), so one game can have a
  hard knock while the other has a graze or nothing. A few of these per race are normal, and more come with a higher
  ping: in a test of 8 computer drivers, 3 to 19 per race at 50 to 100 ms and up to 51 at 150 ms. Many from one player, or
  in a room with low pings, are worth a look.
- `jumped 14.2 m ... without a respawn`: the car moved further between two states than its speed explains.
- `at 160 m/s` or `spinning at 45 rad/s`: faster than any car drives (the fastest go about 97 m/s, 350 km/h).
- `has been falling for 8.0 s`: no wheel on the ground and far below where it last had one: through the world.
- The end line counts every kind (also those over the 10 lines), `clean` when there was none. `longest silence` is the
  longest gap between two states of one car (the game sends 30 a second, 33 ms apart). `state lag` is how far behind
  the race clock a state arrives: half the ping, plus how far off the player's clock is.

A weekly run gets its own line at its end (`weekly: NAME's run telemetry: ...`), with the car checks only: the
weekly room's cars drive through each other anyway.

The lines are a diagnosis, never a verdict: nothing is refused, no lap is taken away, nobody is told. The games
report the states themselves, so a player who wants to cheat can send states that look right. `Telemetry Off`
writes none of it.

## When something does not work

- **The game says NO ANSWER.** The address, then the doors: the provider's firewall, the machine's firewall, the
  router's forward (UDP), and whether the program is really running (`ss -ulpn | grep 16000`, `systemctl status
  motorhead-server`). A port forward needs your own public IPv4 address: if the router's outer address is not the one
  a "what is my IP" page shows, the provider shares addresses and a forward cannot work. A banned address gets
  NO ANSWER too, when it asks again after the ban.
- **CAN'T JOIN: a different game version, or a different protocol version.** The server and the game are not the same
  release: update whichever is older (protocol 3 came with the owner's chat commands, protocol 4 with the loading screen's "who has loaded", so a
  server from before them refuses today's game).
- **CAN'T JOIN: game data differs, or CAR MISSING.** The room was created with DATA CHECK on REFUSE and the game's
  track or car files or physics tuning are not the creator's (reset `tune.cfg`, reinstall the files, or use the same
  patch level), or somebody in the room has picked a car this install does not have.
- **SERVER FULL.** `MaxClients` or `MaxPerAddress`; `status` shows who is connected.
- **A player is thrown out of a race.** The log says why: `is gone: ...` has the reason (timed out, kicked, left).
  A connection that goes quiet for up to 30 seconds keeps its seat, also when its address changes; past that it is out.
- **The log ends with `FATAL` and the program has exited.** The server's thread crashed (a bug: please report the
  line). The program ends with status 3 so that the service is started again (systemd waits 5 seconds); the players
  of the running races lose their connection and can rejoin.
- **The program does not start.** It says why and ends: a line of the settings file, a ban file it cannot read (it is
  never replaced by an empty one), a line of the accounts file it cannot understand (with its number) or an accounts
  file it cannot write, or a port that is in use.
- **The web page says "too many wrong passwords; wait".** After 5 wrong tries from one address (or 10 for one name)
  there is one more try every 30 seconds (a minute for the name). "More than 7 days old" means the start password has
  run out: an admin gives a new one.
