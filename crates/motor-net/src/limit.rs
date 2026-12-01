//! Rate limits for a server on a public address (#7 phase 6, our design): token buckets.
//!
//! A `Bucket` holds up to `Rate::burst` tokens and gains `Rate::per_s` a second; every datagram or message takes
//! one, and what finds the bucket empty is dropped. A burst passes, a steady stream above the rate does not.
//!
//! - A connection has its own buckets (`Limits::conn` for datagrams, `msgs` / `chat` / `joins` / `lists` for
//!   messages), so one player flooding costs the others nothing.
//! - An address without a connection (a Connect, the first Data, a Rebind, noise) is counted in `AddrLimits`, by
//!   IPv4 address or IPv6 /64. The table is bounded: a flood of forged sender addresses fills it and then shares
//!   one bucket, which slows new connections for as long as it lasts but touches no connection that exists.
//! - The web interface (#414, #566) counts wrong tokens and wrong passwords the same way, by address (`web_key`:
//!   an IPv6 /56, #568) and, in `NameLimits`, by the name that was tried. Both tables are a `KeyLimits`.
//! - `Known` (#568) remembers where an account or the owner token was right before: from there an emptied name
//!   bucket or the shared bucket of a full table no longer keeps the right password or token out.
//!
//! The numbers are `ServerConfig::limits`; a game sends 30 car states and a few other datagrams a second.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;
use std::net::{IpAddr, Ipv6Addr};

/// Tokens per second and the most that can be saved up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rate {
    pub per_s: f32,
    pub burst: f32,
}

impl Rate {
    pub const fn new(per_s: f32, burst: f32) -> Rate {
        Rate { per_s, burst }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    /// datagrams of one connection
    pub conn: Rate,
    /// datagrams from one address that has no connection
    pub addr: Rate,
    /// reliable messages of one connection
    pub msgs: Rate,
    pub chat: Rate,
    /// `CreateSession` and `JoinSession` (also what limits password guessing)
    pub joins: Rate,
    pub lists: Rate,
    /// connections from one address: a full room behind one router
    pub max_per_addr: usize,
    /// a connection that stays above `conn` for this long is closed (`Reason::TooFast`)
    pub flood_ms: u64,
    /// #621: status queries answered to one address, and to everybody together (an answer is never longer than its
    /// query, the pair of `lan::PER_ADDR` / `IN_ALL`)
    pub query: Rate,
    pub query_all: Rate,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { conn: Rate::new(200.0, 400.0), addr: Rate::new(20.0, 40.0), msgs: Rate::new(30.0, 60.0), chat: Rate::new(1.0, 5.0), joins: Rate::new(0.5, 4.0), lists: Rate::new(4.0, 8.0), max_per_addr: 8, flood_ms: 5000, query: Rate::new(4.0, 12.0), query_all: Rate::new(200.0, 400.0) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bucket {
    tokens: f32,
    at_ms: u64,
}

impl Bucket {
    pub fn full(rate: Rate, now_ms: u64) -> Bucket {
        Bucket { tokens: rate.burst, at_ms: now_ms }
    }

    fn level(&self, now_ms: u64, rate: Rate) -> f32 {
        (self.tokens + now_ms.saturating_sub(self.at_ms) as f32 * rate.per_s / 1000.0).min(rate.burst)
    }

    /// Take a token, if there is one.
    pub fn take(&mut self, now_ms: u64, rate: Rate) -> bool {
        self.tokens = self.level(now_ms, rate);
        self.at_ms = self.at_ms.max(now_ms);
        if self.tokens < 1.0 {
            return false;
        }
        self.tokens -= 1.0;
        true
    }
}

/// The address a limit or a ban is about: an IPv4 address (also when it comes IPv4-mapped, as on a server bound
/// to `::`), or the /64 of an IPv6 one (a home line has a whole /64 to send from).
pub fn addr_key(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !u128::from(u64::MAX))),
        },
        v4 => v4,
    }
}

/// The address a limit of the web interface is about (#568): an IPv4 address as in `addr_key`, or the /56 of an
/// IPv6 one, what a home line is given: a /64 each would let one home send from 256 addresses.
pub fn web_key(ip: IpAddr) -> IpAddr {
    match addr_key(ip) {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !((1u128 << 72) - 1))),
        v4 => v4,
    }
}

/// Addresses kept at once.
pub const ADDR_TABLE: usize = 4096;
/// Names kept at once (`NameLimits`).
pub const NAME_TABLE: usize = 1024;
const SWEEP_MS: u64 = 1000;
/// The bucket all keys beyond the table share holds this many times one key's rate.
const SHARED: f32 = 10.0;

/// Buckets by key in a bounded table: what `AddrLimits` (addresses) and `NameLimits` (names) are made of. A flood of
/// keys fills the table and then shares one bucket. One table is always asked with one rate.
#[derive(Debug)]
pub struct KeyLimits<K> {
    table: HashMap<K, Bucket>,
    shared: Option<Bucket>,
    swept_ms: u64,
    cap: usize,
}

impl<K: Hash + Eq> KeyLimits<K> {
    /// A table of at most `cap` keys.
    pub fn new(cap: usize) -> KeyLimits<K> {
        KeyLimits { table: HashMap::new(), shared: None, swept_ms: 0, cap }
    }

    pub fn len(&self) -> usize {
        self.table.len()
    }

    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }

    /// Would `take` pass for `key` now? Takes nothing.
    pub fn would_take<Q>(&self, now_ms: u64, key: &Q, rate: Rate) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        match self.table.get(key) {
            Some(b) => b.level(now_ms, rate) >= 1.0,
            None if self.table.len() < self.cap => true,
            None => {
                let all = Rate::new(rate.per_s * SHARED, rate.burst * SHARED);
                self.shared.as_ref().is_none_or(|b| b.level(now_ms, all) >= 1.0)
            }
        }
    }

    /// Would `key`'s own bucket give a token now? The shared bucket of a full table is not asked: a key without a
    /// bucket may (`Known` places, #568).
    pub fn would_take_own<Q>(&self, now_ms: u64, key: &Q, rate: Rate) -> bool
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.table.get(key).is_none_or(|b| b.level(now_ms, rate) >= 1.0)
    }

    /// Take a token of `key`'s bucket, if there is one.
    pub fn take(&mut self, now_ms: u64, key: K, rate: Rate) -> bool {
        if now_ms.saturating_sub(self.swept_ms) >= SWEEP_MS {
            // a bucket that is full again says nothing a new one would not
            self.table.retain(|_, b| b.level(now_ms, rate) < rate.burst);
            self.swept_ms = now_ms;
        }
        if let Some(b) = self.table.get_mut(&key) {
            return b.take(now_ms, rate);
        }
        if self.table.len() < self.cap {
            return self.table.entry(key).or_insert(Bucket::full(rate, now_ms)).take(now_ms, rate);
        }
        let all = Rate::new(rate.per_s * SHARED, rate.burst * SHARED);
        self.shared.get_or_insert(Bucket::full(all, now_ms)).take(now_ms, all)
    }
}

/// The buckets of the addresses without a connection, by `addr_key`, or by `web_key` (`AddrLimits::web`).
#[derive(Debug)]
pub struct AddrLimits(KeyLimits<IpAddr>, fn(IpAddr) -> IpAddr);

impl Default for AddrLimits {
    fn default() -> AddrLimits {
        AddrLimits(KeyLimits::new(ADDR_TABLE), addr_key)
    }
}

impl AddrLimits {
    /// A table of the web interface: by `web_key`.
    pub fn web() -> AddrLimits {
        AddrLimits(KeyLimits::new(ADDR_TABLE), web_key)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Would `take` pass for `ip` now? Takes nothing (the web interface's token check, #414).
    pub fn would_take(&self, now_ms: u64, ip: IpAddr, rate: Rate) -> bool {
        self.0.would_take(now_ms, &(self.1)(ip), rate)
    }

    /// Would `ip`'s own bucket give a token now, whatever the shared one says (`KeyLimits::would_take_own`)?
    pub fn would_take_own(&self, now_ms: u64, ip: IpAddr, rate: Rate) -> bool {
        self.0.would_take_own(now_ms, &(self.1)(ip), rate)
    }

    /// May a datagram from `ip` be looked at?
    pub fn take(&mut self, now_ms: u64, ip: IpAddr, rate: Rate) -> bool {
        self.0.take(now_ms, (self.1)(ip), rate)
    }
}

/// Buckets by name, without case (the web interface's sign-in names and accounts, #566).
#[derive(Debug)]
pub struct NameLimits(KeyLimits<String>);

impl Default for NameLimits {
    fn default() -> NameLimits {
        NameLimits(KeyLimits::new(NAME_TABLE))
    }
}

impl NameLimits {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Would `take` pass for `name` now? Takes nothing.
    pub fn would_take(&self, now_ms: u64, name: &str, rate: Rate) -> bool {
        self.0.would_take(now_ms, name.to_ascii_lowercase().as_str(), rate)
    }

    pub fn take(&mut self, now_ms: u64, name: &str, rate: Rate) -> bool {
        self.0.take(now_ms, name.to_ascii_lowercase(), rate)
    }
}

/// Places remembered at once (`Known`).
pub const KNOWN_TABLE: usize = 4096;
/// A place is remembered this long after its last good sign-in: 30 days.
pub const KNOWN_MS: u64 = 30 * 24 * 3600 * 1000;

/// Where an account (`Some(name)`, without case) or the owner token (`None`) was right before, by `web_key` (#568).
/// Only a right password or token adds a place, so a flood cannot fill it; when it is full the oldest goes.
#[derive(Debug, Default)]
pub struct Known {
    seen: HashMap<(IpAddr, Option<String>), u64>,
}

impl Known {
    fn key(ip: IpAddr, who: Option<&str>) -> (IpAddr, Option<String>) {
        (web_key(ip), who.map(str::to_ascii_lowercase))
    }

    pub fn len(&self) -> usize {
        self.seen.len()
    }

    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }

    /// `who` was right from `ip` at `now_ms`.
    pub fn remember(&mut self, now_ms: u64, ip: IpAddr, who: Option<&str>) {
        let key = Known::key(ip, who);
        if !self.seen.contains_key(&key) && self.seen.len() >= KNOWN_TABLE {
            self.seen.retain(|_, at| now_ms.saturating_sub(*at) < KNOWN_MS);
            if self.seen.len() >= KNOWN_TABLE {
                if let Some(oldest) = self.seen.iter().min_by_key(|(_, at)| **at).map(|(k, _)| k.clone()) {
                    self.seen.remove(&oldest);
                }
            }
        }
        self.seen.insert(key, now_ms);
    }

    /// Was `who` right from `ip` in the last `KNOWN_MS`?
    pub fn knows(&self, now_ms: u64, ip: IpAddr, who: Option<&str>) -> bool {
        self.seen.get(&Known::key(ip, who)).is_some_and(|at| now_ms.saturating_sub(*at) < KNOWN_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn a_bucket_passes_a_burst_and_then_its_rate() {
        let rate = Rate::new(10.0, 20.0);
        let mut b = Bucket::full(rate, 1000);
        assert_eq!((0..100).filter(|_| b.take(1000, rate)).count(), 20, "the burst");
        assert!(!b.take(1050, rate), "half a token is none");
        assert!(b.take(1100, rate) && !b.take(1100, rate));
        // ten seconds of asking a hundred times a second: the rate, no more
        let mut b = Bucket::full(rate, 0);
        let passed = (0..1000u64).filter(|i| b.take(i * 10, rate)).count();
        assert!((118..=121).contains(&passed), "{passed}");
        // a long rest fills it only to the burst, and time running backwards does no harm
        assert_eq!((0..100).filter(|_| b.take(1_000_000, rate)).count(), 20);
        assert!(!b.take(5, rate));
    }

    #[test]
    fn addresses_are_counted_one_by_one_in_a_bounded_table() {
        let rate = Rate::new(20.0, 40.0);
        let ip = |n: u32| IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n));
        let mut l = AddrLimits::default();
        assert_eq!((0..1000).filter(|_| l.take(0, ip(1), rate)).count(), 40);
        assert!(l.take(0, ip(2), rate), "another address has its own bucket");
        // a flood of addresses: the table stops growing and the rest share one bucket
        let passed = (0..100_000).filter(|n| l.take(10, ip(100 + n), rate)).count();
        assert_eq!(l.len(), ADDR_TABLE);
        assert_eq!(passed, ADDR_TABLE - 2 + 400, "one each while there was room, then the shared burst");
        assert!(!l.take(10, ip(1), rate), "the flooder of before is still known");
        // quiet addresses are forgotten, so the table is free again
        assert!(l.take(5000, ip(7_000_000), rate));
        assert_eq!(l.len(), 1);
    }

    #[test]
    fn the_key_is_the_ipv4_address_or_the_ipv6_prefix() {
        let v4: IpAddr = "203.0.113.9".parse().unwrap();
        assert_eq!(addr_key(v4), v4);
        assert_eq!(addr_key("::ffff:203.0.113.9".parse().unwrap()), v4);
        let (a, b, c): (IpAddr, IpAddr, IpAddr) = ("2001:db8:1:2:aaaa::1".parse().unwrap(), "2001:db8:1:2:bbbb::7".parse().unwrap(), "2001:db8:1:3::1".parse().unwrap());
        assert_eq!(addr_key(a), addr_key(b));
        assert_ne!(addr_key(a), addr_key(c));
        assert_eq!(addr_key(a), "2001:db8:1:2::".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn the_web_key_is_the_ipv4_address_or_the_ipv6_slash_56() {
        let v4: IpAddr = "203.0.113.9".parse().unwrap();
        assert_eq!((web_key(v4), web_key("::ffff:203.0.113.9".parse().unwrap())), (v4, v4));
        let home: IpAddr = "2001:db8:1:2ff:aaaa::1".parse().unwrap();
        assert_eq!(web_key(home), "2001:db8:1:200::".parse::<IpAddr>().unwrap());
        assert_eq!(web_key(home), web_key("2001:db8:1:200::7".parse().unwrap()), "one home, 256 /64s");
        assert_ne!(web_key(home), web_key("2001:db8:1:300::1".parse().unwrap()));
        // a web table counts the whole /56 as one address, the game's table each /64
        let rate = Rate::new(1.0, 2.0);
        let (mut web, mut game) = (AddrLimits::web(), AddrLimits::default());
        let addrs = (0..10u128).map(|n| IpAddr::V6(Ipv6Addr::from(0x2001_0db8_0001_0200_0000_0000_0000_0001u128 + (n << 64))));
        assert_eq!(addrs.clone().filter(|ip| web.take(0, *ip, rate)).count(), 2);
        assert_eq!(addrs.filter(|ip| game.take(0, *ip, rate)).count(), 10);
    }

    #[test]
    fn own_buckets_ignore_the_shared_one() {
        let rate = Rate::new(1.0 / 30.0, 5.0);
        let ip = |n: u32| IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n));
        let mut l = AddrLimits::web();
        assert_eq!((0..5).filter(|_| l.take(0, ip(1), rate)).count(), 5);
        // the table fills and the shared bucket is spent
        for n in 0..(ADDR_TABLE as u32 + 100) {
            l.take(10, ip(100 + n), rate);
        }
        let fresh = ip(9_000_000);
        assert!(!l.would_take(10, fresh, rate) && l.would_take_own(10, fresh, rate), "a key without a bucket");
        assert!(!l.would_take_own(10, ip(1), rate), "its own bucket is spent");
    }

    #[test]
    fn known_places_are_remembered_for_a_while_in_a_bounded_table() {
        let ip = |n: u32| IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + n));
        let mut k = Known::default();
        k.remember(1000, ip(1), Some("Vera"));
        k.remember(1000, ip(2), None);
        assert!(k.knows(1000, ip(1), Some("vERA")) && !k.knows(1000, ip(1), Some("mona")) && !k.knows(1000, ip(1), None));
        assert!(k.knows(1000, ip(2), None) && !k.knows(1000, ip(2), Some("vera")) && !k.knows(1000, ip(3), Some("vera")));
        assert!(k.knows(1000 + KNOWN_MS - 1, ip(1), Some("vera")) && !k.knows(1000 + KNOWN_MS, ip(1), Some("vera")));
        // full: the oldest goes, the newest stays
        for n in 0..KNOWN_TABLE as u32 {
            k.remember(2000 + u64::from(n), ip(100 + n), Some("x"));
        }
        assert_eq!(k.len(), KNOWN_TABLE);
        assert!(!k.knows(5000, ip(1), Some("vera")) && !k.knows(5000, ip(2), None) && k.knows(9000, ip(100 + KNOWN_TABLE as u32 - 1), Some("x")));
    }

    #[test]
    fn names_are_counted_without_case_in_a_bounded_table() {
        let rate = Rate::new(1.0 / 60.0, 10.0);
        let mut l = NameLimits::default();
        assert!(l.would_take(0, "Alice", rate) && l.is_empty(), "asking takes nothing");
        assert_eq!((0..50).filter(|i| l.take(0, ["Alice", "aLICE"][i % 2], rate)).count(), 10);
        assert!(!l.would_take(0, "ALICE", rate) && l.would_take(0, "bob", rate));
        // one more a minute
        assert!(!l.would_take(59_000, "alice", rate) && l.would_take(60_000, "alice", rate));
        // a flood of names: the table stops growing and the rest share one bucket
        let passed = (0..5000).filter(|n| l.take(10, &format!("n{n}"), rate)).count();
        assert_eq!(l.len(), NAME_TABLE);
        assert_eq!(passed, NAME_TABLE - 1 + 100);
        assert!(!l.would_take(10, "one-more-name", rate) && !l.would_take(10, "alice", rate));
    }
}
