//! The own key on disk, and a copy under a passphrase to take it to another computer. There is no account behind it:
//! whoever has the file is the player, and nobody can bring back a lost one.

use crate::crypto;
use crate::secure::{Id, Identity};
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use std::io::Write;
use std::path::Path;
use zeroize::Zeroizing;

const PLAIN: &str = "opentmf-key 1";
const BACKUP: &str = "opentmf-key-backup 1";
const MAX_FILE: u64 = 4096;
/// Name of the player's key in the data folder; game and launcher use the same one.
pub const FILE: &str = "player.key";
pub const MIN_PASSPHRASE: usize = 8;

pub(crate) fn unhex<const N: usize>(text: &str) -> Option<Zeroizing<[u8; N]>> {
    let mut out = Zeroizing::new([0u8; N]);
    if text.len() != 2 * N || !text.is_ascii() {
        return None;
    }
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

pub(crate) fn hex(b: &[u8]) -> String {
    b.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whole or not at all, and only for this user: a half-written key would be a lost one.
fn save(path: &Path, text: &str) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("the key could not be saved: {e}");
    let dir = path.parent().ok_or("the key has no folder")?;
    std::fs::create_dir_all(dir).map_err(fail)?;
    let part = path.with_extension("part");
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut f = o.open(&part).map_err(fail)?;
    f.write_all(text.as_bytes()).and_then(|()| f.sync_all()).map_err(fail)?;
    drop(f);
    std::fs::rename(&part, path).map_err(fail)
}

fn read(path: &Path) -> Result<Option<Zeroizing<String>>, String> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("the key cannot be read: {e}")),
        Ok(m) if m.len() > MAX_FILE => return Err("this is no key file".into()),
        Ok(_) => {}
    }
    std::fs::read_to_string(path).map(|t| Some(Zeroizing::new(t))).map_err(|e| format!("the key cannot be read: {e}"))
}

/// The key in `path`, made on first use. A file that is there but cannot be read is an error and never replaced.
pub fn load_or_create(path: &Path) -> Result<Identity, String> {
    if let Some(text) = read(path)? {
        let mut lines = text.lines();
        let key = (lines.next() == Some(PLAIN)).then(|| lines.next()).flatten();
        return key.and_then(|k| unhex(k.trim())).map(Identity::from_secret).ok_or_else(|| format!("{} is damaged; put back a copy of it", path.file_name().unwrap_or_default().to_string_lossy()));
    }
    // Game and launcher may do this at the same time: the first one wins, the other one takes its key.
    let new = Identity::new();
    let own = path.with_extension(format!("{:016x}", crypto::random_id()));
    store(&own, &new)?;
    let put = std::fs::hard_link(&own, path);
    match put {
        Ok(()) => {
            let _ = std::fs::remove_file(&own);
            Ok(new)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&own);
            load_or_create(path)
        }
        // A file system without links.
        Err(_) => std::fs::rename(&own, path).map(|()| new).map_err(|e| format!("the key could not be saved: {e}")),
    }
}

/// Replaces the key in `path`, for a restored backup.
pub fn store(path: &Path, me: &Identity) -> Result<(), String> {
    save(path, &Zeroizing::new(format!("{PLAIN}\n{}\n", *Zeroizing::new(hex(me.secret())))))
}

/// Puts another key of the same player in the place of the one in `path`. That one stays beside it: it may own a server.
pub fn take_over(path: &Path, new: &Identity) -> Result<(), String> {
    let aside = path.with_extension(format!("before-{}.key", new.id().short()));
    match load_or_create(path) {
        Ok(old) if old.id() == new.id() => return Ok(()),
        Ok(old) => store(&aside, &old)?,
        // Damaged: kept as it is.
        Err(_) => std::fs::rename(path, &aside).map_err(|e| format!("the key could not be saved: {e}"))?,
    }
    store(path, new)
}

/// Argon2id with the crate's recommended costs; fixed, so that a file cannot ask for more.
fn key_of(passphrase: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, String> {
    let mut key = Zeroizing::new([0u8; 32]);
    let params = Params::new(Params::DEFAULT_M_COST, Params::DEFAULT_T_COST, Params::DEFAULT_P_COST, Some(32)).map_err(|e| e.to_string())?;
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params).hash_password_into(passphrase.as_bytes(), salt, &mut key[..]).map_err(|e| e.to_string())?;
    Ok(key)
}

/// Pre-shared key of the handshake from a server password. `salt` comes from the server.
pub fn password_key(password: &str, salt: &[u8; 16]) -> [u8; 32] {
    // Fails for salts and outputs of impossible lengths only; these are fixed. A key nobody knows then, not an open door.
    key_of(password, salt).map_or_else(|_| crypto::random(), |k| *k)
}

/// Text of a backup file. It holds the key encrypted, and the public id in the clear.
pub fn export(me: &Identity, passphrase: &str) -> Result<String, String> {
    if passphrase.chars().count() < MIN_PASSPHRASE {
        return Err(format!("the passphrase needs at least {MIN_PASSPHRASE} characters"));
    }
    let (salt, nonce) = (crypto::random::<16>(), crypto::random::<24>());
    let cipher = XChaCha20Poly1305::new(Key::from_slice(&key_of(passphrase, &salt)?[..]));
    let id = me.id().text();
    let sealed = cipher.encrypt(XNonce::from_slice(&nonce), Payload { msg: me.secret(), aad: id.as_bytes() }).map_err(|_| "encryption failed")?;
    Ok(format!("{BACKUP}\n{id}\n{}\n{}\n{}\n", hex(&salt), hex(&nonce), hex(&sealed)))
}

pub fn import(text: &str, passphrase: &str) -> Result<Identity, String> {
    let no_file = || "this is no key backup".to_string();
    let lines: Vec<&str> = text.lines().map(str::trim).take(6).collect();
    let [BACKUP, id, salt, nonce, sealed, ..] = lines[..] else { return Err(no_file()) };
    let (salt, nonce, sealed) = (unhex::<16>(salt).ok_or_else(no_file)?, unhex::<24>(nonce).ok_or_else(no_file)?, unhex::<48>(sealed).ok_or_else(no_file)?);
    let cipher = XChaCha20Poly1305::new(Key::from_slice(&key_of(passphrase, &salt[..])?[..]));
    let plain = cipher.decrypt(XNonce::from_slice(&nonce[..]), Payload { msg: &sealed[..], aad: id.as_bytes() }).map_err(|_| "wrong passphrase or damaged file")?;
    let secret = Zeroizing::new(<[u8; 32]>::try_from(Zeroizing::new(plain).as_slice()).map_err(|_| no_file())?);
    let me = Identity::from_secret(secret);
    if Id::parse(id) != Some(me.id()) {
        return Err(no_file());
    }
    Ok(me)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_stays_the_same() {
        let dir = std::env::temp_dir().join(format!("opentmf-key-{}", crypto::random_id()));
        let path = dir.join("player.key");
        let a = load_or_create(&path).unwrap();
        assert_eq!(load_or_create(&path).unwrap().id(), a.id());
        std::fs::write(&path, "opentmf-key 1\nabc\n").unwrap();
        assert!(load_or_create(&path).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "opentmf-key 1\nabc\n", "a damaged file is left alone");
        let b = Identity::new();
        take_over(&path, &b).unwrap();
        assert_eq!(load_or_create(&path).unwrap().id(), b.id(), "words help when the file is damaged");
        take_over(&path, &a).unwrap();
        assert_eq!(load_or_create(&path).unwrap().id(), a.id());
        assert_eq!(load_or_create(&path.with_extension(format!("before-{}.key", a.id().short()))).unwrap().id(), b.id());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_backup_needs_its_passphrase() {
        let me = Identity::new();
        assert!(export(&me, "short").is_err());
        let text = export(&me, "correct horse").unwrap();
        assert!(!text.contains(&hex(me.secret())));
        assert_eq!(import(&text, "correct horse").unwrap().id(), me.id());
        assert!(import(&text, "wrong horse").is_err());
        let other = text.replace(&me.id().text(), &Identity::new().id().text());
        assert!(import(&other, "correct horse").is_err(), "the id is part of what is protected");
        for cut in [0, 10, 40, text.len() - 5] {
            assert!(import(&text[..cut], "correct horse").is_err());
        }
    }
}
