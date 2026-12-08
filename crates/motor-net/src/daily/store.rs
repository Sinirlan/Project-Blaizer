//! The weekly challenge's files in `DailyDir` (#578, our design): who the players are, which names they hold, and
//! what each week rolled. Plain text, one writer (the server's `daily_writer` thread, `write`), each file written
//! beside its name, synced and moved over it, so a crash leaves the old file whole. A file the server cannot read
//! or understand stops it at its start (`open`): starting without it would lose it at the next save.
//!
//! ```text
//! salt                  32 hex digits: the server's secret for the key hashes and the roll's seed
//! players.txt           HASH first=DAY claim=DAY|- last=DAY|- bank=N refill=DAY NAME
//! weeks/2026-W47.txt    Track N / Car N / Weather dry|light|heavy (#638; missing = dry) / Attempts N /
//!                       Rolled 2026-11-16T00:00:03Z, then the week's `Lap` and `Seen` lines (`book`)
//! reputation.txt        Season / Done / Past / Rep lines (`reputation`)
//! aliases.txt           Alias NEWHASH OLDHASH / Revoked HASH: names moved to a new player key (#865, `aliases`)
//! reference.txt         Pinned TIME NAME / Track N HASH / Car N HASH: the files an official time needs (`Reference`)
//! tapes/2026-W47-HASH.MHNT   a player's lap of the week, the ghosts' tape (phase 4, `ghost::LapTape`)
//! ```
//!
//! **Identity.** A game sends its player key (`proto::PlayerKey`, 16 random bytes) in `Hello`; the server keeps only
//! its Argon2id hash with the server's salt (`KeyHasher`), the same for the same key, so it can be looked up. The
//! key is random, so light parameters suffice: the hash only keeps a leaked file from being a list of keys.
//!
//! **Names.** The first key to use a name (compared without case, after `wire::clean`) holds it in the weekly room;
//! another key gets `Reason::NameTaken` there; with `ReserveNames On` (#865) the server refuses it at connect, in every
//! room (`Register`, `reservable`). A player who comes with another name moves the claim to it if it is free [design
//! choice]. A claim lapses `LAPSE_DAYS` after it was made, after the player's last visit to a reserving server
//! (`Players::touch`) or after the last weekly lap, whichever is later; an admin can `release` one at once (a player
//! who lost the key) or `name move` it to a new key (`Register::move_name`, `aliases`).
//!
//! **Attempts** (phase 2a). `bank` is what a player has left, as of the day `refill`. Every new UTC day adds the
//! week's attempts a day, up to the cap (`DailyBank`); each ISO week starts again at one day's attempts, so nobody gets
//! more than 7 days' worth in a week (decided with the user 2026-11-20). A new player starts with one day's attempts.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use argon2::{Algorithm, Argon2, Params, Version};

use super::book::Book;
use super::calendar::{Day, Week};
use super::ghost::{Kept, LapTape};
use super::reputation::{Reputation, REPUTATION_FILE};
use crate::known;
use crate::proto::{Fingerprint, PlayerKey, Reason, CAR_MAX, DEFAULT_TUNE, NAME_CHARS, NO_KEY, TRACK_MAX};
use crate::weather::Weather;
use crate::wire::clean;

mod aliases;
pub use aliases::{code_of, parse_code, Aliases, Code, CodeKind, Codes, ALIASES_FILE, CODES_KEPT};

pub const SALT_FILE: &str = "salt";
pub const PLAYERS_FILE: &str = "players.txt";
pub const WEEKS_DIR: &str = "weeks";
pub const REFERENCE_FILE: &str = "reference.txt";
/// The best-lap tapes' folder (`ghost`).
pub const TAPES_DIR: &str = "tapes";
/// Weeks read at the start and kept in memory: this one and the 3 before (the roll avoids their tracks).
pub const WEEKS_KEPT: usize = 4;
/// A name claim lapses this long after it was made or after the player's last weekly lap.
pub const LAPSE_DAYS: i64 = 90;
const SALT_BYTES: usize = 16;
const HASH_BYTES: usize = 16;
/// The key hash's cost: Argon2id, 1 MiB, 1 pass, 1 lane (a millisecond; see the module notes).
const KEY_MEMORY_KIB: u32 = 1024;

const PLAYERS_HEADER: &str = "# motorhead-server weekly challenge players: HASH first=DAY claim=DAY|- last=DAY|- bank=N refill=DAY NAME\n# HASH is the hash of the player key, claim the day the name was taken (- = none), last the last weekly lap.\n# The server rewrites this file whenever a player changes: edit it only while the server is stopped.\n";

fn hex(b: &[u8]) -> String {
    b.iter().map(|v| format!("{v:02x}")).collect()
}

fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    if s.len() != 2 * N || !s.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    // Collected, not filled into a zeroed array: a `[0u8; N]` buffer is what CodeQL reads as a
    // hard-coded salt when the result is a salt (#766).
    let bytes: Option<Vec<u8>> = (0..N).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()).collect();
    bytes?.try_into().ok()
}

/// What the server keeps of a player key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyHash(pub [u8; HASH_BYTES]);

impl KeyHash {
    pub fn parse(s: &str) -> Option<KeyHash> {
        unhex(s).map(KeyHash)
    }
}

impl fmt::Display for KeyHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex(&self.0))
    }
}

/// Hashes player keys with the server's salt.
pub struct KeyHasher {
    argon: Argon2<'static>,
    salt: [u8; SALT_BYTES],
}

impl KeyHasher {
    pub fn new(salt: [u8; SALT_BYTES]) -> KeyHasher {
        let params = Params::new(KEY_MEMORY_KIB, 1, 1, Some(HASH_BYTES)).expect("valid Argon2 parameters");
        KeyHasher { argon: Argon2::new(Algorithm::Argon2id, Version::V0x13, params), salt }
    }

    /// The hash of `key`; `None` for no key.
    pub fn hash(&self, key: &PlayerKey) -> Option<KeyHash> {
        if *key == NO_KEY {
            return None;
        }
        let mut out = [0u8; HASH_BYTES];
        // fixed parameters, a 16-byte salt and output: nothing here can fail
        self.argon.hash_password_into(key, &self.salt, &mut out).expect("Argon2 with fixed parameters");
        Some(KeyHash(out))
    }
}

impl fmt::Debug for KeyHasher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("KeyHasher")
    }
}

/// #865: the player keys a server knows (the weekly challenge's, or `ReserveNames` with the weekly off): the hasher, the
/// players with their name claims (`players.txt`), the moved names (`aliases.txt`) and the codes of refused keys.
#[derive(Debug)]
pub struct Register {
    hasher: KeyHasher,
    pub players: Players,
    aliases: Aliases,
    codes: Codes,
    /// lines for the server's log since the last `take_log`
    log: Vec<String>,
}

/// What `Register::move_name` did, for the server: the connections of either key end (`Kicked`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    /// the player that keeps its history: the name's holder, whose own key is revoked
    pub old: KeyHash,
    /// the new key's hash, which stands for `old` from now on
    pub new: KeyHash,
    /// the answer for the admin
    pub line: String,
}

impl Register {
    pub fn new(salt: [u8; SALT_BYTES], players: Players) -> Register {
        Register { hasher: KeyHasher::new(salt), players, aliases: Aliases::default(), codes: Codes::default(), log: Vec::new() }
    }

    /// The register of what `open` read: its players and moved names are taken out of `loaded`.
    pub fn take(loaded: &mut Loaded) -> Register {
        let mut r = Register::new(loaded.salt, std::mem::take(&mut loaded.players));
        r.aliases = std::mem::take(&mut loaded.aliases);
        r
    }

    /// The hash of player key `key` as it came (`None` for no key), before a moved name is looked up: what a code is of.
    pub fn raw_hash(&self, key: &PlayerKey) -> Option<KeyHash> {
        self.hasher.hash(key)
    }

    /// The hash the server knows player key `key` by: the old player's for a key a name was moved to (`aliases.txt`);
    /// `None` for no key or a revoked one.
    pub fn hash_key(&self, key: &PlayerKey) -> Option<KeyHash> {
        self.resolve(self.raw_hash(key)?)
    }

    /// Who a key with hash `raw` is (`Aliases::resolve`).
    pub fn resolve(&self, raw: KeyHash) -> Option<KeyHash> {
        self.aliases.resolve(raw)
    }

    /// Player `hash` comes as `name` on `today` (`Players::claim`). When the name's claim by another player had lapsed,
    /// the key took it over: its code is kept for a `name move` and logged.
    pub fn claim(&mut self, hash: KeyHash, name: &str, today: Day, attempts: u32) -> Result<bool, Reason> {
        let lapsed = self.players.lapsed_holder(name, today, &hash);
        let changed = self.players.claim(hash, name, today, attempts)?;
        if let Some(from) = lapsed.filter(|_| self.players.holder(name, today).is_some_and(|p| p.hash == hash)) {
            let code = Code { name: clean(name, NAME_CHARS), hash, kind: CodeKind::TookOver { from }, at_ms: today.start_ms() };
            self.log.push(format!("names: {} was free (its claim lapsed) and a new player key took it, code {}: `name move {} {}` gives it the old player's history", code.name, code.code(), code.name, code.code()));
            self.codes.note(code);
        }
        Ok(changed)
    }

    /// #865: player `hash` connects to a reserving server as `name` on `today`: it claims the name (or moves its claim
    /// to it, `claim`; a new key starts with `attempts` in its bank) and the claim counts from today
    /// (`Players::touch`). `Ok(true)` when `players.txt` needs writing; `NameTaken` when another key holds the name.
    pub fn reserve(&mut self, hash: KeyHash, name: &str, today: Day, attempts: u32) -> Result<bool, Reason> {
        let claimed = self.claim(hash, name, today, attempts)?;
        Ok(self.players.touch(&hash, today) || claimed)
    }

    /// The key with hash `raw` was refused `name` at connect at `unix_ms`: its code, kept for a `name move`.
    pub fn refused(&mut self, name: &str, raw: KeyHash, unix_ms: u64) -> String {
        let c = Code { name: clean(name, NAME_CHARS), hash: raw, kind: CodeKind::Refused, at_ms: unix_ms };
        let code = c.code();
        self.codes.note(c);
        code
    }

    /// The codes kept, oldest first.
    pub fn codes(&self) -> impl Iterator<Item = &Code> {
        self.codes.iter()
    }

    /// The lines for the server's log since the last call.
    pub fn take_log(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }

    /// The admin's `name move NAME CODE` on `today`: the key of the code (a refusal for `name`, or a takeover of it)
    /// stands for the player who holds or held the name from now on, with all its history, and that player's own key
    /// (and every key that stood for it before) is revoked. Refused for an unknown or ambiguous code, a key that is in
    /// `aliases.txt` already, or one that holds another name of its own. The caller writes `players.txt` and
    /// `aliases.txt` and ends both keys' connections.
    pub fn move_name(&mut self, name: &str, code: &str, today: Day) -> Result<Moved, String> {
        let code = parse_code(code).ok_or_else(|| format!("\"{code}\" is not a code (8 hex digits, as 3F9A-C21B)"))?;
        let found = self.codes.find(name, &code);
        let c = match found.as_slice() {
            [] => return Err(format!("no code {code} for the name \"{name}\" (`name codes` lists them)")),
            [c] => (*c).clone(),
            _ => return Err(format!("the code {code} stands for more than one key: let the player connect again for a new one")),
        };
        let new = c.hash;
        if self.aliases.knows(&new) {
            return Err(format!("the key of code {code} has had a name moved to or from it already"));
        }
        let mine = self.players.get(&new).filter(|p| p.holds_name(today)).map(|p| p.name.clone());
        let old = match c.kind {
            CodeKind::TookOver { from } => from,
            CodeKind::Refused => {
                let aliased = |h: &KeyHash| self.aliases.is_alias(h);
                match self.players.holder(name, today) {
                    Some(p) => p.hash,
                    // the claim lapsed or was released since: the player who had it last
                    None => self.players.by_hash.values().filter(|p| p.hash != new && !aliased(&p.hash) && name_key(&p.name) == name_key(name)).max_by_key(|p| (p.claim, p.first)).map(|p| p.hash).ok_or_else(|| format!("nobody has had the name \"{name}\""))?,
                }
            }
        };
        let took_over = matches!(c.kind, CodeKind::TookOver { .. });
        if let Some(n) = mine.filter(|n| !(took_over && name_key(n) == name_key(name))) {
            return Err(format!("the key of code {code} holds the name \"{n}\": a player who has a name of its own is not moved"));
        }
        if old == new {
            return Err(format!("the key of code {code} holds the name \"{name}\" already"));
        }
        if self.players.get(&old).is_none() {
            return Err(format!("the player who had \"{name}\" is gone from players.txt"));
        }
        self.aliases.redirect(new, old);
        if let Some(p) = self.players.by_hash.get_mut(&new) {
            p.claim = None;
        }
        let Some(p) = self.players.by_hash.get_mut(&old) else { unreachable!("looked up above") };
        p.claim = Some(today);
        let line = format!("the name \"{}\" is moved to the key of code {code}, with its weekly standing, reputation, ghosts and times; the old key no longer counts on this server", p.name);
        self.codes.forget(&new);
        Ok(Moved { old, new, line })
    }

    /// `players.txt` as it is now.
    pub fn write(&self) -> Write {
        Write { file: PLAYERS_FILE.into(), text: self.players.render() }
    }

    /// `aliases.txt` as it is now.
    pub fn write_aliases(&self) -> Write {
        self.aliases.write()
    }
}

/// #865: a name that `ReserveNames` claims: not the game's default `Player`, which every new install has.
pub fn reservable(name: &str) -> bool {
    name_key(name) != "player"
}

/// #865: a name of the characters the game's name field takes (printable ASCII and space), the only ones a reserving
/// server lets in: no look-alike letters from other scripts.
pub fn typable(name: &str) -> bool {
    name.chars().all(|c| c.is_ascii_graphic() || c == ' ')
}

/// One player of the weekly room.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Player {
    pub hash: KeyHash,
    /// the name the player last came with
    pub name: String,
    /// the day of the first visit
    pub first: Day,
    /// the day the name was claimed; `None` = released, or lost to another player
    pub claim: Option<Day>,
    /// the day of the last weekly lap
    pub last_lap: Option<Day>,
    /// attempts left, as of `refill` (`bank_on`)
    pub bank: u32,
    /// the day `bank` was last refilled
    pub refill: Day,
}

impl Player {
    /// Whether the player holds `name` on `today`: claimed, and not lapsed.
    pub fn holds_name(&self, today: Day) -> bool {
        self.claim.is_some_and(|c| today.0 <= c.0.max(self.last_lap.map_or(c.0, |l| l.0)) + LAPSE_DAYS)
    }

    /// The attempts the player has on `today`, with `per_day` new ones a day and at most `cap` (see the module notes):
    /// a later day of the same ISO week adds `per_day` for every day since `refill`; a later week starts from its
    /// Monday. A day before `refill` changes nothing.
    pub fn bank_on(&self, today: Day, per_day: u32, cap: u32) -> u32 {
        if today <= self.refill {
            self.bank
        } else if Week::of(today) != Week::of(self.refill) {
            per_day.saturating_mul(today.weekday() + 1).min(cap)
        } else {
            let days = u32::try_from(today.0 - self.refill.0).unwrap_or(u32::MAX);
            self.bank.saturating_add(per_day.saturating_mul(days)).min(cap)
        }
    }
}

/// A name as claims compare it: without case, runs of spaces as one (#865).
fn name_key(name: &str) -> String {
    clean(name, NAME_CHARS).to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ")
}

fn day_or_none(d: Option<Day>) -> String {
    d.map_or_else(|| "-".into(), |d| d.to_string())
}

/// The players, by key hash.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Players {
    by_hash: BTreeMap<KeyHash, Player>,
}

impl Players {
    pub fn get(&self, hash: &KeyHash) -> Option<&Player> {
        self.by_hash.get(hash)
    }

    pub fn len(&self) -> usize {
        self.by_hash.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_hash.is_empty()
    }

    /// Who holds `name` on `today`.
    pub fn holder(&self, name: &str, today: Day) -> Option<&Player> {
        let want = name_key(name);
        self.by_hash.values().find(|p| p.holds_name(today) && name_key(&p.name) == want)
    }

    /// #865: the player other than `not` whose claim on `name` lapsed (it is not released), the newest claim first;
    /// `None` when somebody holds the name now.
    pub fn lapsed_holder(&self, name: &str, today: Day, not: &KeyHash) -> Option<KeyHash> {
        let want = name_key(name);
        if self.holder(name, today).is_some() {
            return None;
        }
        self.by_hash.values().filter(|p| p.hash != *not && p.claim.is_some() && !p.holds_name(today) && name_key(&p.name) == want).max_by_key(|p| p.claim).map(|p| p.hash)
    }

    /// Player `hash` comes to the weekly room as `name` on `today`. A new key becomes a player with `attempts` in its
    /// bank. `Ok(true)` when something changed (the file needs writing); `NameTaken` when another key holds the name,
    /// `BadName` for an empty one.
    pub fn claim(&mut self, hash: KeyHash, name: &str, today: Day, attempts: u32) -> Result<bool, Reason> {
        let name = clean(name, NAME_CHARS);
        if name.is_empty() {
            return Err(Reason::BadName);
        }
        if self.holder(&name, today).is_some_and(|p| p.hash != hash) {
            return Err(Reason::NameTaken);
        }
        let Some(p) = self.by_hash.get_mut(&hash) else {
            self.by_hash.insert(hash, Player { hash, name, first: today, claim: Some(today), last_lap: None, bank: attempts, refill: today });
            return Ok(true);
        };
        let before = p.clone();
        // a new name, or one whose claim lapsed or was released: claimed from today
        if !p.holds_name(today) || name_key(&p.name) != name_key(&name) {
            p.claim = Some(today);
        }
        p.name = name;
        Ok(*p != before)
    }

    /// The name is free again, whoever holds it (an admin's `daily release`). Whether somebody held it.
    pub fn release(&mut self, name: &str, today: Day) -> bool {
        let want = name_key(name);
        match self.by_hash.values_mut().find(|p| p.holds_name(today) && name_key(&p.name) == want) {
            Some(p) => {
                p.claim = None;
                true
            }
            None => false,
        }
    }

    /// #865: player `hash` came to a reserving server on `today` while holding its name: the claim counts from today, so
    /// it lapses `LAPSE_DAYS` after the last visit. Whether anything changed (at most once a day).
    pub fn touch(&mut self, hash: &KeyHash, today: Day) -> bool {
        match self.by_hash.get_mut(hash) {
            Some(p) if p.holds_name(today) && p.claim.is_some_and(|c| c < today) => {
                p.claim = Some(today);
                true
            }
            _ => false,
        }
    }

    /// Bring player `hash`'s bank up to `today` (`Player::bank_on`). Whether anything changed.
    pub fn refill(&mut self, hash: &KeyHash, today: Day, per_day: u32, cap: u32) -> bool {
        match self.by_hash.get_mut(hash) {
            Some(p) if today > p.refill => {
                (p.bank, p.refill) = (p.bank_on(today, per_day, cap), today);
                true
            }
            _ => false,
        }
    }

    /// Player `hash` starts an attempt that counts for `day`: the bank is brought up to that day, then one is taken
    /// (never below 0). Whether there was such a player.
    pub fn spend(&mut self, hash: &KeyHash, day: Day, per_day: u32, cap: u32) -> bool {
        self.refill(hash, day, per_day, cap);
        match self.by_hash.get_mut(hash) {
            Some(p) => {
                p.bank = p.bank.saturating_sub(1);
                true
            }
            None => false,
        }
    }

    /// Player `hash` drove a weekly lap on `day` (it keeps the name's claim alive). Whether that changed anything.
    pub fn note_lap(&mut self, hash: &KeyHash, day: Day) -> bool {
        match self.by_hash.get_mut(hash) {
            Some(p) if p.last_lap.is_none_or(|l| l < day) => {
                p.last_lap = Some(day);
                true
            }
            _ => false,
        }
    }

    pub fn render(&self) -> String {
        let mut text = String::from(PLAYERS_HEADER);
        for p in self.by_hash.values() {
            text.push_str(&format!("{} first={} claim={} last={} bank={} refill={} {}\n", p.hash, p.first, day_or_none(p.claim), day_or_none(p.last_lap), p.bank, p.refill, p.name));
        }
        text
    }

    /// The players of a file's text. A line that is not a player, or a key hash that is there twice, is an error with
    /// its number.
    pub fn parse(text: &str) -> Result<Players, String> {
        let mut players = Players::default();
        for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let p = parse_player(line).map_err(|why| format!("line {}: {why}", i + 1))?;
            if players.by_hash.insert(p.hash, p.clone()).is_some() {
                return Err(format!("line {}: {} is there twice", i + 1, p.hash));
            }
        }
        Ok(players)
    }
}

fn parse_player(line: &str) -> Result<Player, String> {
    let parts: Vec<&str> = line.splitn(7, ' ').collect();
    let [hash, first, claim, last, bank, refill, name] = parts.as_slice() else {
        return Err("not HASH first=DAY claim=DAY|- last=DAY|- bank=N refill=DAY NAME".into());
    };
    let field = |part: &str, key: &str| part.strip_prefix(key).and_then(|v| v.strip_prefix('=')).map(str::to_owned).ok_or_else(|| format!("\"{part}\" is not {key}=..."));
    let day = |part: &str, key: &str| -> Result<Day, String> {
        let v = field(part, key)?;
        Day::parse(&v).ok_or_else(|| format!("{key}: \"{v}\" is not a date (YYYY-MM-DD)"))
    };
    let maybe_day = |part: &str, key: &str| -> Result<Option<Day>, String> { if field(part, key)? == "-" { Ok(None) } else { day(part, key).map(Some) } };
    let hash = KeyHash::parse(hash).ok_or_else(|| format!("\"{hash}\" is not a key hash (32 hex digits)"))?;
    let bank = field(bank, "bank")?;
    let bank = bank.parse::<u32>().map_err(|_| format!("bank: \"{bank}\" is not a whole number"))?;
    let clean_name = clean(name, NAME_CHARS);
    if clean_name.is_empty() || clean_name != *name {
        return Err(format!("\"{name}\" is not a player name"));
    }
    Ok(Player { hash, name: clean_name, first: day(first, "first")?, claim: maybe_day(claim, "claim")?, last_lap: maybe_day(last, "last")?, bank, refill: day(refill, "refill")? })
}

/// What a week rolled (`roll`), kept in `weeks/YYYY-Www.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeekRoll {
    pub week: Week,
    pub track: u8,
    pub car: u8,
    /// #638: every run's weather; dry in a week file without a `Weather` line (a week rolled before there was one)
    pub weather: Weather,
    /// new attempts a day this week (`DailyAttempts` when it was rolled)
    pub attempts: u32,
    /// when it was rolled, ms since 1970 (whole seconds)
    pub rolled_ms: u64,
}

/// `2026-11-16T00:00:03Z` of ms since 1970.
pub(crate) fn stamp(ms: u64) -> String {
    let s = ms / 1000 % 86_400;
    format!("{}T{:02}:{:02}:{:02}Z", Day::from_unix_ms(ms), s / 3600, s / 60 % 60, s % 60)
}

pub(crate) fn parse_stamp(v: &str) -> Option<u64> {
    let (d, t) = v.split_once('T')?;
    let t = t.strip_suffix('Z')?;
    let b = t.as_bytes();
    if b.len() != 8 || b[2] != b':' || b[5] != b':' {
        return None;
    }
    let num = |s: &str, max: u64| s.parse::<u64>().ok().filter(|n| *n <= max && s.bytes().all(|c| c.is_ascii_digit()));
    let (h, m, s) = (num(&t[..2], 23)?, num(&t[3..5], 59)?, num(&t[6..], 59)?);
    Some(Day::parse(d)?.start_ms() + (h * 3600 + m * 60 + s) * 1000)
}

impl WeekRoll {
    /// The file's name in `DailyDir`: `weeks/2026-W47.txt`.
    pub fn file(week: Week) -> String {
        format!("{WEEKS_DIR}/{week}.txt")
    }

    pub fn render(&self) -> String {
        let (from, to) = (self.week.monday(), Day::from_unix_ms(self.week.ends_at_ms()));
        format!(
            "# motorhead-server weekly challenge {}: Monday {from} 00:00 UTC to Monday {to} 00:00 UTC.\n# The server writes this file: edit it only while the server is stopped.\nTrack {}\nCar {}\nWeather {}\nAttempts {}\nRolled {}\n",
            self.week,
            self.track,
            self.car,
            self.weather.name(),
            self.attempts,
            stamp(self.rolled_ms)
        )
    }

    pub fn write(&self) -> Write {
        Write { file: WeekRoll::file(self.week), text: self.render() }
    }

    /// The week's file: the roll, then the results (`book`).
    pub fn write_with(&self, book: &Book) -> Write {
        Write { file: WeekRoll::file(self.week), text: self.render() + &book.render() }
    }

    /// The roll of `week` in a file's text. Every key once (`Weather` may be missing: dry); a line that is none of them (or a `Lap` / `Seen` line,
    /// which are `Book::parse`'s) is an error with its number.
    pub fn parse(week: Week, text: &str) -> Result<WeekRoll, String> {
        let (mut track, mut car, mut weather, mut attempts, mut rolled) = (None, None, None, None, None);
        for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let at = |why: String| format!("line {}: {why}", i + 1);
            let (key, value) = line.split_once(' ').map_or((line, ""), |(k, v)| (k, v.trim()));
            let num = |max: u64| value.parse::<u64>().ok().filter(|n| (1..=max).contains(n)).ok_or_else(|| at(format!("{key}: \"{value}\" is not a whole number from 1 to {max}")));
            let slot = match key.to_ascii_lowercase().as_str() {
                "lap" | "seen" => continue,
                "track" => track.replace(num(u64::from(TRACK_MAX))? as u8).map(|_| ()),
                "car" => car.replace(num(u64::from(CAR_MAX))? as u8).map(|_| ()),
                "weather" => weather.replace(Weather::parse(value).ok_or_else(|| at(format!("Weather: \"{value}\" is not dry, light or heavy")))?).map(|_| ()),
                "attempts" => attempts.replace(num(255)? as u32).map(|_| ()),
                "rolled" => rolled.replace(parse_stamp(value).ok_or_else(|| at(format!("Rolled: \"{value}\" is not a UTC time (2026-11-16T00:00:03Z)")))?).map(|_| ()),
                _ => return Err(at(format!("unknown key \"{key}\"; the keys are Track, Car, Weather, Attempts, Rolled, Lap, Seen"))),
            };
            if slot.is_some() {
                return Err(at(format!("{key} is there twice")));
            }
        }
        fn need<T>(v: Option<T>, key: &str) -> Result<T, String> {
            v.ok_or_else(|| format!("no {key}"))
        }
        Ok(WeekRoll { week, track: need(track, "Track")?, car: need(car, "Car")?, weather: weather.unwrap_or_default(), attempts: need(attempts, "Attempts")?, rolled_ms: need(rolled, "Rolled")? })
    }
}

/// The track and car files an official time may have besides the allowed installs (`known`, #864): their hashes as one
/// trusted player's game reported them (`Daily::pin`, the admin's `daily pin`, `proto::Fingerprint`). Under a pin, a
/// file it never pinned (0) is not checked; without one, only the allowed installs' files are official.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reference {
    pub tracks: [u32; TRACK_MAX as usize],
    pub cars: [u32; CAR_MAX as usize],
    /// whose game they came from, and when (ms since 1970, whole seconds)
    pub pinned: Option<(String, u64)>,
}

const REFERENCE_HEADER: &str = "# motorhead-server weekly challenge reference files: Pinned TIME NAME, Track N HASH, Car N HASH (8 hex digits).\n# A time counts as official with these track and car files or an allowed install's (assets/net/known-installs.txt), and the default tuning; under a pin a file not listed is not checked.\n# The server writes this file at `daily pin` and `daily unpin`: edit it only while the server is stopped.\n";

impl Reference {
    /// The files of `fp` (a car the install did not have stays unpinned), pinned by `name` at `unix_ms`.
    pub fn of(fp: &Fingerprint, name: &str, unix_ms: u64) -> Reference {
        let fp = known::canonical(fp);
        Reference { tracks: fp.tracks, cars: fp.cars, pinned: Some((clean(name, NAME_CHARS), unix_ms / 1000 * 1000)) }
    }

    /// One slot's file is fine: an allowed install's (`known`), or under a pin the pinned one or a slot it did not pin.
    fn slot_ok(&self, pinned: u32, have: u32, known: bool) -> bool {
        known || (self.pinned.is_some() && (pinned == 0 || pinned == have))
    }

    /// Whether a game with `fp` drives track `track` and car `car` with allowed or pinned files.
    pub fn allows(&self, fp: &Fingerprint, track: u8, car: u8) -> bool {
        let pin = Fingerprint { tune: 0, tracks: self.tracks, cars: self.cars };
        let k = known::Known::get();
        self.slot_ok(pin.track(track), fp.track(track), k.track(track, fp.track(track))) && self.slot_ok(pin.car(car), fp.car(car), k.car(car, fp.car(car)))
    }

    /// #838: how many tracks and cars of `fp` `allows` would refuse, over all slots: a pinned slot whose file differs or is
    /// missing, and without a pin every slot whose file is no allowed install's (a car the game lacks is no difference then).
    pub fn differing(&self, fp: &Fingerprint) -> (usize, usize) {
        let k = known::Known::get();
        let n = |pinned: &[u32], have: &[u32], known: &dyn Fn(u8, u32) -> bool| {
            pinned.iter().zip(have).enumerate().filter(|(i, (p, h))| !self.slot_ok(**p, **h, known(*i as u8 + 1, **h)) && (self.pinned.is_some() || **h != 0)).count()
        };
        (n(&self.tracks, &fp.tracks, &|i, h| k.track(i, h)), n(&self.cars, &fp.cars, &|i, h| k.car(i, h)))
    }

    /// Whether a lap driven with `fp` on `track` and `car` is official: the default tuning and allowed or pinned files.
    pub fn official(&self, fp: &Fingerprint, track: u8, car: u8) -> bool {
        fp.tune == DEFAULT_TUNE && self.allows(fp, track, car)
    }

    pub fn render(&self) -> String {
        let mut text = String::from(REFERENCE_HEADER);
        if let Some((name, at)) = &self.pinned {
            text.push_str(&format!("Pinned {} {name}\n", stamp(*at)));
        }
        for (kind, hashes) in [("Track", &self.tracks[..]), ("Car", &self.cars[..])] {
            for (i, v) in hashes.iter().enumerate().filter(|(_, v)| **v != 0) {
                text.push_str(&format!("{kind} {} {v:08x}\n", i + 1));
            }
        }
        text
    }

    pub fn write(&self) -> Write {
        Write { file: REFERENCE_FILE.into(), text: self.render() }
    }

    /// The file's text. A line that is none of the keys, a track or car that is there twice, or a bad value is an error
    /// with its number.
    pub fn parse(text: &str) -> Result<Reference, String> {
        let mut r = Reference::default();
        for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let at = |why: String| format!("line {}: {why}", i + 1);
            let (key, value) = line.split_once(' ').map_or((line, ""), |(k, v)| (k, v.trim()));
            let key = key.to_ascii_lowercase();
            if key == "pinned" {
                let (when, name) = value.split_once(' ').ok_or_else(|| at("not Pinned TIME NAME".into()))?;
                let when = parse_stamp(when).ok_or_else(|| at(format!("Pinned: \"{when}\" is not a UTC time (2026-11-16T00:00:03Z)")))?;
                let name = clean(name, NAME_CHARS);
                if name.is_empty() || r.pinned.replace((name, when)).is_some() {
                    return Err(at("Pinned: no name, or there twice".into()));
                }
                continue;
            }
            let slots: &mut [u32] = match key.as_str() {
                "track" => &mut r.tracks,
                "car" => &mut r.cars,
                _ => return Err(at(format!("unknown key \"{key}\"; the keys are Pinned, Track, Car"))),
            };
            let (n, hash) = value.split_once(' ').ok_or_else(|| at(format!("not {key} N HASH")))?;
            let n = n.parse::<usize>().ok().filter(|n| (1..=slots.len()).contains(n)).ok_or_else(|| at(format!("\"{n}\" is not a number from 1 to {}", slots.len())))?;
            let hash = unhex::<4>(hash.trim()).map(u32::from_be_bytes).filter(|v| *v != 0).ok_or_else(|| at(format!("\"{hash}\" is not a file hash (8 hex digits, not 0)")))?;
            if std::mem::replace(&mut slots[n - 1], hash) != 0 {
                return Err(at(format!("{key} {n} is there twice")));
            }
        }
        // #864: a pin from an allowed install's game holds its slot's canonical hash, as the server's fingerprints do
        let c = known::canonical(&Fingerprint { tune: 0, tracks: r.tracks, cars: r.cars });
        (r.tracks, r.cars) = (c.tracks, c.cars);
        Ok(r)
    }
}

/// A file to write in `DailyDir`: its path there (`/` between folders) and its whole text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Write {
    pub file: String,
    pub text: String,
}

fn under(dir: &Path, file: &str) -> PathBuf {
    file.split('/').fold(dir.to_path_buf(), |p, part| p.join(part))
}

/// A best-lap tape to write in `DailyDir` (`ghost::Tapes`): its path there and its bytes; `None` = remove the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapeWrite {
    pub file: String,
    pub bytes: Option<Arc<[u8]>>,
}

/// Anything the server's `daily_writer` puts in `DailyDir`: a text file or a tape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    File(Write),
    Tape(TapeWrite),
}

impl Job {
    /// The file it writes: of two jobs for one file only the newer needs doing.
    pub fn file(&self) -> &str {
        match self {
            Job::File(w) => &w.file,
            Job::Tape(t) => &t.file,
        }
    }

    pub fn run(&self, dir: &Path) -> io::Result<()> {
        match self {
            Job::File(w) => write(dir, w),
            Job::Tape(t) => write_tape(dir, t),
        }
    }
}

/// Write `w` in `dir`: to a file beside it, synced, then moved over it (its folder made if needed, synced on Unix).
pub fn write(dir: &Path, w: &Write) -> io::Result<()> {
    put(dir, &w.file, w.text.as_bytes())
}

/// Write or remove a tape in `dir` as `write` does; a file to remove that is not there is no error.
pub fn write_tape(dir: &Path, w: &TapeWrite) -> io::Result<()> {
    match &w.bytes {
        Some(b) => put(dir, &w.file, b),
        None => match fs::remove_file(under(dir, &w.file)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

fn put(dir: &Path, file: &str, bytes: &[u8]) -> io::Result<()> {
    let path = under(dir, file);
    let folder = path.parent().unwrap_or(dir).to_path_buf();
    fs::create_dir_all(&folder)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let written = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, &path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written?;
    #[cfg(unix)]
    let _ = fs::File::open(&folder).and_then(|d| d.sync_all());
    Ok(())
}

/// What `open` read: everything the weekly challenge keeps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loaded {
    pub salt: [u8; SALT_BYTES],
    pub players: Players,
    /// the newest `WEEKS_KEPT` rolls, oldest first
    pub weeks: Vec<WeekRoll>,
    /// their results, in the same order
    pub books: Vec<Book>,
    pub reputation: Reputation,
    pub reference: Reference,
    /// #865: the names moved to new keys (`aliases.txt`)
    pub aliases: Aliases,
    /// the best-lap tapes (`ghost`): whole for the weeks above, by their head for older weeks' records
    pub tapes: Vec<(Week, KeyHash, Kept)>,
    /// files in `tapes/` that are not a lap tape: left out (a tape is not worth stopping the server for)
    pub skipped: Vec<String>,
    /// #784: the keys of the feed's last lines (`feed::open`), so a restart tells nothing twice; the feed's file is not in `DailyDir`
    pub feed_seen: Vec<String>,
}

impl Loaded {
    /// The roll's seed: the server's own, out of its salt.
    pub fn seed(&self) -> u64 {
        let half = |r: std::ops::Range<usize>| u64::from_le_bytes(self.salt[r].try_into().unwrap_or([0; 8]));
        half(0..8) ^ half(8..16).rotate_left(29)
    }
}

/// Read a file that may not be there yet (`None`).
fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Open the weekly challenge's folder at the server's start: make it and its `salt` if they are not there, and read
/// the players and the newest weeks. Anything there that cannot be read or understood is an error.
pub fn open(dir: &Path) -> Result<Loaded, String> {
    crate::archive::probe(dir)?;
    let salt_path = dir.join(SALT_FILE);
    let salt = match read(&salt_path)? {
        Some(t) => unhex(t.trim()).ok_or_else(|| format!("{}: not {} hex digits", salt_path.display(), 2 * SALT_BYTES))?,
        None => {
            let salt: [u8; SALT_BYTES] = crate::users::random_bytes()?;
            write(dir, &Write { file: SALT_FILE.into(), text: format!("{}\n", hex(&salt)) }).map_err(|e| format!("{}: {e}", salt_path.display()))?;
            salt
        }
    };
    let players_path = dir.join(PLAYERS_FILE);
    let players = match read(&players_path)? {
        Some(t) => Players::parse(&t).map_err(|e| format!("{}: {e}", players_path.display()))?,
        None => Players::default(),
    };
    let weeks_dir = dir.join(WEEKS_DIR);
    let mut found: Vec<Week> = match fs::read_dir(&weeks_dir) {
        Ok(rd) => rd.flatten().filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".txt")).and_then(Week::parse)).collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("{}: {e}", weeks_dir.display())),
    };
    found.sort();
    let (mut weeks, mut books) = (Vec::new(), Vec::new());
    for week in &found[found.len().saturating_sub(WEEKS_KEPT)..] {
        let path = under(dir, &WeekRoll::file(*week));
        let text = read(&path)?.ok_or_else(|| format!("{}: gone while it was read", path.display()))?;
        weeks.push(WeekRoll::parse(*week, &text).map_err(|e| format!("{}: {e}", path.display()))?);
        books.push(Book::parse(*week, &text).map_err(|e| format!("{}: {e}", path.display()))?);
    }
    let file = |name: &str| -> Result<Option<(PathBuf, String)>, String> {
        let path = dir.join(name);
        Ok(read(&path)?.map(|t| (path, t)))
    };
    let reputation = match file(REPUTATION_FILE)? {
        Some((path, t)) => Reputation::parse(&t).map_err(|e| format!("{}: {e}", path.display()))?,
        None => Reputation::default(),
    };
    let reference = match file(REFERENCE_FILE)? {
        Some((path, t)) => Reference::parse(&t).map_err(|e| format!("{}: {e}", path.display()))?,
        None => Reference::default(),
    };
    let aliases = match file(ALIASES_FILE)? {
        Some((path, t)) => Aliases::parse(&t).map_err(|e| format!("{}: {e}", path.display()))?,
        None => Aliases::default(),
    };
    let (tapes, skipped) = open_tapes(&dir.join(TAPES_DIR), &weeks)?;
    Ok(Loaded { salt, players, weeks, books, reputation, reference, aliases, tapes, skipped, feed_seen: Vec::new() })
}

/// The tapes `open` found, and the files it left out.
type FoundTapes = (Vec<(Week, KeyHash, Kept)>, Vec<String>);

/// The tapes in `folder`: the weeks of `weeks` read whole, older ones by their head (`tape::Info`).
fn open_tapes(folder: &Path, weeks: &[WeekRoll]) -> Result<FoundTapes, String> {
    let names: Vec<String> = match fs::read_dir(folder) {
        Ok(rd) => rd.flatten().filter_map(|e| e.file_name().into_string().ok()).collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("{}: {e}", folder.display())),
    };
    let (mut tapes, mut skipped) = (Vec::new(), Vec::new());
    for name in names {
        // a write cut short leaves its temporary file
        if name.ends_with(".tmp") {
            continue;
        }
        let path = folder.join(&name);
        let read = |(week, hash): (Week, KeyHash)| -> Option<Kept> {
            if weeks.iter().any(|w| w.week == week) {
                let b = fs::read(&path).ok()?;
                let lap = LapTape::decode(week, hash, &b).ok()?;
                Some(Kept { ms: lap.ms, official: lap.official, bytes: b.len(), tape: Some(Arc::new(lap)) })
            } else {
                let mut f = fs::File::open(&path).ok()?;
                let len = f.metadata().ok()?.len();
                let info = crate::tape::Info::read(&mut f, len).ok().filter(|i| i.laps == 1 && i.cars.len() == 1)?;
                Some(Kept { ms: info.race, official: LapTape::official_name(&info.name)?, bytes: len as usize, tape: None })
            }
        };
        match LapTape::parse_file(&name).and_then(|key| Some((key, read(key)?))) {
            Some(((week, hash), kept)) => tapes.push((week, hash, kept)),
            None => skipped.push(format!("{TAPES_DIR}/{name}")),
        }
    }
    tapes.sort_by_key(|(w, h, _)| (*w, *h));
    skipped.sort();
    Ok((tapes, skipped))
}

#[cfg(test)]
mod tests;
