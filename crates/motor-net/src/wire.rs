//! Bytes on the wire (#7, our design): little-endian reading with bounds checks, writing, length-capped strings and
//! a small random number generator. Nothing here panics on any input.

use std::hash::{BuildHasher, RandomState};

/// A datagram or message that is truncated, malformed or out of range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bad;

pub type Res<T> = Result<T, Bad>;

/// Reads fields off a byte slice; every read checks what is left.
pub struct Reader<'a> {
    b: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(b: &'a [u8]) -> Reader<'a> {
        Reader { b }
    }

    pub fn left(&self) -> usize {
        self.b.len()
    }

    pub fn bytes(&mut self, n: usize) -> Res<&'a [u8]> {
        if n > self.b.len() {
            return Err(Bad);
        }
        let (head, tail) = self.b.split_at(n);
        self.b = tail;
        Ok(head)
    }

    /// Everything that is left.
    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.b)
    }

    pub fn array<const N: usize>(&mut self) -> Res<[u8; N]> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.bytes(N)?);
        Ok(a)
    }

    pub fn u8(&mut self) -> Res<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn bool(&mut self) -> Res<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Bad),
        }
    }

    pub fn u16(&mut self) -> Res<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub fn u32(&mut self) -> Res<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn u64(&mut self) -> Res<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// A string of at most `max_chars` characters: a u16 byte length, valid UTF-8, no control characters.
    pub fn str(&mut self, max_chars: usize) -> Res<String> {
        let n = usize::from(self.u16()?);
        if n > max_chars * 4 {
            return Err(Bad);
        }
        let s = std::str::from_utf8(self.bytes(n)?).map_err(|_| Bad)?;
        if s.chars().count() > max_chars || s.chars().any(char::is_control) {
            return Err(Bad);
        }
        Ok(s.to_owned())
    }

    /// The message ends here: trailing bytes are an error.
    pub fn end(&self) -> Res<()> {
        if self.b.is_empty() {
            Ok(())
        } else {
            Err(Bad)
        }
    }
}

/// Appends fields to a byte vector.
#[derive(Default)]
pub struct Writer {
    pub buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Writer {
        Writer::default()
    }

    pub fn bytes(&mut self, b: &[u8]) -> &mut Writer {
        self.buf.extend_from_slice(b);
        self
    }

    pub fn u8(&mut self, v: u8) -> &mut Writer {
        self.buf.push(v);
        self
    }

    pub fn bool(&mut self, v: bool) -> &mut Writer {
        self.u8(u8::from(v))
    }

    pub fn u16(&mut self, v: u16) -> &mut Writer {
        self.bytes(&v.to_le_bytes())
    }

    pub fn u32(&mut self, v: u32) -> &mut Writer {
        self.bytes(&v.to_le_bytes())
    }

    pub fn u64(&mut self, v: u64) -> &mut Writer {
        self.bytes(&v.to_le_bytes())
    }

    /// `clean(s, max_chars)` first, so what is written always reads back.
    pub fn str(&mut self, s: &str, max_chars: usize) -> &mut Writer {
        let s = clean(s, max_chars);
        self.u16(s.len() as u16);
        self.bytes(s.as_bytes())
    }
}

/// Text as the protocol carries it: no control characters, trimmed, at most `max_chars` characters.
pub fn clean(s: &str, max_chars: usize) -> String {
    let t: String = s.chars().filter(|c| !c.is_control()).collect();
    t.trim().chars().take(max_chars).collect::<String>().trim_end().to_owned()
}

/// xorshift64*: salts, the grid shuffle and the link simulator. Not for secrets (the cookie key is std's `RandomState`).
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        // splitmix64, so that small or zero seeds give a good, non-zero state
        let mut z = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        Rng((z ^ (z >> 31)) | 1)
    }

    /// Seeded from the operating system, through the random keys std gives every `RandomState`.
    pub fn from_os() -> Rng {
        Rng::new(RandomState::new().hash_one(0x4d48u16))
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in 0..n (0 for n = 0).
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            0
        } else {
            (self.unit() * n as f64) as u64
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_was_written_and_stops_at_the_end() {
        let mut w = Writer::new();
        w.u8(7).bool(true).u16(0xbeef).u32(0xdead_beef).u64(u64::MAX - 1).str("  Zażółć\u{7} gęślą  ", 15);
        let mut r = Reader::new(&w.buf);
        assert_eq!(r.u8(), Ok(7));
        assert_eq!(r.bool(), Ok(true));
        assert_eq!(r.u16(), Ok(0xbeef));
        assert_eq!(r.u32(), Ok(0xdead_beef));
        assert_eq!(r.u64(), Ok(u64::MAX - 1));
        assert_eq!(r.str(15).as_deref(), Ok("Zażółć gęślą"));
        assert_eq!(r.end(), Ok(()));
        assert_eq!(r.u8(), Err(Bad));
    }

    #[test]
    fn strings_are_capped_and_checked() {
        let mut w = Writer::new();
        w.str("abcdefghij", 4);
        assert_eq!(Reader::new(&w.buf).str(4).as_deref(), Ok("abcd"));
        assert_eq!(Reader::new(&w.buf).str(3), Err(Bad));
        // a control character, invalid UTF-8, a length past the end, a bool that is neither 0 nor 1
        assert_eq!(Reader::new(&[2, 0, b'a', 10]).str(8), Err(Bad));
        assert_eq!(Reader::new(&[2, 0, 0xff, 0xfe]).str(8), Err(Bad));
        assert_eq!(Reader::new(&[9, 0, b'a']).str(8), Err(Bad));
        assert_eq!(Reader::new(&[2]).bool(), Err(Bad));
        assert_eq!(clean(" \t a b \n", 3), "a b");
        assert_eq!(clean("ab  cd", 3), "ab");
    }

    #[test]
    fn rng_is_repeatable_and_in_range() {
        let (mut a, mut b) = (Rng::new(0), Rng::new(0));
        let mut sum = 0.0;
        for _ in 0..10_000 {
            let u = a.unit();
            assert_eq!(u, b.unit());
            assert!((0.0..1.0).contains(&u));
            assert!(a.below(7) < 7);
            b.below(7);
            sum += u;
        }
        assert!((sum / 10_000.0 - 0.5).abs() < 0.02);
        assert_ne!(Rng::from_os().next_u64(), Rng::from_os().next_u64());
    }
}
