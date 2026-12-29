//! `CGameCtnChallengeParameters` values of a challenge body that the header XML does not carry.

use crate::{Error, Gbx};

/// Chunk id bases of the parameters class: `CGameCtnChallengeParameters` and its legacy (TMc.1..5) id.
const CLASS_BASES: [u32; 2] = [0x0305_B000, 0x2400_C000];
const TIMES_CHUNK: u32 = 0x004;
const STUNTS_CHUNK: u32 = 0x008;
/// The chunks between the two (tips, ident, mood) are at most this many bytes.
const MAX_GAP: usize = 96;

/// Chunk 0x0305B008 of the parameters node (`i32 TimeLimit`, `i32 AuthorScore`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChallengeParameters {
    /// Stunts time limit in ms; set on every challenge (60000 is the editor default).
    pub time_limit_ms: u32,
    /// Stunts points / Platform respawns of the author; same value as `authorscore` in the header.
    pub author_score: u32,
}

/// Reads the parameters of a `.Challenge.Gbx`. `Ok(None)` if the body has no such chunk.
pub fn challenge_parameters(bytes: &[u8]) -> Result<Option<ChallengeParameters>, Error> {
    let gbx = Gbx::parse(bytes)?;
    Ok(find_parameters(&gbx.body))
}

/// Chunk 0x03093002 of a replay, the track it was driven on, and its id in files from before United.
const REPLAY_TRACK_CHUNKS: [u32; 2] = [0x0309_3002, 0x2403_F002];

/// Like [`challenge_parameters`], also for a replay: those of the track inside it.
pub fn scenario_parameters(bytes: &[u8]) -> Result<Option<ChallengeParameters>, Error> {
    let gbx = Gbx::parse(bytes)?;
    match embedded_track(&gbx.body) {
        Some(track) => challenge_parameters(track),
        None => Ok(find_parameters(&gbx.body)),
    }
}

/// The track is the first chunk of a replay body.
fn embedded_track(body: &[u8]) -> Option<&[u8]> {
    let word = |at: usize| body.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    if !REPLAY_TRACK_CHUNKS.contains(&word(0)?) {
        return None;
    }
    body.get(8..)?.get(..word(4)? as usize)
}

/// The parameters node sits inline in the non-skippable chunk 0x03043011 behind a collector list whose
/// length is only known from the class, so the chunk is located by its signature: the times chunk (…004)
/// followed shortly after by …008. Legacy files put 005/006 between them, newer ones none.
fn find_parameters(body: &[u8]) -> Option<ChallengeParameters> {
    let word = |at: usize| body.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    for base in CLASS_BASES {
        for at in 0..body.len().saturating_sub(4) {
            if word(at) != Some(base | TIMES_CHUNK) {
                continue;
            }
            let end = (at + MAX_GAP).min(body.len().saturating_sub(12));
            for next in (at + 24)..=end {
                if word(next) != Some(base | STUNTS_CHUNK) {
                    continue;
                }
                let (limit, score) = (word(next + 4)? as i32, word(next + 8)? as i32);
                if limit >= 0 && score >= 0 {
                    return Some(ChallengeParameters { time_limit_ms: limit as u32, author_score: score as u32 });
                }
            }
        }
    }
    None
}

/// Chunk 0x03043024 of the challenge: the track's own music.
const CUSTOM_MUSIC_CHUNK: u32 = 0x0304_3024;
/// The chunk after it, `0x03043025`; its id ends the file reference and anchors the search.
const AFTER_CUSTOM_MUSIC_CHUNK: u32 = 0x0304_3025;

/// A track's own music as stored in chunk `0x03043024`: a file reference (`u8 version`, from version 3 a
/// 32-byte checksum, `string path`, and from version 1 with a path or from version 3 a `string url`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomMusic {
    /// Path relative to the user's `TrackMania` folder, e.g. `ChallengeMusics\Song.ogg`.
    pub path: String,
    /// Download location the author attached; empty when none.
    pub url: String,
}

/// The custom music of a `.Challenge.Gbx`. `Ok(None)` when the track has none (empty reference) or the
/// chunk is missing.
pub fn custom_music(bytes: &[u8]) -> Result<Option<CustomMusic>, Error> {
    let gbx = Gbx::parse(bytes)?;
    Ok(find_custom_music(&gbx.body))
}

/// The chunk is not skippable and sits behind variable-length chunks, so it is located by its id followed
/// by a reference that ends exactly at the id of the next chunk.
fn find_custom_music(body: &[u8]) -> Option<CustomMusic> {
    let word = |at: usize| body.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let id = CUSTOM_MUSIC_CHUNK.to_le_bytes();
    for at in body.windows(4).enumerate().filter(|(_, w)| **w == id).map(|(i, _)| i) {
        let mut pos = at + 4;
        let Some(&version) = body.get(pos) else { continue };
        pos += 1;
        if version > 3 {
            continue;
        }
        if version >= 3 {
            pos += 32;
        }
        let Some((path, after)) = read_string(body, pos, 1024) else { continue };
        pos = after;
        let mut url = String::new();
        if (version >= 1 && !path.is_empty()) || version >= 3 {
            let Some((u, after)) = read_string(body, pos, 1024) else { continue };
            url = u;
            pos = after;
        }
        if word(pos) != Some(AFTER_CUSTOM_MUSIC_CHUNK) {
            continue;
        }
        return Some(CustomMusic { path, url }).filter(|m| !m.path.is_empty());
    }
    None
}

/// Chunk 0x03043028: `bool`, with it the thumbnail camera (61 bytes), then the author's comments.
const COMMENTS_CHUNK: u32 = 0x0304_3028;

/// The comments of a `.Challenge.Gbx`; empty when it has none or no such chunk.
pub fn challenge_comments(bytes: &[u8]) -> Result<String, Error> {
    let gbx = Gbx::parse(bytes)?;
    Ok(find_comments(&gbx.body).unwrap_or_default())
}

/// Located by its id like the music: the string must end at the id of another challenge chunk or at the end marker.
fn find_comments(body: &[u8]) -> Option<String> {
    let word = |at: usize| body.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let id = COMMENTS_CHUNK.to_le_bytes();
    body.windows(4).enumerate().filter(|(_, w)| **w == id).find_map(|(at, _)| {
        let text = match word(at + 4)? {
            0 => at + 8,
            1 => at + 8 + 1 + 15 * 4,
            _ => return None,
        };
        let (comments, after) = read_string(body, text, 1 << 16)?;
        let next = word(after)?;
        (next == 0xFACA_DE01 || next & 0xFFFF_F000 == 0x0304_3000).then_some(comments)
    })
}

fn read_string(body: &[u8], at: usize, max: usize) -> Option<(String, usize)> {
    let n = u32::from_le_bytes(body.get(at..at + 4)?.try_into().ok()?) as usize;
    if n > max {
        return None;
    }
    let raw = body.get(at + 4..at + 4 + n)?;
    Some((String::from_utf8_lossy(raw).trim_start_matches('\u{feff}').to_string(), at + 4 + n))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(v: &mut Vec<u8>, x: u32) {
        v.extend_from_slice(&x.to_le_bytes());
    }

    #[test]
    fn finds_the_chunk_behind_the_times() {
        let mut body = vec![7u8; 13];
        w(&mut body, 0x0305_B004);
        for x in [100, 90, 80, 70, 0] {
            w(&mut body, x);
        }
        w(&mut body, 0x0305_B008);
        w(&mut body, 45_000);
        w(&mut body, 1234);
        w(&mut body, 0xFACA_DE01);
        assert_eq!(find_parameters(&body), Some(ChallengeParameters { time_limit_ms: 45_000, author_score: 1234 }));
    }

    #[test]
    fn a_replay_begins_with_its_track() {
        let mut body = Vec::new();
        w(&mut body, 0x0309_3002);
        w(&mut body, 3);
        body.extend(b"GBXrest");
        assert_eq!(embedded_track(&body), Some(&b"GBX"[..]));
        assert_eq!(embedded_track(&body[..9]), None, "cut off");
        assert_eq!(embedded_track(&[1; 16]), None, "a track itself");
    }

    #[test]
    fn comments_with_and_without_a_thumbnail_camera() {
        for (camera, next) in [(false, 0x0304_302A), (true, 0xFACA_DE01)] {
            let mut body = vec![3u8; 5];
            w(&mut body, COMMENTS_CHUNK); // the id inside other data does not count
            w(&mut body, 77);
            w(&mut body, COMMENTS_CHUNK);
            w(&mut body, u32::from(camera));
            if camera {
                body.extend([9u8; 61]);
            }
            let text = "[TMVS:abc] für alle";
            w(&mut body, text.len() as u32);
            body.extend_from_slice(text.as_bytes());
            w(&mut body, next);
            assert_eq!(find_comments(&body).as_deref(), Some(text), "camera {camera}");
        }
        assert_eq!(find_comments(&[0; 64]), None);
    }

    #[test]
    fn legacy_ids_with_chunks_in_between() {
        let mut body = Vec::new();
        w(&mut body, 0x2400_C004);
        for x in [10, 3, 0, 81_460, 0, 0x2400_C005, !0, !0, !0, 0x2400_C006, 0, 0x2400_C008, 60_000, 0] {
            w(&mut body, x);
        }
        assert_eq!(find_parameters(&body), Some(ChallengeParameters { time_limit_ms: 60_000, author_score: 0 }));
    }

    #[test]
    fn lone_stunts_id_is_ignored() {
        let mut body = vec![0u8; 40];
        w(&mut body, 0x0305_B008);
        w(&mut body, 5);
        w(&mut body, 6);
        assert_eq!(find_parameters(&body), None);
    }

    fn string(v: &mut Vec<u8>, t: &str) {
        w(v, t.len() as u32);
        v.extend_from_slice(t.as_bytes());
    }

    #[test]
    fn custom_music_reference_with_url() {
        let mut body = vec![9u8; 7];
        w(&mut body, 0x0304_3024);
        body.push(2);
        string(&mut body, "ChallengeMusics\\DTJ_NoTimeForMourning.ogg");
        string(&mut body, "http://example.org/m.ogg");
        w(&mut body, 0x0304_3025);
        assert_eq!(
            find_custom_music(&body),
            Some(CustomMusic { path: "ChallengeMusics\\DTJ_NoTimeForMourning.ogg".into(), url: "http://example.org/m.ogg".into() })
        );
    }

    #[test]
    fn empty_custom_music_is_none() {
        let mut body = Vec::new();
        w(&mut body, 0x0304_3024);
        body.push(2);
        w(&mut body, 0);
        w(&mut body, 0x0304_3025);
        assert_eq!(find_custom_music(&body), None);
    }

    #[test]
    fn version_three_has_a_checksum() {
        let mut body = Vec::new();
        w(&mut body, 0x0304_3024);
        body.push(3);
        body.extend_from_slice(&[0xab; 32]);
        string(&mut body, "ChallengeMusics\\a.ogg");
        string(&mut body, "");
        w(&mut body, 0x0304_3025);
        assert_eq!(find_custom_music(&body).unwrap().path, "ChallengeMusics\\a.ogg");
    }

    #[test]
    fn reference_that_does_not_end_at_the_next_chunk_is_ignored() {
        let mut body = Vec::new();
        w(&mut body, 0x0304_3024);
        body.push(2);
        string(&mut body, "x.ogg");
        string(&mut body, "");
        w(&mut body, 0x1234_5678);
        assert_eq!(find_custom_music(&body), None);
    }
}
