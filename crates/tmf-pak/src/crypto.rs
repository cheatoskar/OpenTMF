//! Nadeo Blowfish-CBC with page feedback.
//!
//! Port of `CClassicBufferCrypted` from ForeverValidator
//! (`src/format/archive/classic_buffer_crypted.cpp`, MIT) and the pack key derivation
//! (`src/format/pack/installed/plug_file_pack.cpp`).
//!
//! Differences from plain Blowfish-CBC:
//! - Blowfish works on little-endian words (FV byte-swaps every 32-bit word before and
//!   after `BF_ecb_encrypt`).
//! - A 64-bit feedback value is mixed into the IV every 256 plaintext bytes ("page"). The value
//!   is built from data the *reader* reports during the previous page (e.g. class IDs while
//!   parsing a GBX). Without feedback it is 0 and decryption is plain CBC.
//!   Because the value only enters the IV, wrong feedback corrupts exactly the first
//!   8-byte block of each page.

use blowfish::Blowfish;
use blowfish::cipher::generic_array::GenericArray;
use blowfish::cipher::{BlockDecrypt, KeyInit};
use md5::{Digest, Md5};

/// Bytes per feedback page.
pub const FEEDBACK_PAGE: usize = 0x100;
const BLOCK: usize = 8;

/// 128-bit key of a pak, in the form passed to Blowfish.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PakKey(pub [u8; 16]);

impl std::fmt::Debug for PakKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PakKey(..)")
    }
}

impl PakKey {
    /// Key derivation: MD5(`<keyString>NadeoPak`), read as four big-endian words
    /// and then passed to Blowfish as little-endian. In effect every 4-byte piece of the digest
    /// is reversed.
    pub fn from_key_string(key_string: &str) -> Self {
        let digest = md5_bytes(format!("{key_string}NadeoPak").as_bytes());
        let mut out = [0u8; 16];
        for w in 0..4 {
            for b in 0..4 {
                out[w * 4 + b] = digest[w * 4 + (3 - b)];
            }
        }
        PakKey(out)
    }
}

pub(crate) fn md5_bytes(data: &[u8]) -> [u8; 16] {
    let mut h = Md5::new();
    h.update(data);
    h.finalize().into()
}

/// HMAC-MD5 (RFC 2104), for the signature of packlist.dat.
pub(crate) fn hmac_md5(key: &[u8], msg: &[u8]) -> [u8; 16] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..16].copy_from_slice(&md5_bytes(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Md5::new();
    inner.update(k.map(|b| b ^ 0x36));
    inner.update(msg);
    let inner: [u8; 16] = inner.finalize().into();
    let mut outer = Md5::new();
    outer.update(k.map(|b| b ^ 0x5c));
    outer.update(inner);
    outer.finalize().into()
}

/// Mixes bytes into the feedback state.
pub fn mix_feedback(state: &mut (u32, u32), bytes: &[u8]) {
    for &b in bytes {
        let (low, high) = *state;
        let mixed = u32::from(b) | 0xaa;
        *state = (
            mixed ^ (low << 13) ^ (high >> 19),
            (low >> 19) | (high << 13),
        );
    }
}

/// Reading Blowfish-CBC stream over a memory region.
///
/// `bytes[ciphertext_offset - 8 .. ciphertext_offset]` is the IV, the ciphertext follows.
pub struct CbcReader<'a> {
    src: &'a [u8],
    pos: usize,
    cipher: Blowfish,
    iv: [u8; BLOCK],
    plain: [u8; BLOCK],
    plain_off: usize,
    page_off: usize,
    logical: usize,
    actual_size: usize,
    feedback: (u32, u32),
}

impl<'a> CbcReader<'a> {
    pub fn new(src: &'a [u8], ciphertext_offset: usize, key: &PakKey) -> Option<Self> {
        let cipher = Blowfish::new_from_slice(&key.0).ok()?;
        Self::with_cipher(src, ciphertext_offset, cipher)
    }

    pub fn with_cipher(src: &'a [u8], ciphertext_offset: usize, cipher: Blowfish) -> Option<Self> {
        if ciphertext_offset < BLOCK || ciphertext_offset > src.len() {
            return None;
        }
        let mut iv = [0u8; BLOCK];
        iv.copy_from_slice(&src[ciphertext_offset - BLOCK..ciphertext_offset]);
        Some(Self {
            src,
            pos: ciphertext_offset,
            cipher,
            iv,
            plain: [0; BLOCK],
            plain_off: BLOCK,
            page_off: FEEDBACK_PAGE,
            logical: 0,
            actual_size: src.len() - ciphertext_offset,
            feedback: (0, 0),
        })
    }

    /// Plaintext bytes delivered so far.
    pub fn offset(&self) -> usize {
        self.logical
    }

    /// Reports feedback bytes; they take effect from the next page.
    pub fn mix_feedback(&mut self, bytes: &[u8]) {
        mix_feedback(&mut self.feedback, bytes);
    }

    /// Reports a 32-bit word (little endian) as feedback.
    pub fn mix_feedback_word(&mut self, value: u32) {
        self.mix_feedback(&value.to_le_bytes());
    }

    fn apply_page_feedback(&mut self) {
        if self.page_off < FEEDBACK_PAGE {
            return;
        }
        let low = self.feedback.0.to_le_bytes();
        let high = self.feedback.1.to_le_bytes();
        for i in 0..4 {
            self.iv[i] ^= low[i];
            self.iv[i + 4] ^= high[i];
        }
        self.feedback = (0, 0);
        self.page_off = 0;
    }

    fn next_block(&mut self) -> bool {
        self.apply_page_feedback();
        if self.pos + BLOCK > self.src.len() {
            return false;
        }
        let mut c = [0u8; BLOCK];
        c.copy_from_slice(&self.src[self.pos..self.pos + BLOCK]);
        self.pos += BLOCK;
        // Little-endian words: swap the bytes of each word, decrypt, swap back.
        let mut r = [c[3], c[2], c[1], c[0], c[7], c[6], c[5], c[4]];
        self.cipher
            .decrypt_block(GenericArray::from_mut_slice(&mut r));
        let p = [r[3], r[2], r[1], r[0], r[7], r[6], r[5], r[4]];
        for ((out, x), iv) in self.plain.iter_mut().zip(p).zip(self.iv) {
            *out = x ^ iv;
        }
        self.iv = c;
        self.plain_off = 0;
        true
    }

    /// Reads exactly `out.len()` plaintext bytes. `false` if the ciphertext runs out.
    pub fn read(&mut self, out: &mut [u8]) -> bool {
        if out.is_empty() {
            return true;
        }
        if out.len() > self.actual_size.saturating_sub(self.logical) {
            return false;
        }
        let mut written = 0;
        while written < out.len() {
            if self.plain_off == BLOCK && !self.next_block() {
                return false;
            }
            let n = (BLOCK - self.plain_off).min(out.len() - written);
            out[written..written + n]
                .copy_from_slice(&self.plain[self.plain_off..self.plain_off + n]);
            self.plain_off += n;
            self.page_off += n;
            self.logical += n;
            written += n;
        }
        true
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use blowfish::cipher::BlockEncrypt;

    /// Encrypts in the Nadeo format (counterpart of `CbcReader`, tests only).
    /// `feedback[i]` is mixed into the IV before page `i` (i >= 1).
    pub(crate) fn encrypt(
        plain: &[u8],
        iv: [u8; 8],
        key: &PakKey,
        page_feedback: &[(u32, u32)],
    ) -> Vec<u8> {
        let cipher: Blowfish = Blowfish::new_from_slice(&key.0).unwrap();
        let mut padded = plain.to_vec();
        padded.resize(plain.len().div_ceil(8) * 8, 0);
        let mut out = iv.to_vec();
        let mut prev = iv;
        for (i, block) in padded.chunks(8).enumerate() {
            let mut x = [0u8; 8];
            x.copy_from_slice(block);
            let mut chain = prev;
            if i * 8 % FEEDBACK_PAGE == 0 && i > 0 {
                let fb = page_feedback
                    .get(i * 8 / FEEDBACK_PAGE)
                    .copied()
                    .unwrap_or((0, 0));
                let lo = fb.0.to_le_bytes();
                let hi = fb.1.to_le_bytes();
                for k in 0..4 {
                    chain[k] ^= lo[k];
                    chain[k + 4] ^= hi[k];
                }
            }
            for k in 0..8 {
                x[k] ^= chain[k];
            }
            let mut r = [x[3], x[2], x[1], x[0], x[7], x[6], x[5], x[4]];
            cipher.encrypt_block(GenericArray::from_mut_slice(&mut r));
            let c = [r[3], r[2], r[1], r[0], r[7], r[6], r[5], r[4]];
            out.extend_from_slice(&c);
            prev = c;
        }
        out
    }

    #[test]
    fn key_derivation_reverses_md5_words() {
        let key = PakKey::from_key_string("0123456789ABCDEF0123456789ABCDEF");
        let digest = md5_bytes(b"0123456789ABCDEF0123456789ABCDEFNadeoPak");
        assert_eq!(key.0[0], digest[3]);
        assert_eq!(key.0[3], digest[0]);
        assert_eq!(key.0[4], digest[7]);
        assert_eq!(key.0[15], digest[12]);
    }

    #[test]
    fn blowfish_known_answer_little_endian_words() {
        // Known test vector (Schneier): key 0, plaintext 0 -> 4EF997456198DD78 (BE words).
        // The Nadeo variant reads the words as little endian.
        let key = PakKey([0; 16]);
        let cipher: Blowfish = Blowfish::new_from_slice(&[0u8; 8]).unwrap();
        let mut b = GenericArray::clone_from_slice(&[0u8; 8]);
        cipher.encrypt_block(&mut b);
        assert_eq!(
            b.as_slice(),
            &[0x4e, 0xf9, 0x97, 0x45, 0x61, 0x98, 0xdd, 0x78]
        );
        // Roundtrip through the Nadeo format.
        let plain: Vec<u8> = (0..100u8).collect();
        let enc = encrypt(&plain, [1, 2, 3, 4, 5, 6, 7, 8], &key, &[]);
        let mut r = CbcReader::new(&enc, 8, &key).unwrap();
        let mut out = vec![0u8; plain.len()];
        assert!(r.read(&mut out));
        assert_eq!(out, plain);
    }

    #[test]
    fn page_feedback_only_changes_first_block_of_page() {
        let key = PakKey::from_key_string("CAFEBABE");
        let plain: Vec<u8> = (0..600u32).map(|i| (i * 7 + 3) as u8).collect();
        let mut fb = (0u32, 0u32);
        mix_feedback(&mut fb, &0x0902_b000u32.to_le_bytes());
        let enc = encrypt(&plain, [9; 8], &key, &[(0, 0), fb, (0, 0)]);

        // With correct feedback: everything matches.
        let mut r = CbcReader::new(&enc, 8, &key).unwrap();
        let mut a = vec![0u8; 16];
        assert!(r.read(&mut a));
        r.mix_feedback_word(0x0902_b000);
        let mut b = vec![0u8; 584];
        assert!(r.read(&mut b));
        a.extend_from_slice(&b);
        assert_eq!(a, plain);

        // Without feedback: exactly bytes 256..264 are wrong.
        let mut r = CbcReader::new(&enc, 8, &key).unwrap();
        let mut c = vec![0u8; 600];
        assert!(r.read(&mut c));
        let wrong: Vec<usize> = (0..600).filter(|&i| c[i] != plain[i]).collect();
        assert!(!wrong.is_empty());
        assert!(wrong.iter().all(|&i| (256..264).contains(&i)));
    }

    #[test]
    fn mix_feedback_matches_reference_formula() {
        let mut s = (0u32, 0u32);
        mix_feedback(&mut s, &[0x00]);
        assert_eq!(s, (0xaa, 0));
        mix_feedback(&mut s, &[0x01]);
        assert_eq!(s, (0xab ^ (0xaa << 13), 0));
        let mut t = (0x8000_0000u32, 0x0000_0001u32);
        mix_feedback(&mut t, &[0x55]);
        // low = (0x55|0xaa) ^ (low<<13) ^ (high>>19) ; high = (low>>19) | (high<<13)
        assert_eq!(t, (0xff, (0x8000_0000u32 >> 19) | (1 << 13)));
    }

    #[test]
    fn hmac_md5_rfc2202_vector() {
        // RFC 2202, test case 2.
        let mac = hmac_md5(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            mac,
            [
                0x75, 0x0c, 0x78, 0x3e, 0x6a, 0xb0, 0xb5, 0x03, 0xea, 0xa8, 0x6e, 0x31, 0x0a, 0x5d,
                0xb7, 0x38
            ]
        );
    }
}
