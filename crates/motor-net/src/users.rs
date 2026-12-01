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
mod tests {
    use super::*;
    use std::sync::OnceLock;

    /// One hasher at the lowest cost for every test (making one hashes once).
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
            let d = std::env::temp_dir().join(format!("motor-net-users-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_hash_checks_its_own_password_only() {
        let h = hasher();
        let hash = h.hash("correct horse battery").unwrap();
        assert!(hash.starts_with("$argon2id$v=19$m=8,t=1,p=1$"), "{hash}");
        assert_eq!(hash_problem(&hash), None);
        assert!(h.verify("correct horse battery", &hash));
        assert!(!h.verify("correct horse batterY", &hash));
        assert!(!h.verify("correct horse battery ", &hash), "never trimmed");
        assert!(!h.verify("", &hash));
        // the same password twice is two hashes (a new salt each time)
        assert_ne!(hash, h.hash("correct horse battery").unwrap());
        // no account: false, at the cost of a check
        assert!(!h.verify_none("correct horse battery"));
        assert!(!h.verify("x", "not a hash"));
    }

    #[test]
    fn start_passwords_are_random_readable_and_good_passwords() {
        let a = start_password("vera").unwrap();
        assert_eq!(a.len(), 19, "{a}");
        assert!(a.split('-').all(|g| g.len() == 4 && g.bytes().all(|b| START_LETTERS.contains(&b))), "{a}");
        assert_eq!(password_problem("vera", &a), None);
        assert_ne!(a, start_password("vera").unwrap());
        // never the name, also when the name looks like one
        let name = "abcd-efgh-ijkm-npqr";
        assert_eq!(name_problem(name), None);
        assert_ne!(start_password(name).unwrap(), name);
    }

    #[test]
    fn a_start_password_is_good_for_seven_days() {
        let made = 1_795_000_000;
        assert!(!start_expired(made, made));
        assert!(!start_expired(made, made + START_PASSWORD_SECS - 1));
        assert!(start_expired(made, made + START_PASSWORD_SECS));
        assert!(!start_expired(made, made - 3600), "a clock that went back");
        assert_eq!(START_PASSWORD_SECS, 604_800);
    }

    #[test]
    fn a_hash_at_another_cost_is_told() {
        let h = hasher();
        assert!(h.same_cost(&h.hash("a password here").unwrap()));
        let other = Hasher::new(Cost { memory_kib: 16, passes: 1, lanes: 1 }).unwrap();
        assert!(!h.same_cost(&other.hash("a password here").unwrap()) && !h.same_cost("not a hash"));
    }

    #[test]
    fn the_live_cost_is_owasps() {
        // what the server writes: m=19456 (19 MiB), t=2, p=1; the caps are far above it
        let c = Cost::LIVE;
        assert_eq!((c.memory_kib, c.passes, c.lanes), (19_456, 2, 1));
        assert!(c.memory_kib <= MAX_MEMORY_KIB && c.passes <= MAX_PASSES && c.lanes <= MAX_LANES);
    }

    #[test]
    fn a_hash_out_of_range_is_refused() {
        let good = hasher().hash("a password here").unwrap();
        let tail = good.splitn(5, '$').nth(4).unwrap(); // salt$hash
        let with = |head: &str| format!("{head}${tail}");
        assert_eq!(hash_problem(&with("$argon2id$v=19$m=262144,t=16,p=4")), None, "at the caps");
        assert!(hash_problem(&with("$argon2id$v=19$m=262145,t=1,p=1")).unwrap().contains("above the cap"));
        assert!(hash_problem(&with("$argon2id$v=19$m=8,t=17,p=1")).unwrap().contains("above the cap"));
        assert!(hash_problem(&with("$argon2id$v=19$m=64,t=1,p=5")).unwrap().contains("above the cap"));
        assert!(hash_problem(&with("$argon2i$v=19$m=8,t=1,p=1")).unwrap().contains("not argon2id"));
        assert!(hash_problem(&with("$argon2id$v=16$m=8,t=1,p=1")).unwrap().contains("version 19"));
        assert!(hash_problem(&with("$argon2id$m=8,t=1,p=1")).unwrap().contains("version 19"));
        assert!(hash_problem("$argon2id$v=19$m=8,t=1,p=1").is_some(), "no salt, no hash");
        assert!(hash_problem("hunter2hunter2").is_some());
        // and such a hash matches nothing, whatever the password
        assert!(!hasher().verify("a password here", &with("$argon2id$v=19$m=262145,t=1,p=1")));
        // a cost Argon2 itself refuses cannot make a hasher
        assert!(Hasher::new(Cost { memory_kib: 1, passes: 1, lanes: 1 }).is_err());
    }

    #[test]
    fn names_and_passwords() {
        for good in ["a", "Alice", "bob_2", "x.y-z", &"n".repeat(MAX_NAME_CHARS)] {
            assert_eq!(name_problem(good), None, "{good}");
        }
        assert_eq!(name_problem("").unwrap(), "0 characters; 1 to 24");
        assert!(name_problem(&"n".repeat(MAX_NAME_CHARS + 1)).is_some());
        assert!(name_problem("2fast").unwrap().contains("letter"));
        assert!(name_problem("_x").unwrap().contains("letter"));
        assert!(name_problem("al ice").unwrap().contains("only"));
        assert!(name_problem("alïce").unwrap().contains("only"));
        assert!(name_problem("Owner").unwrap().contains("owner token"));
        assert_eq!(name_problem("owners"), None);

        assert_eq!(password_problem("bob", "ten chars!"), None, "spaces count");
        assert_eq!(password_problem("bob", &"p".repeat(MAX_PASSWORD_CHARS)), None);
        assert_eq!(password_problem("bob", "nine char").unwrap(), "9 characters; 10 to 128");
        assert!(password_problem("bob", &"p".repeat(MAX_PASSWORD_CHARS + 1)).is_some());
        assert!(password_problem("bob", "tab\there12345").unwrap().contains("only"));
        assert!(password_problem("bob", "pässwörd1234").unwrap().contains("only"));
        assert!(password_problem("Lancelot_1", "lancelot_1").unwrap().contains("name"));
        // a password is not trimmed: spaces around it count, so this one is 12 characters
        assert_eq!(password_problem("bob", " 1234567890 "), None);
    }

    #[test]
    fn roles_are_ordered_and_spelled() {
        assert!(Role::Viewer < Role::Moderator && Role::Moderator < Role::Admin);
        assert_eq!(Role::ALL.map(Role::word), ["viewer", "moderator", "admin"]);
        assert_eq!((Role::parse("ADMIN"), Role::parse("mod")), (Some(Role::Admin), None));
    }

    #[test]
    fn parse_is_strict_and_names_the_line() {
        let a = account("alice", Role::Admin, "alice's password");
        let ok = format!("\u{feff}# accounts\n\n{} admin {}\r\nBob viewer {} change=1795000000\n", a.name, a.hash, a.hash);
        let list = parse(&ok).unwrap();
        assert_eq!(list.iter().map(|a| (a.name.as_str(), a.role, a.change)).collect::<Vec<_>>(), [("alice", Role::Admin, None), ("Bob", Role::Viewer, Some(1_795_000_000))]);

        let line3 = |bad: &str| parse(&format!("# x\n{} admin {}\n{bad}\n", a.name, a.hash)).unwrap_err();
        assert_eq!(line3("bob viewer"), "line 3: not NAME ROLE HASH [change=UNIXTIME]");
        assert_eq!(line3(&format!("bob boss {}", a.hash)), "line 3: \"boss\" is not viewer, moderator or admin");
        assert!(line3(&format!("bob Viewer {}", a.hash)).contains("\"Viewer\" is not"), "the file spells roles in lower case");
        assert_eq!(line3(&format!("bob viewer {} change=soon", a.hash)), "line 3: \"change=soon\" is not change=UNIXTIME");
        assert_eq!(line3(&format!("bob viewer {} note", a.hash)), "line 3: \"note\" is not change=UNIXTIME");
        assert_eq!(line3(&format!("bob viewer {} change=1 note", a.hash)), "line 3: \"note\": nothing may follow change=UNIXTIME");
        assert!(line3(&format!("bob viewer {} # a comment", a.hash)).starts_with("line 3: "), "no comments after an account");
        assert!(line3("bob viewer hunter2hunter2").starts_with("line 3: bob: hash: not a password hash"));
        assert!(line3(&format!("2bob viewer {}", a.hash)).starts_with("line 3: name \"2bob\": starts with a letter"));
        assert!(line3(&format!("owner admin {}", a.hash)).contains("owner token"));
        assert_eq!(line3(&format!("ALICE viewer {}", a.hash)), "line 3: \"ALICE\" is there twice (names are not case sensitive)");
        assert!(parse("").unwrap().is_empty());
    }

    #[test]
    fn open_saves_and_loads_the_same_accounts() {
        let d = Dir::new("roundtrip");
        let path = d.0.join("users.txt");
        let users = Users::open(&path).unwrap();
        assert!(users.snapshot().is_empty(), "no file, no accounts");
        assert!(fs::read_to_string(&path).unwrap().starts_with("# motorhead-server web accounts"), "and the file is made at once");
        let (alice, mut bob) = (account("alice", Role::Admin, "alice's password"), account("bob", Role::Viewer, "bob's password"));
        bob.change = Some(1_795_000_000);
        users.edit(|l| {
            l.extend([alice.clone(), bob.clone()]);
            Ok(())
        })
        .unwrap();
        let back = load(&path).unwrap();
        assert_eq!(back.iter().map(|a| (&a.name, a.role, &a.hash, a.change)).collect::<Vec<_>>(), [(&alice.name, alice.role, &alice.hash, None), (&bob.name, bob.role, &bob.hash, bob.change)]);
        // a second start reads them back
        let again = Users::open(&path).unwrap();
        assert_eq!(again.find("BOB").map(|a| (a.role, a.change)), Some((Role::Viewer, Some(1_795_000_000))));
        // no temporary file is left behind
        let left: Vec<_> = fs::read_dir(&d.0).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, ["users.txt"]);
    }

    #[test]
    fn the_file_holds_hashes_never_passwords() {
        let d = Dir::new("nopass");
        let users = Users::open(&d.0.join("users.txt")).unwrap();
        users.edit(|l| {
            l.push(account("carol", Role::Moderator, "carol-secret-1"));
            Ok(())
        })
        .unwrap();
        let text = fs::read_to_string(users.path()).unwrap();
        assert!(!text.contains("carol-secret-1") && text.contains("carol moderator $argon2id$"), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn only_the_servers_user_may_read_the_file() {
        use std::os::unix::fs::PermissionsExt;
        let d = Dir::new("mode");
        let path = d.0.join("users.txt");
        // also when the file was there before with a looser mode
        fs::write(&path, "").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let _users = Users::open(&path).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn a_bad_file_is_an_error_not_an_empty_list() {
        let d = Dir::new("bad");
        let path = d.0.join("users.txt");
        fs::write(&path, "# x\nalice admin nonsense\n").unwrap();
        let e = Users::open(&path).err().unwrap();
        assert!(e.ends_with("users.txt: line 2: alice: hash: not a password hash (PHC string)"), "{e}");
        assert_eq!(fs::read_to_string(&path).unwrap(), "# x\nalice admin nonsense\n", "the file is left as it was");
        // a folder where the file should be
        assert!(Users::open(&d.0).is_err());
        // and a folder that is not there cannot take the file
        assert!(Users::open(&d.0.join("no-such-folder").join("users.txt")).is_err());
    }

    #[test]
    fn a_refused_or_failed_edit_changes_nothing() {
        let d = Dir::new("refused");
        let path = d.0.join("users.txt");
        let users = Users::open(&path).unwrap();
        users.edit(|l| {
            l.push(account("alice", Role::Admin, "alice's password"));
            Ok(())
        })
        .unwrap();
        let (file, before) = (fs::read_to_string(&path).unwrap(), users.snapshot());
        // the edit says no
        assert_eq!(users.edit(|l| { l.clear(); Err::<(), _>("no".into()) }), Err("no".into()));
        // a name twice, in another case
        let e = users.edit(|l| {
            l.push(account("Alice", Role::Viewer, "another password"));
            Ok(())
        });
        assert!(e.unwrap_err().contains("twice"));
        // a bad name, a bad hash
        assert!(users.edit(|l| { l.push(account("owner", Role::Admin, "x password x")); Ok(()) }).is_err());
        assert!(users.edit(|l| { l[0].hash = "plain text".into(); Ok(()) }).is_err());
        // what the edit refused and what the store refused stay apart
        #[derive(Debug, PartialEq)]
        enum Why {
            Mine,
            Store(String),
        }
        impl From<String> for Why {
            fn from(s: String) -> Why {
                Why::Store(s)
            }
        }
        assert_eq!(users.edit_or(|_| Err::<(), _>(Why::Mine)), Err(Why::Mine));
        assert!(matches!(users.edit_or(|l| { l.push(account("ALICE", Role::Viewer, "another password")); Ok::<(), Why>(()) }), Err(Why::Store(s)) if s.contains("twice")));
        // the file cannot be written: its folder is gone
        let gone = Users { path: d.0.join("gone").join("users.txt"), ..Users::open(&d.0.join("other.txt")).unwrap() };
        assert!(gone.edit(|l| { l.push(account("dave", Role::Viewer, "dave's password")); Ok(()) }).unwrap_err().starts_with("cannot write "));
        assert!(gone.snapshot().is_empty(), "the memory is as it was");
        assert_eq!((fs::read_to_string(&path).unwrap(), users.snapshot()), (file, before));
    }

    #[test]
    fn generations_change_with_the_password_only() {
        let d = Dir::new("generation");
        let users = Users::open(&d.0.join("users.txt")).unwrap();
        users.edit(|l| {
            l.extend([account("alice", Role::Admin, "alice's password"), account("bob", Role::Viewer, "bob's password")]);
            Ok(())
        })
        .unwrap();
        let g = |name: &str| users.find(name).unwrap().generation;
        let (a0, b0) = (g("alice"), g("bob"));
        assert_ne!(a0, b0);
        // a new role, or an edit that tries to set it, keeps the generation (the role is read at every request)
        users.edit(|l| {
            l[1].role = Role::Moderator;
            l[1].generation = 999;
            Ok(())
        })
        .unwrap();
        assert_eq!((g("alice"), g("bob")), (a0, b0));
        // a new password is a new generation
        users.edit(|l| {
            l[1].hash = hasher().hash("bob's new password").unwrap();
            Ok(())
        })
        .unwrap();
        let b1 = g("bob");
        assert!(b1 != b0 && g("alice") == a0);
        // deleted and made again with the same hash text: still a new account
        let old = users.find("bob").unwrap();
        users.edit(|l| { l.retain(|a| !a.is("bob")); Ok(()) }).unwrap();
        users.edit(|l| { l.push(old.clone()); Ok(()) }).unwrap();
        assert!(g("bob") > b1);
        // and a restart gives everybody new ones, so no sign-in outlives the server
        let again = Users::open(users.path()).unwrap();
        assert!(again.snapshot().iter().all(|a| a.generation >= 1));
    }

    #[test]
    fn edits_at_once_leave_a_whole_file_with_all_of_them() {
        let d = Dir::new("threads");
        let users = Arc::new(Users::open(&d.0.join("users.txt")).unwrap());
        let hash = hasher().hash("everybody's password").unwrap();
        let threads: Vec<_> = (0..2)
            .map(|t| {
                let (users, hash) = (Arc::clone(&users), hash.clone());
                std::thread::spawn(move || {
                    for i in 0..25 {
                        users
                            .edit(|l| {
                                l.push(Account { name: format!("u{t}_{i}"), role: Role::Viewer, hash: hash.clone(), change: None, generation: 0 });
                                Ok(())
                            })
                            .unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let on_disk = load(users.path()).unwrap();
        assert_eq!((on_disk.len(), users.snapshot().len()), (50, 50));
        let mut gens: Vec<u64> = users.snapshot().iter().map(|a| a.generation).collect();
        gens.sort();
        gens.dedup();
        assert_eq!(gens.len(), 50, "each a generation of its own");
    }

    /// How long one sign-in takes at the server's cost (#566: report it). `cargo test --release -p motor-net
    /// live_hash_time -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_hash_time() {
        let h = Hasher::new(Cost::LIVE).unwrap();
        let hash = h.hash("a password to time").unwrap();
        let t = std::time::Instant::now();
        for _ in 0..10 {
            assert!(h.verify("a password to time", &hash));
        }
        println!("one Argon2id check at {:?}: {:?}", Cost::LIVE, t.elapsed() / 10);
    }
}
