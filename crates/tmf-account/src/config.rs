//! The one switch of the system configuration (`Config\Default.SystemConfig.Gbx`) that decides, offline, whether a
//! paying install may run: the player key registered by the launcher.
//!
//! The original tests, for a paying install, a flag of the `CSystemConfig` and otherwise
//! shows "Please register your player key with the game launcher." and quits. That flag is the first number of
//! chunk `0x0B00504D` (a string, then three numbers; the older `0x0B00504B` has the
//! same start). Only this flag is read here; the key itself (other chunks) is neither read nor interpreted.

use crate::gbx::{Container, lp_string, skippable_chunks, u32_le};

const CHUNKS: [u32; 2] = [0x0B00_504D, 0x0B00_504B];

/// Registered flag of a system configuration file: `None` if the file or the chunk cannot be read.
pub fn player_key_registered(file: &[u8]) -> Option<bool> {
    let body = Container::parse(file)?.body()?;
    let chunks = skippable_chunks(&body);
    let data = CHUNKS
        .iter()
        .find_map(|id| chunks.iter().find(|(c, _)| c == id).map(|(_, d)| *d))?;
    let (_, after) = lp_string(data, 0)?;
    Some(u32_le(data, after)? != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gbx::testing::*;

    fn config(chunks: &[(u32, Vec<u8>)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (id, d) in chunks {
            body.extend(skippable(*id, d));
        }
        body.extend(0xFACA_DE01u32.to_le_bytes());
        file(0x0B00_5000, &[], &body)
    }

    fn state(flag: u32, key: &str) -> Vec<u8> {
        let mut d = lp(key);
        for v in [flag, 0, 1] {
            d.extend(v.to_le_bytes());
        }
        d
    }

    #[test]
    fn flag_is_the_first_number_after_the_string() {
        let other = (0x0B00_5048, [1u32.to_le_bytes().to_vec(), lp("n")].concat());
        assert_eq!(
            player_key_registered(&config(&[other.clone(), (0x0B00_504D, state(1, ""))])),
            Some(true)
        );
        assert_eq!(
            player_key_registered(&config(&[(0x0B00_504D, state(0, "")), other.clone()])),
            Some(false)
        );
        assert_eq!(
            player_key_registered(&config(&[(0x0B00_504B, state(1, "abc"))])),
            Some(true)
        );
    }

    #[test]
    fn missing_chunk_or_garbage_is_unknown() {
        assert_eq!(
            player_key_registered(&config(&[(0x0B00_5048, vec![0; 8])])),
            None
        );
        assert_eq!(
            player_key_registered(&config(&[(0x0B00_504D, vec![1, 0])])),
            None
        );
        assert_eq!(player_key_registered(b"not a gbx"), None);
    }
}
