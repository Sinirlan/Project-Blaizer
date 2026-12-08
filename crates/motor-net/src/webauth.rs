//! Who is asking the web interface (#566, our design): the callers, what a role may do, and the sign-ins.
//!
//! Nothing here reads a clock or a socket: every function is given the server's time, so the rules are tested with
//! a made-up one. `web.rs` does the HTTP around it (`Web::authorise`).
//!
//! A sign-in is a session: a key (`mhs_` and 64 hex digits, 32 random bytes of the operating system), the account's
//! name and the generation the account had then (`users::Account::generation`). It lasts `SESSION_MS` from the
//! sign-in, whatever is done with it. It is found again only while an account of that name has that generation, so
//! a reset, a new password, or a delete and a new account of the same name end it. The role is not kept: it is read
//! from the account at every request. Sessions are in memory only, so a restart ends them all.
//!
//! An account has at most `PER_ACCOUNT` sessions and the server `MAX_SESSIONS`; the one that did something longest
//! ago makes room. Doing something is the sign-in or a request that changes something: the page's poll does not
//! count, or every open tab would be the newest.

use crate::server::Admin;
use crate::users::{self, name_problem, Account, Role, RESERVED_NAME};

/// What a sign-in key starts with. No owner token may (`web::token_problem`): the two are told apart by it.
pub(crate) const KEY_PREFIX: &str = "mhs_";
const KEY_BYTES: usize = 32;
/// How long a sign-in lasts: 12 hours.
pub(crate) const SESSION_MS: u64 = 12 * 60 * 60 * 1000;
/// Sign-ins of one account at a time.
pub(crate) const PER_ACCOUNT: usize = 8;
/// Sign-ins of all accounts at a time.
pub(crate) const MAX_SESSIONS: usize = 256;

/// Equal, in a time that depends on the lengths only.
pub(crate) fn same(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    std::hint::black_box(diff) == 0
}

/// Who sent a request that may be answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Caller {
    /// the owner token: above every role
    Owner,
    /// a signed-in account, as it is now; `change` = its password is a start password that must be changed first
    Account { name: String, role: Role, change: bool },
}

impl Caller {
    /// Whether the caller may do what needs `role`.
    pub(crate) fn may(&self, need: Role) -> bool {
        match self {
            Caller::Owner => true,
            Caller::Account { role, .. } => *role >= need,
        }
    }

    /// The account's name; the owner token's is `owner`, which no account can have.
    pub(crate) fn name(&self) -> &str {
        match self {
            Caller::Owner => RESERVED_NAME,
            Caller::Account { name, .. } => name,
        }
    }

    /// The role's word; the owner token's is `owner`.
    pub(crate) fn role_word(&self) -> &'static str {
        match self {
            Caller::Owner => RESERVED_NAME,
            Caller::Account { role, .. } => role.word(),
        }
    }

    /// For a log line: `owner`, or `alice (moderator)`.
    pub(crate) fn label(&self) -> String {
        match self {
            Caller::Owner => RESERVED_NAME.to_owned(),
            Caller::Account { name, role, .. } => format!("{name} ({})", role.word()),
        }
    }
}

/// The least role that may send a command. Every command is named here: a new one does not compile until it has a
/// role.
pub(crate) fn need(cmd: &Admin) -> Role {
    match cmd {
        Admin::Kick(_) | Admin::CloseSession(_) | Admin::Ban(_) | Admin::Unban(_) | Admin::Say(_) => Role::Moderator,
        // #578: looking at the weekly challenge and striking a time; changing what it is played with is the admin's
        Admin::Daily | Admin::DailyStrike(_) | Admin::DailyReplay(_) => Role::Moderator,
        // #816: like a weekly strike
        Admin::RecordsStrike(_) => Role::Moderator,
        Admin::SetMotd(_) | Admin::DailyReroll | Admin::DailyPin(_) | Admin::DailyUnpin | Admin::DailyRelease(_) => Role::Admin,
        // #865: the codes and moving a name to another key
        Admin::NameCodes | Admin::NameMove(..) => Role::Admin,
        // #634: never parsed from a request; `/api/settings` lets the owner token alone send it
        Admin::Configure(_) => Role::Admin,
    }
}

/// #817: the words of the web console that are not an `Admin` command. `status` and `help` only read, but `status`
/// shows addresses, so both need a moderator; `quit` is the program's own console.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    Status,
    Help,
    Quit,
}

impl Word {
    pub(crate) fn of(line: &str) -> Option<Word> {
        match line.trim() {
            "status" => Some(Word::Status),
            "help" | "?" => Some(Word::Help),
            "quit" | "exit" => Some(Word::Quit),
            _ => None,
        }
    }
}

/// The least role that may use the console's own words.
pub(crate) const WORD_ROLE: Role = Role::Moderator;

/// What the web console's `help` lists: the usage, a line that parses as it (the test checks its role against `need`)
/// and the least role. The words first, then the commands as `ADMIN_COMMANDS` names them.
const HELP: &[(&str, &str, Role)] = &[
    ("status", "status", WORD_ROLE),
    ("help", "help", WORD_ROLE),
    ("kick ID", "kick 1", Role::Moderator),
    ("close ID", "close 1", Role::Moderator),
    ("ban IP", "ban 192.0.2.1", Role::Moderator),
    ("unban IP", "unban 192.0.2.1", Role::Moderator),
    ("say TEXT", "say hi", Role::Moderator),
    ("daily", "daily", Role::Moderator),
    ("daily strike NAME", "daily strike Ann", Role::Moderator),
    ("daily replay NAME", "daily replay Ann", Role::Moderator),
    ("records strike NAME", "records strike Ann", Role::Moderator),
    ("motd [TEXT]", "motd hi", Role::Admin),
    ("daily reroll", "daily reroll", Role::Admin),
    ("daily pin ID", "daily pin 1", Role::Admin),
    ("daily unpin", "daily unpin", Role::Admin),
    ("daily release NAME", "daily release Ann", Role::Admin),
    ("name codes", "name codes", Role::Admin),
    ("name move NAME CODE", "name move Ann 3F9A-C21B", Role::Admin),
    ("name release NAME", "name release Ann", Role::Admin),
];

/// The answer to `help`: the commands this caller may send.
pub(crate) fn help_text(caller: &Caller) -> String {
    let mut text = String::from("commands you may send (ids as status shows them):");
    for (usage, _, role) in HELP {
        if caller.may(*role) {
            text.push_str("\n  ");
            text.push_str(usage);
        }
    }
    text.push_str("\nquit works only on the server's own console.");
    text
}

/// A command for the log, spelled by the server from what it understood, never the request's own text. What was
/// said and the new message of the day are in the server's own `admin:` line, cleaned.
pub(crate) fn describe(cmd: &Admin) -> String {
    match cmd {
        Admin::Kick(id) => format!("kick {id}"),
        Admin::CloseSession(id) => format!("close {id}"),
        Admin::Ban(ip) => format!("ban {ip}"),
        Admin::Unban(ip) => format!("unban {ip}"),
        Admin::Say(_) => "say".to_owned(),
        Admin::SetMotd(_) => "motd".to_owned(),
        // the names were cleaned by `Admin::parse`
        Admin::Daily => "daily".to_owned(),
        Admin::DailyStrike(name) => format!("daily strike {name}"),
        Admin::DailyReplay(name) => format!("daily replay {name}"),
        Admin::DailyReroll => "daily reroll".to_owned(),
        Admin::DailyPin(id) => format!("daily pin {id}"),
        Admin::DailyUnpin => "daily unpin".to_owned(),
        Admin::DailyRelease(name) => format!("name release {name}"),
        Admin::NameCodes => "name codes".to_owned(),
        Admin::NameMove(name, code) => format!("name move {name} {code}"),
        Admin::Configure(_) => "settings".to_owned(),
        Admin::RecordsStrike(name) => format!("records strike {name}"),
    }
}

/// A change to the accounts (`POST /api/users`, #566 phase 3), one line: `add NAME ROLE`, `role NAME ROLE`,
/// `reset NAME`, `del NAME`. The name has passed `name_problem`, so it is safe to say back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UserCmd {
    /// a new account with a start password the server makes
    Add(String, Role),
    /// another role for an account
    SetRole(String, Role),
    /// a new start password for an account: its sign-ins end
    Reset(String),
    /// the account goes, and its sign-ins with it
    Del(String),
}

/// The commands' forms, for an error.
pub(crate) const USER_COMMANDS: &str = "add NAME ROLE, role NAME ROLE, reset NAME, del NAME (roles: viewer, moderator, admin)";

impl UserCmd {
    pub(crate) fn parse(line: &str) -> Result<UserCmd, String> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let name = |n: &str| match name_problem(n) {
            None => Ok(n.to_owned()),
            Some(why) => Err(format!("the name: {why}")),
        };
        let role = |r: &str| Role::parse(r).ok_or_else(|| "the role is viewer, moderator or admin".to_owned());
        match words.as_slice() {
            ["add", n, r] => Ok(UserCmd::Add(name(n)?, role(r)?)),
            ["role", n, r] => Ok(UserCmd::SetRole(name(n)?, role(r)?)),
            ["reset", n] => Ok(UserCmd::Reset(name(n)?)),
            ["del", n] => Ok(UserCmd::Del(name(n)?)),
            _ => Err(format!("not a command: {USER_COMMANDS}")),
        }
    }

    /// Its first word, for a log line that may not name an account that is not there.
    pub(crate) fn verb(&self) -> &'static str {
        match self {
            UserCmd::Add(..) => "add",
            UserCmd::SetRole(..) => "role",
            UserCmd::Reset(_) => "reset",
            UserCmd::Del(_) => "del",
        }
    }
}

/// Whether `caller` may make or change the account called `target` while it has (or will have) each of `roles`,
/// with the accounts as `accounts` are: why not, if not. The owner token may do anything. An account may manage the
/// roles below its own, and only an admin manages accounts at all: an admin makes and changes viewers and
/// moderators, and admin accounts are the owner token's. Nobody changes their own account here (a new password is
/// `/api/password`). The caller's role is read from `accounts`, so a role taken away a moment ago counts.
pub(crate) fn may_edit(caller: &Caller, accounts: &[Account], target: &str, roles: &[Role]) -> Result<(), String> {
    let Caller::Account { name, .. } = caller else { return Ok(()) };
    let Some(me) = accounts.iter().find(|a| a.is(name)) else {
        return Err("your account is gone".into());
    };
    if me.is(target) {
        return Err("not your own account (a new password is /api/password)".into());
    }
    if me.role < Role::Admin {
        return Err(format!("the role {} may not manage accounts", me.role.word()));
    }
    if roles.iter().any(|r| *r >= me.role) {
        return Err(format!("the role {} manages the roles below its own; admin accounts need the owner token", me.role.word()));
    }
    Ok(())
}

/// Whether a bearer is meant as a sign-in key: then it is looked up as one and never compared with the owner token.
pub(crate) fn is_session_key(bearer: &str) -> bool {
    bearer.starts_with(KEY_PREFIX)
}

/// Whether `key` has the form of the keys `new_key` makes.
fn key_form(key: &str) -> bool {
    key.strip_prefix(KEY_PREFIX).is_some_and(|hex| hex.len() == 2 * KEY_BYTES && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// A new sign-in key, from the operating system's random numbers.
pub(crate) fn new_key() -> Result<String, String> {
    let bytes: [u8; KEY_BYTES] = users::random_bytes()?;
    let mut key = String::with_capacity(KEY_PREFIX.len() + 2 * KEY_BYTES);
    key.push_str(KEY_PREFIX);
    for b in bytes {
        key.push_str(&format!("{b:02x}"));
    }
    Ok(key)
}

struct Session {
    key: String,
    /// the account's name, as the account spells it
    name: String,
    generation: u64,
    made_ms: u64,
    /// the sign-in, or the last request that changed something
    acted_ms: u64,
}

/// The sign-ins of a running server.
#[derive(Default)]
pub(crate) struct Sessions {
    list: Vec<Session>,
}

impl Sessions {
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.list.len()
    }

    /// Sign `account` in under `key` (a `new_key`). Sessions past their time go first; then, of the account's
    /// `PER_ACCOUNT` and of the `MAX_SESSIONS` in all, the one that did something longest ago makes room.
    pub(crate) fn open(&mut self, now_ms: u64, account: &Account, key: String) {
        self.list.retain(|s| now_ms.saturating_sub(s.made_ms) < SESSION_MS);
        while self.list.iter().filter(|s| account.is(&s.name)).count() >= PER_ACCOUNT {
            self.drop_idlest(|s| account.is(&s.name));
        }
        while self.list.len() >= MAX_SESSIONS {
            self.drop_idlest(|_| true);
        }
        self.list.push(Session { key, name: account.name.clone(), generation: account.generation, made_ms: now_ms, acted_ms: now_ms });
    }

    /// Of the sessions `of` picks, end the one that did something longest ago.
    fn drop_idlest(&mut self, of: impl Fn(&Session) -> bool) {
        if let Some(i) = self.list.iter().enumerate().filter(|(_, s)| of(s)).min_by_key(|(_, s)| s.acted_ms).map(|(i, _)| i) {
            self.list.remove(i);
        }
    }

    /// Who `key` is signed in as, with the account as it is now in `accounts`: the key is a session's, the session
    /// is younger than `SESSION_MS`, and an account of its name still has its generation. `acted` = the request
    /// changes something (a poll does not).
    ///
    /// A session whose account is gone or has a new generation is forgotten when its own key comes, never in a
    /// sweep of the others: `accounts` may be a moment older than another account's newest sign-in, and would end
    /// it. For the key that is asked about it cannot be: whoever sends a key got it after its account was written.
    pub(crate) fn find(&mut self, now_ms: u64, key: &str, acted: bool, accounts: &[Account]) -> Option<Caller> {
        self.list.retain(|s| now_ms.saturating_sub(s.made_ms) < SESSION_MS);
        if !key_form(key) {
            return None;
        }
        // every key is compared, and whole: the time taken says nothing about which one it was or how near
        let mut hit = None;
        for (i, s) in self.list.iter().enumerate() {
            if same(s.key.as_bytes(), key.as_bytes()) {
                hit = Some(i);
            }
        }
        let i = hit?;
        let session = &mut self.list[i];
        let Some(account) = accounts.iter().find(|a| a.is(&session.name) && a.generation == session.generation) else {
            self.list.remove(i);
            return None;
        };
        if acted {
            session.acted_ms = now_ms;
        }
        Some(Caller::Account { name: account.name.clone(), role: account.role, change: account.change.is_some() })
    }

    /// How many sign-ins `account` (as it is now) has open at `now_ms`.
    pub(crate) fn count(&self, now_ms: u64, account: &Account) -> usize {
        self.list.iter().filter(|s| account.is(&s.name) && s.generation == account.generation && now_ms.saturating_sub(s.made_ms) < SESSION_MS).count()
    }

    /// End every sign-in of the account called `name` that `accounts` no longer has: all of them when it is gone,
    /// those of an older password when it has a new one. `accounts` must be taken while these sessions are locked:
    /// then no sign-in here is newer than it (`find` says why that matters).
    pub(crate) fn end_stale(&mut self, name: &str, accounts: &[Account]) {
        let now = accounts.iter().find(|a| a.is(name)).map(|a| a.generation);
        self.list.retain(|s| !s.name.eq_ignore_ascii_case(name) || Some(s.generation) == now);
    }

    /// End the session of `key`. Whether there was one.
    pub(crate) fn close(&mut self, key: &str) -> bool {
        let before = self.list.len();
        self.list.retain(|s| !same(s.key.as_bytes(), key.as_bytes()));
        self.list.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #817: `help` lists what the roles may send, and `need` is where that is decided.
    #[test]
    fn the_help_table_agrees_with_the_roles() {
        for (usage, example, role) in HELP {
            let wanted = match Word::of(example) {
                Some(_) => WORD_ROLE,
                None => need(&Admin::parse(example).unwrap_or_else(|e| panic!("{example}: {e}"))),
            };
            assert_eq!(wanted, *role, "{usage}");
        }
        // every verb and sub-verb the parser names (the lower-case words; the arguments are upper-case) is in the table
        let words = crate::server::ADMIN_COMMANDS.split(|c: char| !c.is_ascii_alphabetic()).filter(|w| !w.is_empty() && w.chars().all(|c| c.is_ascii_lowercase()));
        for word in words {
            assert!(HELP.iter().any(|(usage, _, _)| usage.split_whitespace().any(|t| t == word)), "{word} is not in HELP");
        }
        let moderator = Caller::Account { name: "m".into(), role: Role::Moderator, change: false };
        let (m, o) = (help_text(&moderator), help_text(&Caller::Owner));
        assert!(m.contains("records strike NAME") && !m.contains("daily pin ID") && !m.contains("motd"), "{m}");
        assert!(o.contains("daily pin ID") && o.contains("motd [TEXT]") && o.ends_with("own console."), "{o}");
        assert_eq!(Word::of(" status "), Some(Word::Status));
        assert_eq!(Word::of("daily"), None);
    }

    fn account(name: &str, role: Role, generation: u64) -> Account {
        Account { name: name.into(), role, hash: String::new(), change: None, generation }
    }

    /// A key of the right form that says which it is.
    fn key(n: usize) -> String {
        format!("{KEY_PREFIX}{n:064x}")
    }

    #[test]
    fn keys_have_their_own_form() {
        let (a, b) = (new_key().unwrap(), new_key().unwrap());
        assert!(a.len() == 68 && key_form(&a) && is_session_key(&a), "{a}");
        assert_ne!(a, b);
        assert!(key_form(&key(7)));
        for bad in ["", "mhs_", &a[..67], &format!("{a}0"), &format!("{a} "), &a.to_uppercase(), &a.replace("mhs_", "mhx_"), &format!("mhs_{}", "g".repeat(64))] {
            assert!(!key_form(bad), "{bad}");
        }
        // whatever starts like one is never taken for an owner token
        assert!(is_session_key("mhs_anything") && !is_session_key("MHS_x") && !is_session_key("test-token-0123456789"));
    }

    #[test]
    fn compare_is_whole() {
        assert!(same(b"0123456789abcdef", b"0123456789abcdef"));
        assert!(!same(b"0123456789abcdef", b"0123456789abcdeg"));
        assert!(!same(b"0123456789abcdef", b"0123456789abcde"));
        assert!(!same(b"", b"x") && same(b"", b""));
    }

    #[test]
    fn a_session_lasts_twelve_hours_whatever_is_done_with_it() {
        let accounts = [account("alice", Role::Viewer, 3)];
        let mut s = Sessions::default();
        s.open(1000, &accounts[0], key(1));
        let who = Caller::Account { name: "alice".into(), role: Role::Viewer, change: false };
        assert_eq!(s.find(1000, &key(1), false, &accounts), Some(who.clone()));
        // used all day, also for requests that change something: still 12 hours from the sign-in
        for hour in 1..12 {
            assert_eq!(s.find(1000 + hour * 3_600_000, &key(1), true, &accounts), Some(who.clone()), "hour {hour}");
        }
        assert_eq!(s.find(1000 + SESSION_MS - 1, &key(1), true, &accounts), Some(who));
        assert_eq!(s.find(1000 + SESSION_MS, &key(1), true, &accounts), None);
        assert_eq!(s.len(), 0, "and it is forgotten");
        // a clock that runs backwards ends nothing
        s.open(5000, &accounts[0], key(2));
        assert!(s.find(10, &key(2), false, &accounts).is_some());
    }

    #[test]
    fn only_its_own_key_finds_a_session() {
        let accounts = [account("alice", Role::Admin, 1)];
        let mut s = Sessions::default();
        let k = new_key().unwrap();
        s.open(0, &accounts[0], k.clone());
        assert!(s.find(0, &k, false, &accounts).is_some());
        let mut near = k.clone().into_bytes();
        *near.last_mut().unwrap() = if k.ends_with('0') { b'1' } else { b'0' };
        for bad in ["", "mhs_", &k[..67], &format!("{k}0"), &k.to_uppercase(), &k[4..], &key(1), std::str::from_utf8(&near).unwrap()] {
            assert_eq!(s.find(0, bad, true, &accounts), None, "{bad}");
        }
        // signing out ends it, once
        assert!(s.close(&k) && !s.close(&k));
        assert_eq!(s.find(0, &k, false, &accounts), None);
    }

    #[test]
    fn the_role_is_read_at_every_request_and_the_generation_binds() {
        let mut s = Sessions::default();
        s.open(0, &account("Alice", Role::Viewer, 5), key(1));
        let role = |s: &mut Sessions, accounts: &[Account]| s.find(1, &key(1), false, accounts).map(|c| c.role_word());
        assert_eq!(role(&mut s, &[account("Alice", Role::Viewer, 5)]), Some("viewer"));
        // a new role counts from the next request, in both directions
        assert_eq!(role(&mut s, &[account("Alice", Role::Admin, 5)]), Some("admin"));
        assert_eq!(role(&mut s, &[account("bob", Role::Admin, 9), account("Alice", Role::Viewer, 5)]), Some("viewer"));
        // a start password that must be changed shows
        let mut flagged = account("Alice", Role::Viewer, 5);
        flagged.change = Some(1_795_000_000);
        assert_eq!(s.find(1, &key(1), false, &[flagged]), Some(Caller::Account { name: "Alice".into(), role: Role::Viewer, change: true }));
        // a new password (a new generation) ends the sign-in, and it does not come back with the old number
        assert_eq!(role(&mut s, &[account("Alice", Role::Admin, 6)]), None);
        assert_eq!(role(&mut s, &[account("Alice", Role::Viewer, 5)]), None);
        // an account that is gone, or one of the same name made again
        s.open(0, &account("Alice", Role::Viewer, 5), key(1));
        assert_eq!(role(&mut s, &[account("bob", Role::Admin, 5)]), None);
        s.open(0, &account("Alice", Role::Viewer, 5), key(1));
        assert_eq!(role(&mut s, &[account("alice", Role::Admin, 7)]), None);
        assert_eq!(s.len(), 0);
        // a list that does not know another account's sign-in yet (it is a moment old) ends nothing of it
        s.open(0, &account("bob", Role::Viewer, 8), key(2));
        s.open(0, &account("Alice", Role::Viewer, 9), key(3));
        assert_eq!(s.find(1, &key(2), false, &[account("bob", Role::Viewer, 8)]).map(|c| c.name().to_owned()), Some("bob".into()));
        assert_eq!(role(&mut s, &[account("bob", Role::Viewer, 8), account("Alice", Role::Viewer, 9)]), None, "key 1 is long over");
        assert!(s.find(1, &key(3), false, &[account("bob", Role::Viewer, 8), account("Alice", Role::Viewer, 9)]).is_some());
    }

    #[test]
    fn the_idlest_session_makes_room() {
        let alice = account("alice", Role::Moderator, 1);
        let accounts = [alice.clone()];
        let mut s = Sessions::default();
        for n in 0..PER_ACCOUNT {
            s.open(n as u64, &alice, key(n));
        }
        // the first did something, the second only polled
        assert!(s.find(100, &key(0), true, &accounts).is_some());
        assert!(s.find(200, &key(1), false, &accounts).is_some());
        s.open(300, &alice, key(100));
        assert_eq!(s.len(), PER_ACCOUNT);
        assert!(s.find(300, &key(1), false, &accounts).is_none(), "a poll keeps no place");
        assert!(s.find(300, &key(0), false, &accounts).is_some() && s.find(300, &key(100), false, &accounts).is_some());
        // and of all accounts together, no more than the cap
        let many: Vec<Account> = (0..40).map(|n| account(&format!("u{n}"), Role::Viewer, 10 + n)).collect();
        let mut s = Sessions::default();
        for (i, a) in many.iter().enumerate() {
            for n in 0..PER_ACCOUNT + 2 {
                s.open((i * 100 + n) as u64, a, key(i * 100 + n));
            }
        }
        assert_eq!(s.len(), MAX_SESSIONS);
        assert!(s.find(9000, &key(0), false, &many).is_none(), "the oldest went");
        assert!(s.find(9000, &key(3909), false, &many).is_some(), "the newest is there");
        for a in &many {
            assert!(s.list.iter().filter(|x| a.is(&x.name)).count() <= PER_ACCOUNT);
        }
    }

    #[test]
    fn account_commands_are_read_strictly() {
        assert_eq!(UserCmd::parse(" add  vera VIEWER "), Ok(UserCmd::Add("vera".into(), Role::Viewer)));
        assert_eq!(UserCmd::parse("role Mona admin"), Ok(UserCmd::SetRole("Mona".into(), Role::Admin)));
        assert_eq!(UserCmd::parse("reset vera"), Ok(UserCmd::Reset("vera".into())));
        assert_eq!(UserCmd::parse("del vera"), Ok(UserCmd::Del("vera".into())));
        for bad in ["", "add vera", "add vera viewer extra", "ADD vera viewer", "reset", "del a b", "drop vera", "role vera"] {
            assert!(UserCmd::parse(bad).unwrap_err().starts_with("not a command"), "{bad:?}");
        }
        assert!(UserCmd::parse("add vera boss").unwrap_err().contains("viewer, moderator or admin"));
        assert!(UserCmd::parse("add owner viewer").unwrap_err().contains("owner token"));
        assert!(UserCmd::parse("del <b>").unwrap_err().starts_with("the name: "));
        let c = UserCmd::parse("reset vera").unwrap();
        assert_eq!(c.verb(), "reset");
    }

    #[test]
    fn accounts_are_managed_from_above() {
        let list = [account("adam", Role::Admin, 1), account("ada", Role::Admin, 2), account("mona", Role::Moderator, 3), account("vera", Role::Viewer, 4)];
        let who = |name: &str, role: Role| Caller::Account { name: name.into(), role, change: false };
        let adam = who("adam", Role::Admin);
        // an admin: viewers and moderators, made, changed, removed
        assert_eq!(may_edit(&adam, &list, "newbie", &[Role::Viewer]), Ok(()));
        assert_eq!(may_edit(&adam, &list, "vera", &[Role::Viewer, Role::Moderator]), Ok(()));
        assert_eq!(may_edit(&adam, &list, "mona", &[Role::Moderator]), Ok(()));
        // not an admin account, not a role of admin, not its own
        assert!(may_edit(&adam, &list, "newbie", &[Role::Admin]).unwrap_err().contains("owner token"));
        assert!(may_edit(&adam, &list, "ada", &[Role::Admin]).is_err());
        assert!(may_edit(&adam, &list, "vera", &[Role::Viewer, Role::Admin]).is_err());
        assert!(may_edit(&adam, &list, "ADAM", &[Role::Viewer]).unwrap_err().contains("own account"));
        // the role is read from the list: an admin made a moderator a moment ago manages nothing
        assert!(may_edit(&adam, &[account("adam", Role::Moderator, 1)], "vera", &[Role::Viewer]).unwrap_err().contains("moderator may not"));
        assert!(may_edit(&adam, &list[1..], "vera", &[Role::Viewer]).unwrap_err().contains("gone"));
        // a moderator and a viewer manage nothing, not even those below
        assert!(may_edit(&who("mona", Role::Moderator), &list, "vera", &[Role::Viewer]).is_err());
        assert!(may_edit(&who("vera", Role::Viewer), &list, "newbie", &[Role::Viewer]).is_err());
        // the owner token: everything, admins too
        assert_eq!(may_edit(&Caller::Owner, &list, "ada", &[Role::Admin]), Ok(()));
    }

    #[test]
    fn stale_sign_ins_end_and_the_count_is_of_the_live_ones() {
        let mut s = Sessions::default();
        let (v4, v5, m) = (account("vera", Role::Viewer, 4), account("vera", Role::Viewer, 5), account("mona", Role::Moderator, 6));
        s.open(0, &v4, key(1));
        s.open(0, &v4, key(2));
        s.open(0, &m, key(3));
        assert_eq!((s.count(0, &v4), s.count(0, &v5), s.count(0, &m)), (2, 0, 1));
        assert_eq!(s.count(SESSION_MS, &v4), 0, "past their time");
        // a new password: the old ones go, mona's stay
        s.end_stale("VERA", &[v5.clone(), m.clone()]);
        assert_eq!(s.len(), 1);
        s.open(0, &v5, key(4));
        s.end_stale("vera", &[v5.clone(), m.clone()]);
        assert_eq!((s.count(0, &v5), s.count(0, &m)), (1, 1), "the new password's sign-in stays");
        // the account is gone: all of them
        s.end_stale("vera", std::slice::from_ref(&m));
        assert_eq!((s.len(), s.count(0, &m)), (1, 1));
    }

    #[test]
    fn every_command_has_its_role() {
        let ip = "192.0.2.7".parse().unwrap();
        let moderator = [Admin::Kick(3), Admin::CloseSession(2), Admin::Ban(ip), Admin::Unban(ip), Admin::Say("hi".into())];
        let viewer = Caller::Account { name: "v".into(), role: Role::Viewer, change: false };
        let mods = Caller::Account { name: "m".into(), role: Role::Moderator, change: false };
        let admin = Caller::Account { name: "a".into(), role: Role::Admin, change: false };
        for cmd in &moderator {
            assert_eq!(need(cmd), Role::Moderator, "{cmd:?}");
            assert!(!viewer.may(need(cmd)) && mods.may(need(cmd)) && admin.may(need(cmd)) && Caller::Owner.may(need(cmd)));
        }
        let motd = Admin::SetMotd("x".into());
        assert_eq!(need(&motd), Role::Admin);
        assert!(!viewer.may(need(&motd)) && !mods.may(need(&motd)) && admin.may(need(&motd)) && Caller::Owner.may(need(&motd)));
        // a viewer may send none of them
        assert!(viewer.may(Role::Viewer) && !viewer.may(Role::Moderator));
        assert_eq!((Caller::Owner.label(), mods.label(), Caller::Owner.name(), admin.role_word()), ("owner".into(), "m (moderator)".into(), "owner", "admin"));
    }

    #[test]
    fn a_command_is_logged_as_the_server_understood_it() {
        assert_eq!(describe(&Admin::parse("  kick   3 ").unwrap()), "kick 3");
        assert_eq!(describe(&Admin::parse("close 2").unwrap()), "close 2");
        assert_eq!(describe(&Admin::parse("ban 192.0.2.7").unwrap()), "ban 192.0.2.7");
        assert_eq!(describe(&Admin::parse("unban ::ffff:192.0.2.7").unwrap()), "unban ::ffff:192.0.2.7");
        // never the text somebody sent
        assert_eq!(describe(&Admin::parse("say hunter2 \"quoted\"").unwrap()), "say");
        assert_eq!(describe(&Admin::parse("motd <b>").unwrap()), "motd");
        // #578: the weekly challenge's; a name is cleaned of control characters and cut to a player name's length
        assert_eq!(describe(&Admin::parse("daily").unwrap()), "daily");
        assert_eq!(describe(&Admin::parse("daily strike  Ann\u{7}Lee").unwrap()), "daily strike AnnLee");
        assert_eq!(describe(&Admin::parse("daily release Zbigniew Wodecki III").unwrap()), "name release Zbigniew Wodeck");
        assert_eq!(describe(&Admin::parse("daily pin 12").unwrap()), "daily pin 12");
        assert_eq!(describe(&Admin::parse("daily reroll").unwrap()), "daily reroll");
        assert_eq!((describe(&Admin::parse("daily unpin").unwrap()), need(&Admin::DailyUnpin)), ("daily unpin".to_owned(), Role::Admin));
        for bad in ["daily strike", "daily replay", "daily pin x", "daily reroll now", "daily unpin 3", "daily what"] {
            assert!(Admin::parse(bad).is_err(), "{bad}");
        }
        assert_eq!((need(&Admin::Daily), need(&Admin::DailyStrike("A".into())), need(&Admin::DailyReroll), need(&Admin::DailyPin(1)), need(&Admin::DailyRelease("A".into()))), (Role::Moderator, Role::Moderator, Role::Admin, Role::Admin, Role::Admin));
        assert_eq!((need(&Admin::DailyReplay("A".into())), describe(&Admin::parse("daily replay Ann").unwrap())), (Role::Moderator, "daily replay Ann".to_owned()));
    }
}
