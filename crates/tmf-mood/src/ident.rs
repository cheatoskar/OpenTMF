//! Environment and decoration of a challenge (header chunk 0x03043003), also from a replay.

use tmf_gbx::Gbx;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapIdent {
    pub uid: String,
    pub environment: String,
    pub name: String,
    /// Decoration id, e.g. `Sunset` (Stadium) or `AlpineDay`.
    pub decoration: String,
}

pub fn map_ident(challenge_gbx: &[u8]) -> Result<MapIdent, String> {
    let i = tmf_gbx::ident::challenge_ident(challenge_gbx).map_err(|e| e.to_string())?;
    Ok(MapIdent {
        uid: i.uid,
        environment: i.environment,
        name: i.name,
        decoration: i.decoration,
    })
}

/// The challenge embedded in a replay (first body chunk 0x03093002: size + GBX file).
pub fn challenge_from_replay(replay_gbx: &[u8]) -> Result<Vec<u8>, String> {
    let g = Gbx::parse(replay_gbx).map_err(|e| e.to_string())?;
    let b = &g.body;
    if b.len() >= 8 {
        let id = u32::from_le_bytes(b[0..4].try_into().unwrap());
        if id == 0x0309_3002 || id == 0x2403_F002 {
            let n = u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize;
            return b.get(8..8 + n).map(<[u8]>::to_vec).ok_or_else(|| "truncated challenge".into());
        }
    }
    Err("replay without embedded challenge (chunk 0x03093002)".into())
}

/// Ident of a `.Challenge.Gbx` or `.Replay.Gbx` file.
pub fn ident_of_file(bytes: &[u8]) -> Result<MapIdent, String> {
    match map_ident(bytes) {
        Ok(m) => Ok(m),
        Err(_) => map_ident(&challenge_from_replay(bytes)?),
    }
}
