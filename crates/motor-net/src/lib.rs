//! Motorhead multiplayer (#7): our own netcode, nothing of the original's DirectPlay protocol (design choice).
//! As-built notes: re-notes/23-netcode.md.
//!
//! Every game simulates only its own car (`motor-sim`'s network cars); this crate carries the car states between
//! the games and runs the lobby and the race around them. The games talk only to a relay server, never to each
//! other, so nobody needs an open port but the server.
//!
//! - `wire`: bytes, bounds-checked.
//! - `proto`: the messages and the 70-byte car state.
//! - `transport`: UDP datagrams, the cookie handshake, a reliable-ordered and an unreliable channel per peer; the
//!   in-memory network and the bad-link simulator for tests.
//! - `clock`: the game's estimate of the server clock, which the shared race clock hangs on.
//! - `session`: one race room and its race, as a state machine without I/O.
//! - `tape`: a recorded race (#412): the relayed car states per car, for the game's Ghost-mode `.MDE`.
//! - `weather`: a room's weather pick and a race's weather (#638), the server's roll of a Random room.
//! - `telemetry`: what the relayed states tell of the cars (#715): overlaps, one-sided hits, teleports, speeds, falls.
//! - `limit`: the rate limits of a server on a public address.
//! - `server`: the relay and referee (`motorhead-server`, or on a thread in the game: `server::spawn`).
//! - `config`, `bans`: what the `motorhead-server` program reads: its config file and flags, and the ban list on disk.
//! - `users`: the web interface's accounts on disk (#566): roles, password hashes (Argon2id), one writer at a time.
//! - `logfile`: the server's log in a file per UTC day, zipped after midnight, old zips deleted (#715).
//! - `archive`: the server's race archive on disk (#563): finished recordings as `.MHNT` files, the newest kept.
//! - `records`: the leaderboard (#816): official race times and weekly laps on disk, and each player's best.
//! - `upload`: the race report (#835): an official race as one JSON document in `UploadDir`, for the uploader to send.
//! - `daily`: the weekly challenge (#578): player keys and name claims, the week's roll on the UTC clock, its files.
//! - `client`: the game's side, polled once per frame.
//! - `web`: the server's web interface (#414): status page, JSON, admin commands over HTTP; `webauth` (private): who
//!   is asking it (#566): the owner token or a signed-in account, what a role may do, the sign-ins.
//! - `lan`: LAN discovery of games that host ("Host on this PC", #411): the probe, the answers, the search.
//! - `query`: the saved servers' status without joining (#621): the status query sent, the answers taken.
//! - `fake`: a scripted player for tests.
//!
//! The crate needs no game data and knows nothing of the sim: a state is bytes it relays. It uses std only, except
//! for the accounts (#566): `argon2` hashes their passwords and `getrandom` gives the salts (deliberate exception), and
//! the daily log zip (#715): `flate2` deflates it (the same kind of exception);
//! the weekly challenge (#578) hashes player keys with the same `argon2` and makes `player.key` with `getrandom`.

pub mod archive;
pub mod bans;
pub mod client;
pub mod clock;
pub mod config;
pub mod daily;
pub mod known;
pub mod fake;
pub mod lan;
pub mod logfile;
pub mod limit;
pub mod proto;
pub mod query;
pub mod records;
pub mod server;
pub mod session;
pub mod tape;
pub mod telemetry;
pub mod transport;
pub mod upload;
pub mod users;
pub mod weather;
pub mod web;
mod webauth;
pub mod wire;
