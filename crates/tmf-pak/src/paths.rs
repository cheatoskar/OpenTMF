//! Hashed file names in the paks.
//!
//! Many files are stored in the pak not under their plain name but under
//! `<base folder>\<length><MD5>` (hex with swapped nibbles). Port of the
//! scene-descriptor path hashing from ForeverValidator
//! (`src/format/pack/installed/scene_descriptor_folder_paths.cpp`, MIT).

use crate::crypto::md5_bytes;

fn low_high_nibble(v: u8) -> [char; 2] {
    let hex = |n: u8| {
        if n < 10 {
            (b'0' + n) as char
        } else {
            (b'A' + n - 10) as char
        }
    };
    [hex(v & 15), hex(v >> 4)]
}

/// Hashes the part of `plain` after `base`.
pub fn hash_with_base(plain: &str, base: &str) -> Option<String> {
    let relative = plain.strip_prefix(base)?;
    if relative.len() >= 160 {
        return None;
    }
    let lower = relative.to_ascii_lowercase();
    let digest = md5_bytes(lower.as_bytes());
    let mut out = String::with_capacity(base.len() + 34);
    out.push_str(base);
    out.extend(low_high_nibble((relative.len() & 0xff) as u8));
    for b in digest {
        out.extend(low_high_nibble(b));
    }
    Some(out)
}

fn hash_after_directory(plain: &str, directory: &str) -> Option<String> {
    let pos = plain.find(directory)?;
    if pos == 0 {
        return None;
    }
    let base = &plain[..pos + directory.len()];
    hash_with_base(plain, base)
}

/// Hashed path relative to `<Zone>\Media\` (first `\Media\` in the path). This is how media are stored
/// outside the folders [`hash_pack_path`] knows: control styles, maps, menu shaders
/// (`Menu\Media\ControlStyle\…` -> `Menu\Media\<hash>`, checked against the menu paks).
pub fn hash_below_media(plain: &str) -> Option<String> {
    let pos = plain.find(r"\Media\")?;
    if pos == 0 {
        return None;
    }
    hash_with_base(plain, &plain[..pos + r"\Media\".len()])
}

/// All hashed candidates for a plain path in search order: [`hash_pack_path`], then
/// [`hash_below_media`].
pub fn hash_candidates(plain: &str) -> impl Iterator<Item = String> {
    let first = hash_pack_path(plain);
    let media = hash_below_media(plain).filter(|m| first.as_ref() != Some(m));
    first.into_iter().chain(media)
}

/// Hashed path for a plain path, as the game stores it in the pak.
pub fn hash_pack_path(plain: &str) -> Option<String> {
    for dir in [
        "\\Media\\Solid\\",
        "\\Media\\Material\\",
        "\\Media\\Shader\\",
        "\\Media\\Texture\\",
        "\\Mobil\\",
    ] {
        if let Some(h) = hash_after_directory(plain, dir) {
            return Some(h);
        }
    }
    // Shader sources (`Text\VHLSL\…`, `Text\PHLSL\…`) are hashed relative to `<Zone>\Media\`
    // (checked against the CPlugFileVHlsl/PHlsl entries of all packs).
    if let Some(pos) = plain.find("\\Media\\Text\\")
        && pos > 0
    {
        return hash_with_base(plain, &plain[..pos + "\\Media\\".len()]);
    }
    let slash = plain.find('\\')?;
    if slash == 0 {
        return None;
    }
    hash_with_base(plain, &plain[..=slash])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_text_hashed_below_media() {
        let h = hash_pack_path("Techno\\Media\\Text\\VHLSL\\SeaTransPC2_2.VHlsl.Txt").unwrap();
        assert_eq!(h, "Techno\\Media\\220B04F5BF0BFB13EF24B2F61B4B2A4900");
    }

    #[test]
    fn media_relative_hash() {
        let plain = r"Menu\Media\ControlStyle\Foo.ControlStyle.Gbx";
        let h = hash_below_media(plain).unwrap();
        assert_eq!(h, hash_with_base(plain, r"Menu\Media\").unwrap());
        assert!(h.starts_with(r"Menu\Media\") && h.len() == r"Menu\Media\".len() + 34);
        let c: Vec<_> = hash_candidates(plain).collect();
        assert_eq!(c, [hash_pack_path(plain).unwrap(), h]);
        assert_eq!(hash_below_media(r"Menu\Foo.Gbx"), None);
        // Shader text: both rules agree, listed once.
        assert_eq!(hash_candidates(r"Techno\Media\Text\VHLSL\A.Txt").count(), 1);
    }

    #[test]
    fn hash_layout() {
        let h = hash_pack_path("Stadium\\Media\\Texture\\Image\\Foo.dds").unwrap();
        assert!(h.starts_with("Stadium\\Media\\Texture\\"));
        // 2 characters length + 32 characters MD5
        assert_eq!(h.len(), "Stadium\\Media\\Texture\\".len() + 34);
        // Length 13 = 0x0D -> nibbles swapped: "D0"
        assert!(h["Stadium\\Media\\Texture\\".len()..].starts_with("D0"));
        // The case of the name does not matter
        assert_eq!(
            h,
            hash_pack_path("Stadium\\Media\\Texture\\image\\foo.DDS").unwrap()
        );
    }

    #[test]
    fn default_vehicle_tunings_constant() {
        // Known path from FV (plug_file_pack_crypto_constants.h): Vehicles\C2A2...
        // We only check the format, the plain name is not known.
        let h = hash_pack_path("Vehicles\\x").unwrap();
        assert!(h.starts_with("Vehicles\\10"));
    }
}
