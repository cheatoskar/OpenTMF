//! `SHA256SUMS.txt` of a release and the check of a downloaded file against it.

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use sha2::{Digest, Sha256};

use super::release::SUMS_ASSET;

pub type Sums = Vec<(String, [u8; 32])>;

fn unhex(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `sha256sum` format: `<64 hex>  <name>` (or ` *<name>`); blank lines and `#` comments are skipped.
pub fn parse_sums(text: &str) -> Result<Sums, String> {
    let mut out = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = raw.trim_end_matches(['\r', ' ', '\t']).trim_start_matches('\u{feff}');
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let err = || format!("{SUMS_ASSET} line {} is not \"<sha256>  <file>\"", i + 1);
        let hash = line.get(..64).and_then(unhex).ok_or_else(err)?;
        let rest = line.get(64..).ok_or_else(err)?;
        let name = rest.trim_start_matches([' ', '\t']);
        if name.len() == rest.len() {
            return Err(err());
        }
        let name = name.strip_prefix('*').unwrap_or(name);
        let name = name.strip_prefix("./").unwrap_or(name);
        if name.is_empty() {
            return Err(err());
        }
        out.push((name.to_string(), hash));
    }
    Ok(out)
}

pub fn expected_hash(sums: &Sums, name: &str) -> Result<[u8; 32], String> {
    let mut found: Option<[u8; 32]> = None;
    for (n, h) in sums {
        if n == name {
            if found.is_some_and(|f| f != *h) {
                return Err(format!("{SUMS_ASSET} lists {name} twice with different checksums"));
            }
            found = Some(*h);
        }
    }
    found.ok_or_else(|| format!("{SUMS_ASSET} has no entry for {name}"))
}

pub fn sha256_file(path: &Path) -> io::Result<[u8; 32]> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().into())
}

/// `path` has the checksum `sums_text` lists for `name`.
pub fn verify(path: &Path, sums_text: &str, name: &str) -> Result<(), String> {
    let want = expected_hash(&parse_sums(sums_text)?, name)?;
    let got = sha256_file(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if got != want {
        return Err(format!("{name}: checksum {} does not match {SUMS_ASSET} ({})", hex(&got), hex(&want)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_format_and_lookup() {
        let h = "ab".repeat(32);
        let text = format!("\u{feff}# comment\n{h}  opentmf.apk\r\n{h} *./x.zip\n\n");
        let s = parse_sums(&text).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(expected_hash(&s, "opentmf.apk").unwrap(), [0xab; 32]);
        assert_eq!(expected_hash(&s, "x.zip").unwrap(), [0xab; 32]);
        assert!(expected_hash(&s, "other").is_err());
        assert!(parse_sums(&format!("{h}opentmf.apk")).is_err());
        assert!(parse_sums("zz  file").is_err());
        let twice = format!("{h}  a\n{}  a\n", "cd".repeat(32));
        assert!(expected_hash(&parse_sums(&twice).unwrap(), "a").is_err());
    }

    #[test]
    fn verify_file() {
        let dir = std::env::temp_dir().join(format!("tmf-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("opentmf.apk");
        std::fs::write(&f, b"abc").unwrap();
        // SHA-256 of "abc".
        let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify(&f, &format!("{good}  opentmf.apk\n"), "opentmf.apk").is_ok());
        assert!(verify(&f, &format!("{}  opentmf.apk\n", "00".repeat(32)), "opentmf.apk").is_err());
        assert!(verify(&f, &format!("{good}  other.apk\n"), "opentmf.apk").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
