//! The one-time code that proves access to the machine a server runs on: it makes a key the owner, or lets a browser in.

use crate::crypto::{self, Hash};
use crate::limit::Bucket;

/// Without 0, 1, l and o, which look like others.
const LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
const LENGTH: usize = 12;
/// All callers together: guessing 60 bits stays hopeless, a typing mistake costs nothing.
const TRIES: (f64, f64) = (0.2, 10.0);
/// Life of a code somebody asked for; the one of the first start lasts until it is used.
pub const LIFE_US: u64 = 600_000_000;

#[derive(Debug)]
pub struct Pairing {
    /// Hash of the code and when it ends.
    open: Option<(Hash, Option<u64>)>,
    tries: Bucket,
}

impl Pairing {
    pub fn new(now_us: u64) -> Pairing {
        Pairing { open: None, tries: Bucket::full(TRIES.1, now_us) }
    }

    /// A new code, as three groups; an older one is void.
    pub fn issue(&mut self, ends_us: Option<u64>) -> String {
        let letters: Vec<u8> = crypto::random::<LENGTH>().iter().map(|b| LETTERS[usize::from(b % 32)]).collect();
        self.open = Some((crypto::sha256(&letters), ends_us));
        letters.chunks(4).map(|c| String::from_utf8_lossy(c)).collect::<Vec<_>>().join("-")
    }

    pub fn is_open(&self, now_us: u64) -> bool {
        self.open.is_some_and(|(_, ends)| ends.is_none_or(|e| now_us < e))
    }

    /// `true` once for the right code. Spaces, dashes and capitals do not matter.
    pub fn check(&mut self, code: &str, now_us: u64) -> bool {
        if !self.tries.take(TRIES.0, TRIES.1, now_us) || code.len() > 64 {
            return false;
        }
        let plain: Vec<u8> = code.bytes().filter(u8::is_ascii_alphanumeric).map(|b| b.to_ascii_lowercase()).collect();
        let Some((hash, ends)) = self.open else { return false };
        // Hashes are compared, so the time taken says nothing about the code.
        let right = crypto::same(&crypto::sha256(&plain), &hash) && ends.is_none_or(|e| now_us < e);
        if right {
            self.open = None;
        }
        right
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_works_once_however_it_is_typed() {
        let mut p = Pairing::new(0);
        assert!(!p.check("", 0) && !p.is_open(0));
        let code = p.issue(None);
        assert_eq!(code.len(), 14);
        assert!(!p.check("aaaa-aaaa-aaaa", 0));
        assert!(p.check(&format!(" {} ", code.replace('-', "").to_uppercase()), 0));
        assert!(!p.check(&code, 0));
    }

    #[test]
    fn guessing_is_slow_and_codes_end() {
        let mut p = Pairing::new(0);
        let code = p.issue(Some(LIFE_US));
        (0..10).for_each(|_| assert!(!p.check("wrong", 0)));
        assert!(!p.check(&code, 0), "no more tries");
        assert!(!p.check(&code, LIFE_US), "too late");
        let code = p.issue(Some(3 * LIFE_US));
        assert!(p.check(&code, 2 * LIFE_US));
    }
}
