//! The web interface's accounts on disk (#566, our design): who may sign in to the server's web page, with which
//! role, and the hash of their password (`Settings::web_users`, key `WebUsers`).
//!
//! ```text
//! # comment lines and blank lines are ignored
//! alice admin $argon2id$v=19$m=19456,t=2,p=1$...$...
//! bob viewer $argon2id$v=19$m=19456,t=2,p=1$...$... change=1795000000
//! ```
//!
//! A line is a name, a role (`viewer`, `moderator`, `admin`), the Argon2id hash of the password as a PHC string,
//! and `change=UNIXTIME` when the password is a start password that must be changed (the time it was made). The
//! file is strict: a line that is not that is an error with its number, and the server does not start, because
//! starting without the accounts would lose them at the next save. The file never holds a password.
//!
//! Hashing is Argon2id (RFC 9106; OWASP's 19 MiB / 2 passes / 1 lane) through the `argon2` crate, salts from the
//! operating system (`getrandom`): the crate's only outside dependencies, a deliberate exception to "std only".
//!
//! The store (`Users`) has one writer at a time: an edit sees the accounts as they are, the file is written first and
//! the memory changes only when that worked, so a failed write changes nothing. Readers take a snapshot. Every
//! account has a generation, new whenever it is made or its password hash changes (never stored): a sign-in is
//! bound to the name and the generation, so a reset, a new password, or a delete and a new account of the same name
//! end the old sign-ins. A start password is made by the server (`start_password`) and stops working after
//! `START_PASSWORD_SECS`, 7 days (`start_expired`).

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use argon2::{Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version, ARGON2ID_IDENT};

/// The longest account name.
pub const MAX_NAME_CHARS: usize = 24;
/// The shortest and the longest password.
pub const MIN_PASSWORD_CHARS: usize = 10;
pub const MAX_PASSWORD_CHARS: usize = 128;
/// The name nobody may take: the owner token signs its log lines with it.
pub const RESERVED_NAME: &str = "owner";

/// The largest hash cost a stored hash may ask for: every sign-in pays it, so a file with a huge one would let one
/// wrong password take the server's memory or time. Far above what the server makes (`Cost::LIVE`).
pub const MAX_MEMORY_KIB: u32 = 256 * 1024;
pub const MAX_PASSES: u32 = 16;
pub const MAX_LANES: u32 = 4;

/// A start password works this long after it was made (`Account::change`): then only a new one helps.
pub const START_PASSWORD_SECS: u64 = 7 * 24 * 60 * 60;

const SALT_BYTES: usize = 16;
const HASH_BYTES: usize = 32;

const HEADER: &str = "# motorhead-server web accounts: NAME ROLE HASH [change=UNIXTIME]. Roles: viewer, moderator, admin.\n# The server rewrites this file whenever an account changes: edit it only while the server is stopped.\n";

/// What an account may do on the web page, from least to most. The owner token is above all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    /// sees who is connected (no addresses) and the counters
    Viewer,
    /// also the addresses, the bans and the log; kicks, closes, bans, unbans and says
    Moderator,
    /// also the message of the day and the viewer and moderator accounts
    Admin,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Viewer, Role::Moderator, Role::Admin];

    /// The role's word, as the file and the web page spell it.
    pub fn word(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Moderator => "moderator",
            Role::Admin => "admin",
        }
    }

    /// A role by its word, in any case.
    pub fn parse(word: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|r| r.word().eq_ignore_ascii_case(word))
    }
}

/// What is wrong with an account name: 1 to 24 of `A-Z a-z 0-9 _ . -`, a letter first, not `owner`.
pub fn name_problem(name: &str) -> Option<String> {
    let n = name.chars().count();
    if !(1..=MAX_NAME_CHARS).contains(&n) {
        Some(format!("{n} characters; 1 to {MAX_NAME_CHARS}"))
    } else if !name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')) {
        Some("letters, digits, _ . and - only".into())
    } else if !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
        Some("starts with a letter".into())
    } else if name.eq_ignore_ascii_case(RESERVED_NAME) {
        Some(format!("\"{RESERVED_NAME}\" is kept for the owner token"))
    } else {
        None
    }
}

/// What is wrong with a password for account `name`: 10 to 128 printable ASCII characters (a space counts), not the
/// name. It is taken as it is, never trimmed.
pub fn password_problem(name: &str, password: &str) -> Option<String> {
    let n = password.chars().count();
    if !password.chars().all(|c| c == ' ' || c.is_ascii_graphic()) {
        Some("letters, digits, punctuation and spaces only".into())
    } else if !(MIN_PASSWORD_CHARS..=MAX_PASSWORD_CHARS).contains(&n) {
        Some(format!("{n} characters; {MIN_PASSWORD_CHARS} to {MAX_PASSWORD_CHARS}"))
    } else if password.eq_ignore_ascii_case(name) {
        Some("the same as the name".into())
    } else {
        None
    }
}

/// What is wrong with a stored hash: an Argon2id, version 19 PHC string with a salt, a 16 to 64 byte output and a
/// cost under the caps (`MAX_MEMORY_KIB`, `MAX_PASSES`, `MAX_LANES`).
pub fn hash_problem(hash: &str) -> Option<String> {
    let Ok(ph) = PasswordHash::new(hash) else {
        return Some("not a password hash (PHC string)".into());
    };
    if ph.algorithm != ARGON2ID_IDENT {
        return Some(format!("{}, not argon2id", ph.algorithm));
    }
    if ph.version != Some(Version::V0x13.into()) {
        return Some("not version 19 of Argon2".into());
    }
    if ph.salt.as_ref().is_none_or(|s| s.len() < 8) || ph.hash.as_ref().is_none_or(|h| !(16..=64).contains(&h.len())) {
        return Some("no salt or no hash in it".into());
    }
    let Ok(p) = Params::try_from(&ph) else {
        return Some("its cost cannot be read".into());
    };
    if p.m_cost() > MAX_MEMORY_KIB || p.t_cost() > MAX_PASSES || p.p_cost() > MAX_LANES {
        return Some(format!("cost m={} t={} p={} is above the cap (m {MAX_MEMORY_KIB}, t {MAX_PASSES}, p {MAX_LANES})", p.m_cost(), p.t_cost(), p.p_cost()));
    }
    None
}

/// Random bytes from the operating system, for salts, start passwords and session keys (never `wire::Rng`).
pub fn random_bytes<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| format!("no random numbers from the system: {e}"))?;
    Ok(b)
}

/// Whether a start password made at `made` (unix seconds) is too old at `now`. A clock that went back makes none old.
pub fn start_expired(made: u64, now: u64) -> bool {
    now.saturating_sub(made) >= START_PASSWORD_SECS
}

/// The letters of a start password: no `l`, `o`, `0` or `1`, which read alike; 32 of them, so one random byte's low
/// five bits pick one evenly.
const START_LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";

/// A start password for account `name`, made by the server: 16 random letters (80 bits) in four groups,
/// `abcd-efgh-jkmn-pqrs`. It passes `password_problem`.
pub fn start_password(name: &str) -> Result<String, String> {
    loop {
        let bytes: [u8; 16] = random_bytes()?;
        let mut p = String::with_capacity(19);
        for (i, b) in bytes.iter().enumerate() {
            if i > 0 && i % 4 == 0 {
                p.push('-');
            }
            p.push(char::from(START_LETTERS[usize::from(b & 31)]));
        }
        // a name can have this form too, if somebody chose it so
        if password_problem(name, &p).is_none() {
            return Ok(p);
        }
    }
}

/// The cost of a new hash: memory in KiB, passes, lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cost {
    pub memory_kib: u32,
    pub passes: u32,
    pub lanes: u32,
}

impl Cost {
    /// What the server uses: Argon2id at 19 MiB, 2 passes, 1 lane (OWASP's first choice; RFC 9106 lists the higher
    /// ones for machines with memory to spare).
    pub const LIVE: Cost = Cost { memory_kib: 19 * 1024, passes: 2, lanes: 1 };
    /// The lowest Argon2 allows: for tests only.
    pub const TEST: Cost = Cost { memory_kib: Params::MIN_M_COST, passes: 1, lanes: 1 };
}

/// Makes and checks password hashes at one cost. It also holds a hash of a random password at that cost, to check a
/// password of a name that has no account against: the answer then takes as long as a wrong password.
pub struct Hasher {
    argon: Argon2<'static>,
    cost: Cost,
    dummy: String,
}

impl Hasher {
    pub fn new(cost: Cost) -> Result<Hasher, String> {
        let params = Params::new(cost.memory_kib, cost.passes, cost.lanes, Some(HASH_BYTES)).map_err(|e| format!("hash cost {cost:?}: {e}"))?;
        let mut h = Hasher { argon: Argon2::new(Algorithm::Argon2id, Version::V0x13, params), cost, dummy: String::new() };
        let secret: [u8; 24] = random_bytes()?;
        h.dummy = h.hash_bytes(&secret)?;
        Ok(h)
    }

    fn hash_bytes(&self, password: &[u8]) -> Result<String, String> {
        let salt: [u8; SALT_BYTES] = random_bytes()?;
        let ph = self.argon.hash_password_with_salt(password, &salt).map_err(|e| format!("cannot hash: {e}"))?;
        Ok(ph.to_string())
    }

    /// The stored form of a password: an Argon2id PHC string with a fresh salt.
    pub fn hash(&self, password: &str) -> Result<String, String> {
        self.hash_bytes(password.as_bytes())
    }

    /// Whether `password` is the one `hash` was made of. A hash the store would refuse (`hash_problem`) matches
    /// nothing, without being worked out.
    pub fn verify(&self, password: &str, hash: &str) -> bool {
        if hash_problem(hash).is_some() {
            return false;
        }
        PasswordHash::new(hash).is_ok_and(|ph| self.argon.verify_password(password.as_bytes(), &ph).is_ok())
    }

    /// Whether `hash` was made at this hasher's cost. One that was not (a file made by hand) takes another time to
    /// check than the hash of nothing that a name without an account is checked against, so the time tells them apart.
    pub fn same_cost(&self, hash: &str) -> bool {
        let Ok(ph) = PasswordHash::new(hash) else { return false };
        Params::try_from(&ph).is_ok_and(|p| (p.m_cost(), p.t_cost(), p.p_cost()) == (self.cost.memory_kib, self.cost.passes, self.cost.lanes))
    }

    /// Check a password against nothing (a name with no account), at the cost of a real check. Always `false`.
    pub fn verify_none(&self, password: &str) -> bool {
        let _ = self.verify(password, &self.dummy);
        false
    }
}

/// One account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub role: Role,
    /// the password's Argon2id PHC string
    pub hash: String,
    /// `Some(unix seconds)`: the password is a start password made then, to be changed at the first sign-in
    pub change: Option<u64>,
    /// new whenever the account is made or its hash changes; kept in memory only (`Users::edit` sets it)
    pub generation: u64,
}

impl Account {
    /// Whether this is the account called `name` (names are compared without case).
    pub fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }
}

/// What is wrong with a whole list: a bad name or hash, or one name twice (in any case).
fn list_problem(accounts: &[Account]) -> Option<String> {
    for (i, a) in accounts.iter().enumerate() {
        if let Some(why) = name_problem(&a.name) {
            return Some(format!("name \"{}\": {why}", a.name));
        }
        if let Some(why) = hash_problem(&a.hash) {
            return Some(format!("{}: hash: {why}", a.name));
        }
        if accounts[..i].iter().any(|b| b.is(&a.name)) {
            return Some(format!("\"{}\" is there twice (names are not case sensitive)", a.name));
        }
    }
    None
}

/// The accounts a file's text lists, in its order, each with generation 0. A line that is not an account, or a
/// name that is there twice, is an error with its number.
pub fn parse(text: &str) -> Result<Vec<Account>, String> {
    let mut accounts: Vec<Account> = Vec::new();
    for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = |why: String| format!("line {}: {why}", i + 1);
        let words: Vec<&str> = line.split_whitespace().collect();
        let [name, role, hash, rest @ ..] = words.as_slice() else {
            return Err(at("not NAME ROLE HASH [change=UNIXTIME]".into()));
        };
        let change = match rest {
            [] => None,
            [c] => Some(c.strip_prefix("change=").and_then(|t| t.parse::<u64>().ok()).ok_or_else(|| at(format!("\"{c}\" is not change=UNIXTIME")))?),
            [_, extra, ..] => return Err(at(format!("\"{extra}\": nothing may follow change=UNIXTIME"))),
        };
        let role = Role::parse(role).filter(|r| r.word() == *role).ok_or_else(|| at(format!("\"{role}\" is not viewer, moderator or admin")))?;
        let account = Account { name: (*name).to_owned(), role, hash: (*hash).to_owned(), change, generation: 0 };
        accounts.push(account);
        if let Some(why) = list_problem(&accounts) {
            return Err(at(why));
        }
    }
    Ok(accounts)
}

/// The file's text for a list.
fn render(accounts: &[Account]) -> String {
    let mut text = String::from(HEADER);
    for a in accounts {
        text.push_str(&format!("{} {} {}", a.name, a.role.word(), a.hash));
        if let Some(t) = a.change {
            text.push_str(&format!(" change={t}"));
        }
        text.push('\n');
    }
    text
}

/// The accounts in the file at `path`. A file that is not there lists none; one that cannot be read or understood
/// is an error.
pub fn load(path: &Path) -> Result<Vec<Account>, String> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Write the list to `path` (`write_private`). One writer at a time (`Users`).
fn save(path: &Path, accounts: &[Account]) -> io::Result<()> {
    write_private(path, render(accounts).as_bytes())
}

/// Write `bytes` to `path`: to a file beside it that only the server's user may read (0600 on Unix), synced, then
/// moved over it, so a crash in between leaves the old file whole. Also the settings file's (#634), which may hold
/// the owner token.
pub(crate) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let _ = fs::remove_file(&tmp);
    let written = (|| {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written?;
    // the rename itself is on disk once the folder is (Unix; a folder cannot be opened for this on Windows)
    #[cfg(unix)]
    if let Some(dir) = path.parent().map(|d| if d.as_os_str().is_empty() { Path::new(".") } else { d }) {
        let _ = fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

/// The accounts of a running server and their file.
pub struct Users {
    path: PathBuf,
    current: Mutex<Arc<Vec<Account>>>,
    writer: Mutex<()>,
    generation: AtomicU64,
}

/// A lock that a panic elsewhere left poisoned is still the lock: the data under it is replaced whole or not at all.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The file and how many accounts: never a name or a hash.
impl fmt::Debug for Users {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Users({}, {} accounts)", self.path.display(), self.snapshot().len())
    }
}

impl Users {
    /// Read the file at `path` and write it back at once: a file that cannot be read, understood or written is
    /// found out now, not at the first change.
    pub fn open(path: &Path) -> Result<Users, String> {
        let users = Users { path: path.to_path_buf(), current: Mutex::new(Arc::new(Vec::new())), writer: Mutex::new(()), generation: AtomicU64::new(1) };
        let loaded = load(path)?;
        users.edit(|list| {
            *list = loaded;
            Ok(())
        })?;
        Ok(users)
    }

    /// The file.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The accounts as they are now. Later edits do not change it.
    pub fn snapshot(&self) -> Arc<Vec<Account>> {
        Arc::clone(&lock(&self.current))
    }

    /// The account called `name` (any case), as it is now.
    pub fn find(&self, name: &str) -> Option<Account> {
        self.snapshot().iter().find(|a| a.is(name)).cloned()
    }

    /// Change the accounts: `change` gets the list as it is now (other edits wait), and may refuse with an error.
    /// The list it leaves is checked (names, hashes, no name twice), written to the file, and only then becomes the
    /// accounts; any error leaves both as they were. An account that is new or has a new hash gets a new
    /// generation; the others keep theirs, whatever `change` set.
    pub fn edit<R>(&self, change: impl FnOnce(&mut Vec<Account>) -> Result<R, String>) -> Result<R, String> {
        self.edit_or(change)
    }

    /// `edit` with an error of the caller's own, so that what `change` refused stays apart from a list the store
    /// refuses or a file it cannot write (both `E::from` the store's text).
    pub fn edit_or<R, E: From<String>>(&self, change: impl FnOnce(&mut Vec<Account>) -> Result<R, E>) -> Result<R, E> {
        let _one_writer = lock(&self.writer);
        let before = self.snapshot();
        let mut list: Vec<Account> = before.as_ref().clone();
        let answer = change(&mut list)?;
        for a in &mut list {
            a.generation = match before.iter().find(|b| b.is(&a.name)) {
                Some(b) if b.hash == a.hash => b.generation,
                _ => self.generation.fetch_add(1, Ordering::Relaxed),
            };
        }
        if let Some(why) = list_problem(&list) {
            return Err(E::from(why));
        }
        save(&self.path, &list).map_err(|e| E::from(format!("cannot write {}: {e}", self.path.display())))?;
        *lock(&self.current) = Arc::new(list);
        Ok(answer)
    }
}

#[cfg(test)]
mod tests;
