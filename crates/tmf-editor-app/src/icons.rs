//! Toolbar icons of the blocks: the collector icon in the header of each block info file
//! (chunk 0x0301A004, the old id of CGameCtnCollector's 0x2E001004).

use tmf_pak::PackSet;

pub struct Icon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

const ICON_CHUNKS: [u32; 2] = [0x0301_A004, 0x2E00_1004];

/// Icon of the block info at `pack_path`; `None` if the file has none.
/// `pack_path` as in the catalog (`<pack>:<path>`). Reads only the GBX header: pack files are
/// decrypted as a stream, reading them whole fails for many.
pub fn block_icon(set: &PackSet, pack_path: &str) -> Option<Icon> {
    let path = pack_path.split_once(':').map_or(pack_path, |(_, p)| p);
    let mut st = set.open_stream(path).ok()?;
    let mut head = [0u8; 17];
    st.read(&mut head).ok()?;
    let version = u16::from_le_bytes([head[3], head[4]]);
    if &head[..3] != b"GBX" || version < 6 {
        return None;
    }
    let n = u32::from_le_bytes(head[13..17].try_into().ok()?) as usize;
    if n > 1 << 20 {
        return None;
    }
    let mut user = vec![0u8; n];
    st.read(&mut user).ok()?;
    let data = header_chunk(&user, &ICON_CHUNKS)?;
    decode(data)
}

/// Body of the first header chunk with one of `ids` in a GBX user-data block.
fn header_chunk<'a>(user: &'a [u8], ids: &[u32]) -> Option<&'a [u8]> {
    let u32_at = |o: usize| user.get(o..o + 4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
    let count = u32_at(0)? as usize;
    if count > 0x1000 {
        return None;
    }
    let mut pos = 4 + count * 8;
    for i in 0..count {
        let id = u32_at(4 + i * 8)?;
        let len = (u32_at(8 + i * 8)? & 0x7fff_ffff) as usize;
        if ids.contains(&id) {
            return user.get(pos..pos + len);
        }
        pos += len;
    }
    None
}

/// `u16 width, u16 height`, then BGRA rows bottom-up.
fn decode(d: &[u8]) -> Option<Icon> {
    let w = u32::from(u16::from_le_bytes(d.get(0..2)?.try_into().ok()?));
    let h = u32::from(u16::from_le_bytes(d.get(2..4)?.try_into().ok()?));
    let n = (w * h * 4) as usize;
    let px = d.get(4..4 + n)?;
    if w == 0 || h == 0 || w > 512 || h > 512 {
        return None;
    }
    let mut rgba = vec![0u8; n];
    for y in 0..h as usize {
        let src = &px[(h as usize - 1 - y) * w as usize * 4..][..w as usize * 4];
        let dst = &mut rgba[y * w as usize * 4..][..w as usize * 4];
        for (s, t) in src.as_chunks::<4>().0.iter().zip(dst.as_chunks_mut::<4>().0) {
            *t = [s[2], s[1], s[0], s[3]];
        }
    }
    Some(Icon { width: w, height: h, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_bottom_up_bgra() {
        let mut d = vec![1, 0, 2, 0];
        d.extend_from_slice(&[10, 20, 30, 255]); // bottom row
        d.extend_from_slice(&[1, 2, 3, 128]); // top row
        let i = decode(&d).unwrap();
        assert_eq!((i.width, i.height), (1, 2));
        assert_eq!(i.rgba, [3, 2, 1, 128, 30, 20, 10, 255]);
    }

    #[test]
    #[ignore = "needs the game packs; writes PNGs to the temp folder"]
    fn dump_some_icons() {
        let Some(packs) = tmf_paths::find_packs(None) else { return };
        let set = PackSet::open(&packs).unwrap();
        let cat = tmf_editor::BlockCatalog::load(&set, Some("Stadium")).unwrap();
        let mut n = 0;
        for name in ["StadiumRoadMain", "StadiumRoadMainGTCurve2", "StadiumRoadMainStartLine", "StadiumPlatformToRoadMain"] {
            let info = cat.get(name).unwrap();
            match block_icon(&set, &info.pack_path) {
                Some(i) => {
                    let p = std::env::temp_dir().join(format!("icon-{name}.png"));
                    image::save_buffer(&p, &i.rgba, i.width, i.height, image::ExtendedColorType::Rgba8).unwrap();
                    eprintln!("{name}: {}x{} -> {}", i.width, i.height, p.display());
                    n += 1;
                }
                None => eprintln!("{name}: no icon ({})", info.pack_path),
            }
        }
        let all = cat.blocks.values().filter(|i| block_icon(&set, &i.pack_path).is_some()).count();
        eprintln!("{all} of {} blocks have an icon", cat.blocks.len());
        assert!(n > 0);
    }
}

