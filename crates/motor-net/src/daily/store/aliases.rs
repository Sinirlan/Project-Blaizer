//! #865 phase 2: a name moved to a new player key. `aliases.txt` in `DailyDir` says which key hashes stand for an older
//! one (`Alias NEW OLD`: a player who lost `player.key` and got the name back through the admin's `name move`) and
//! which no longer count (`Revoked HASH`: the lost key, and every key that stood for it before). Everything the server
//! keeps of a player stays under the first hash (`players.txt`, the weeks, reputation, tapes, records), so no other
//! file is rewritten [design choice].
//!
//! The codes (`Codes`) are what the admin moves a name with: the first 8 hex digits of the hash of a key that was
//! refused a name, or that took over a name whose claim had lapsed. Kept in memory only, the newest `CODES_KEPT`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use super::{name_key, KeyHash, Write};

pub const ALIASES_FILE: &str = "aliases.txt";
/// Codes the server remembers (`Codes`).
pub const CODES_KEPT: usize = 32;

const ALIASES_HEADER: &str = "# motorhead-server name moves: Alias NEWHASH OLDHASH (the new player key stands for the old one), Revoked HASH (the key no longer counts).\n# The server writes this file at `name move`: edit it only while the server is stopped.\n";

/// Which key hashes stand for another, and which are revoked (`aliases.txt`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Aliases {
    alias: BTreeMap<KeyHash, KeyHash>,
    revoked: BTreeSet<KeyHash>,
}

impl Aliases {
    /// Who a key with hash `raw` is: no one when revoked, the old hash it stands for, else itself.
    pub fn resolve(&self, raw: KeyHash) -> Option<KeyHash> {
        if self.revoked.contains(&raw) {
            None
        } else {
            Some(self.alias.get(&raw).copied().unwrap_or(raw))
        }
    }

    /// Whether `hash` stands for another key's player.
    pub fn is_alias(&self, hash: &KeyHash) -> bool {
        self.alias.contains_key(hash)
    }

    pub fn is_empty(&self) -> bool {
        self.alias.is_empty() && self.revoked.is_empty()
    }

    /// Whether `hash` is in the file at all: a key that stands for another, one that others stand for, or a revoked one.
    pub fn knows(&self, hash: &KeyHash) -> bool {
        self.revoked.contains(hash) || self.alias.contains_key(hash) || self.alias.values().any(|o| o == hash)
    }

    /// `new` stands for `old` from now on; `old` itself and every key that stood for it before are revoked.
    pub fn redirect(&mut self, new: KeyHash, old: KeyHash) {
        let before: Vec<KeyHash> = self.alias.iter().filter(|(n, o)| **o == old && **n != new).map(|(n, _)| *n).collect();
        self.revoked.extend(before);
        self.revoked.insert(old);
        self.alias.insert(new, old);
    }

    pub fn render(&self) -> String {
        let mut text = String::from(ALIASES_HEADER);
        for (new, old) in &self.alias {
            text.push_str(&format!("Alias {new} {old}\n"));
        }
        for h in &self.revoked {
            text.push_str(&format!("Revoked {h}\n"));
        }
        text
    }

    pub fn write(&self) -> Write {
        Write { file: ALIASES_FILE.into(), text: self.render() }
    }

    /// The file's text. A line that is neither key, a bad hash, a key aliased twice or to itself, an alias to a key that
    /// is itself an alias (the server always points at the first hash), or a hash revoked twice is an error with its number.
    pub fn parse(text: &str) -> Result<Aliases, String> {
        let mut a = Aliases::default();
        let mut lines = Vec::new();
        for (i, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let at = |why: String| format!("line {}: {why}", i + 1);
            let words: Vec<&str> = line.split_whitespace().collect();
            let hash = |s: &str| KeyHash::parse(s).ok_or_else(|| at(format!("\"{s}\" is not a key hash (32 hex digits)")));
            match (words[0].to_ascii_lowercase().as_str(), &words[1..]) {
                ("alias", [new, old]) => {
                    let (new, old) = (hash(new)?, hash(old)?);
                    if new == old {
                        return Err(at(format!("{new} stands for itself")));
                    }
                    if a.alias.insert(new, old).is_some() {
                        return Err(at(format!("{new} is aliased twice")));
                    }
                    lines.push((i + 1, old));
                }
                ("revoked", [h]) => {
                    let h = hash(h)?;
                    if !a.revoked.insert(h) {
                        return Err(at(format!("{h} is revoked twice")));
                    }
                }
                ("alias", _) => return Err(at("not Alias NEWHASH OLDHASH".into())),
                ("revoked", _) => return Err(at("not Revoked HASH".into())),
                (key, _) => return Err(at(format!("unknown key \"{key}\"; the keys are Alias, Revoked"))),
            }
        }
        if let Some((n, old)) = lines.iter().find(|(_, old)| a.alias.contains_key(old)) {
            return Err(format!("line {n}: {old} is itself an alias: point at the hash it stands for"));
        }
        Ok(a)
    }
}

/// A key's code: the first 8 hex digits of its hash, `3F9A-C21B`.
pub fn code_of(hash: &KeyHash) -> String {
    let h = hash.to_string().to_ascii_uppercase();
    format!("{}-{}", &h[..4], &h[4..8])
}

/// A code as an admin types it, in either case, with or without the dash: `3F9A-C21B`; `None` if it is not one.
pub fn parse_code(s: &str) -> Option<String> {
    let digits: String = s.trim().chars().filter(|c| *c != '-').collect();
    (digits.len() == 8 && digits.bytes().all(|c| c.is_ascii_hexdigit())).then(|| {
        let d = digits.to_ascii_uppercase();
        format!("{}-{}", &d[..4], &d[4..])
    })
}

/// Why a code was kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeKind {
    /// the key was refused the name at connect (`NameTaken`)
    Refused,
    /// the key claimed the name after the claim of the player `from` had lapsed
    TookOver { from: KeyHash },
}

/// A code the admin may move a name with (`name codes`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    /// the name as the player came with it
    pub name: String,
    /// the hash of the key it is the code of (before `Aliases::resolve`)
    pub hash: KeyHash,
    pub kind: CodeKind,
    /// when, ms since 1970
    pub at_ms: u64,
}

impl Code {
    pub fn code(&self) -> String {
        code_of(&self.hash)
    }
}

/// The newest codes, oldest first; one per key and name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Codes(VecDeque<Code>);

impl Codes {
    pub fn note(&mut self, c: Code) {
        self.0.retain(|o| !(o.hash == c.hash && name_key(&o.name) == name_key(&c.name)));
        if self.0.len() >= CODES_KEPT {
            self.0.pop_front();
        }
        self.0.push_back(c);
    }

    pub fn iter(&self) -> impl Iterator<Item = &Code> {
        self.0.iter()
    }

    /// The codes `code` names for `name`.
    pub fn find(&self, name: &str, code: &str) -> Vec<&Code> {
        let want = name_key(name);
        self.0.iter().filter(|c| c.code() == code && name_key(&c.name) == want).collect()
    }

    /// Forget every code of key `hash`.
    pub fn forget(&mut self, hash: &KeyHash) {
        self.0.retain(|c| c.hash != *hash);
    }
}
