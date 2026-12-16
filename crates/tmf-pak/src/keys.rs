//! Key catalog from `packlist.dat`.
//!
//! Port of the installed-pack key catalog loader from ForeverValidator
//! (`src/format/pack/installed/installed_pack_key_catalog.cpp`, MIT).

use crate::crypto::{hmac_md5, md5_bytes};
use crate::{Error, Result};

const NAME_SALT: &str = "6611992868945B0B59536FC3226F3FD0";
const SIGNATURE_SALT: &str = "E3554B5828AF14F11AA42A5EAF0AEFC8";
const KEY_SALT_EVEN: &str = "B97C1205648A66E04F86A1B5D5AF9862";
const KEY_SALT_ODD: &str = "1FCF6EFCF41CAAAD0B810C656DF2DE33";

const HEADER_LEN: usize = 10;
const SIGNATURE_LEN: usize = 16;
const ENCODED_KEY_LEN: usize = 32;
const MAX_NAME_LEN: usize = 31;

/// One packlist entry: pak name (lower case, without `.pak`) and key string.
#[derive(Debug, Clone)]
pub struct KeyEntry {
    pub flags: u8,
    pub name: String,
    pub key_string: String,
}

/// All keys from `packlist.dat`.
#[derive(Debug, Clone, Default)]
pub struct KeyCatalog {
    pub seed: u32,
    pub entries: Vec<KeyEntry>,
}

fn is_pack_name_char(b: u8) -> bool {
    (0x21..=0x7e).contains(&b) && b != b'/' && b != b'\\'
}

impl KeyCatalog {
    /// Reads and verifies the packlist (HMAC-MD5 signature). `product` is empty, as in FV.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        Self::parse_with_product(bytes, "")
    }

    pub fn parse_with_product(bytes: &[u8], product: &str) -> Result<Self> {
        let bad = |m: &str| Error::Packlist(m.to_string());
        if bytes.len() < HEADER_LEN + SIGNATURE_LEN {
            return Err(bad("too short"));
        }
        if bytes[0] != 1 {
            return Err(bad("unknown version"));
        }
        let entry_count = bytes[1] as usize;
        let product_crc = u32::from_le_bytes(bytes[2..6].try_into().unwrap());
        let seed = u32::from_le_bytes(bytes[6..10].try_into().unwrap());
        let seed_text = seed.to_string();
        let product = product.to_ascii_lowercase();
        if entry_count == 0 {
            return Err(bad("no entries"));
        }

        let signed_len = bytes.len() - SIGNATURE_LEN;
        let sig_key = md5_bytes(format!("{SIGNATURE_SALT}{seed_text}").as_bytes());
        if hmac_md5(&sig_key, &bytes[..signed_len]) != bytes[signed_len..] {
            return Err(bad("signature mismatch"));
        }
        let product_matches = product_crc == crc32fast::hash(product.as_bytes());
        let name_digest = md5_bytes(format!("{NAME_SALT}{seed_text}").as_bytes());

        let mut entries: Vec<KeyEntry> = Vec::with_capacity(entry_count);
        let mut off = HEADER_LEN;
        for _ in 0..entry_count {
            if signed_len.saturating_sub(off) < 2 {
                return Err(bad("entry truncated"));
            }
            let flags = bytes[off];
            let name_len = bytes[off + 1] as usize;
            if name_len == 0
                || name_len > MAX_NAME_LEN
                || signed_len - off < 2 + name_len + ENCODED_KEY_LEN
            {
                return Err(bad("invalid name length"));
            }
            let mut name = String::with_capacity(name_len);
            for i in 0..name_len {
                let d = bytes[off + 2 + i] ^ name_digest[i & 15];
                if !is_pack_name_char(d) {
                    return Err(bad("invalid pak name"));
                }
                name.push(d.to_ascii_lowercase() as char);
            }
            let mut key_seed = format!("{name}{seed_text}");
            if flags & 1 != 0 {
                if !product_matches {
                    return Err(bad("product mismatch"));
                }
                key_seed.push_str(KEY_SALT_ODD);
                key_seed.push_str(&product);
            } else {
                key_seed.push_str(KEY_SALT_EVEN);
            }
            let key_digest = md5_bytes(key_seed.as_bytes());
            let key_off = off + 2 + name_len;
            let mut key_string = String::with_capacity(ENCODED_KEY_LEN);
            for i in 0..ENCODED_KEY_LEN {
                let d = bytes[key_off + i] ^ key_digest[i & 15];
                if !d.is_ascii_hexdigit() {
                    return Err(bad("invalid key string"));
                }
                key_string.push(d as char);
            }
            if entries.iter().any(|e| e.name == name) {
                return Err(bad("duplicate pak name"));
            }
            entries.push(KeyEntry {
                flags,
                name,
                key_string,
            });
            off = key_off + ENCODED_KEY_LEN;
        }
        if off != signed_len {
            return Err(bad("trailing bytes before the signature"));
        }
        Ok(Self { seed, entries })
    }

    /// Looks up the entry for a pak name (`Stadium`, `stadium.pak`, ...).
    pub fn find(&self, pack_name: &str) -> Option<&KeyEntry> {
        let mut n = pack_name.to_ascii_lowercase();
        if n.len() > 4 && n.ends_with(".pak") {
            n.truncate(n.len() - 4);
        }
        self.entries.iter().find(|e| e.name == n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a valid packlist with one entry (counterpart of the parser).
    fn build_packlist(seed: u32, name: &str, key: &str) -> Vec<u8> {
        let seed_text = seed.to_string();
        let mut out = vec![1u8, 1];
        out.extend_from_slice(&crc32fast::hash(b"").to_le_bytes());
        out.extend_from_slice(&seed.to_le_bytes());
        let name_digest = md5_bytes(format!("{NAME_SALT}{seed_text}").as_bytes());
        out.push(0);
        out.push(name.len() as u8);
        for (i, b) in name.bytes().enumerate() {
            out.push(b ^ name_digest[i & 15]);
        }
        let key_digest = md5_bytes(
            format!("{}{seed_text}{KEY_SALT_EVEN}", name.to_ascii_lowercase()).as_bytes(),
        );
        for (i, b) in key.bytes().enumerate() {
            out.push(b ^ key_digest[i & 15]);
        }
        let sig_key = md5_bytes(format!("{SIGNATURE_SALT}{seed_text}").as_bytes());
        let sig = hmac_md5(&sig_key, &out);
        out.extend_from_slice(&sig);
        out
    }

    #[test]
    fn roundtrip_single_entry() {
        let key = "0123456789abcdef0123456789ABCDEF";
        let bytes = build_packlist(4242, "stadium", key);
        let cat = KeyCatalog::parse(&bytes).unwrap();
        assert_eq!(cat.seed, 4242);
        let e = cat.find("Stadium.pak").unwrap();
        assert_eq!(e.key_string, key);
    }

    #[test]
    fn rejects_bad_signature() {
        let mut bytes = build_packlist(7, "speed", "0123456789abcdef0123456789abcdef");
        let n = bytes.len();
        bytes[n - 1] ^= 1;
        assert!(KeyCatalog::parse(&bytes).is_err());
    }
}
