//! The own key as one line of text to copy to another computer. It says that it is secret: the public key in an
//! invitation is made of the same letters.

use crate::secure::{Identity, LETTERS};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const MARK: &str = "opentmf-secret-";
/// The key and the first bytes of its SHA-256; together they fill whole letters of 5 bits.
const BYTES: usize = 35;
const TEXT: usize = BYTES * 8 / 5;

fn with_sum(secret: &[u8; 32]) -> Zeroizing<[u8; BYTES]> {
    let mut all = Zeroizing::new([0u8; BYTES]);
    all[..32].copy_from_slice(secret);
    all[32..].copy_from_slice(&Sha256::digest(secret)[..BYTES - 32]);
    all
}

pub fn of(me: &Identity) -> Zeroizing<String> {
    let all = with_sum(me.secret());
    let bit = |i: usize| usize::from(all[i / 8] >> (7 - i % 8) & 1);
    let mut text = Zeroizing::new(String::with_capacity(MARK.len() + TEXT));
    text.push_str(MARK);
    text.extend((0..TEXT).map(|c| LETTERS[(0..5).fold(0, |n, b| n << 1 | bit(c * 5 + b))] as char));
    text
}

/// `None`: not such a text, or a letter of it is wrong. Spaces and line breaks do not matter.
pub fn parse(text: &str) -> Option<Identity> {
    let text = Zeroizing::new(text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase());
    let letters = text.strip_prefix(MARK).filter(|t| t.len() == TEXT)?;
    let mut all = Zeroizing::new([0u8; BYTES]);
    for (c, letter) in letters.bytes().enumerate() {
        let n = LETTERS.iter().position(|l| *l == letter)?;
        for b in 0..5 {
            let i = c * 5 + b;
            all[i / 8] |= ((n >> (4 - b) & 1) as u8) << (7 - i % 8);
        }
    }
    let mut secret = Zeroizing::new([0u8; 32]);
    secret.copy_from_slice(&all[..32]);
    (*with_sum(&secret) == *all).then(|| Identity::from_secret(secret))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copied_key_is_the_same_key() {
        for me in [Identity::new(), Identity::from_secret(Zeroizing::new([0; 32])), Identity::from_secret(Zeroizing::new([0xff; 32]))] {
            let text = of(&me);
            assert_eq!(text.len(), MARK.len() + TEXT);
            assert_eq!(parse(&text).unwrap().secret(), me.secret());
            assert_eq!(parse(&format!(" {}\r\n{} ", &text[..30], text[30..].to_uppercase())).unwrap().id(), me.id());
        }
    }

    #[test]
    fn a_wrong_letter_or_another_text_is_no_key() {
        let me = Identity::new();
        let text = of(&me);
        for i in MARK.len()..text.len() {
            let other = if text.as_bytes()[i] == b'a' { "b" } else { "a" };
            assert!(parse(&format!("{}{other}{}", &text[..i], &text[i + 1..])).is_none(), "{i}");
        }
        for t in ["", MARK, &text[1..], &text[..text.len() - 1], &format!("{}a", *text), &me.id().text()] {
            assert!(parse(t).is_none());
        }
    }
}
