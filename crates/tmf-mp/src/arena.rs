//! The two football pitches that come with the game, on a server: where one of them would be on, the size goes by the
//! setting or by how many play. Other tracks stay what they are.

use std::sync::{Arc, OnceLock};

use tmf_modes::football::arena::Size;

use crate::crypto::sha256;
use crate::track::Track;

/// Which of the two this is.
pub fn size_of(t: &Track) -> Option<Size> {
    static KNOWN: OnceLock<[crate::crypto::Hash; 2]> = OnceLock::new();
    let known = KNOWN.get_or_init(|| Size::ALL.map(|s| sha256(s.file())));
    Size::ALL.into_iter().zip(known).find(|(_, h)| **h == t.sha256).map(|(s, _)| s)
}

/// `setting`: as in `FootballOptions::arena`. `players`: how many could play the next match.
pub fn wanted(setting: u8, players: usize) -> Size {
    match setting {
        1 => Size::Small,
        2 => Size::Large,
        _ => Size::for_players(crate::lineup::playing(players)),
    }
}

/// The pitch of this size. A server that has only the other one gets it from the program: as a file, because players
/// without it and the walls for items read one.
pub fn track(size: Size, own: &[Arc<Track>]) -> Result<Arc<Track>, String> {
    if let Some(t) = own.iter().find(|t| size_of(t) == Some(size)) {
        return Ok(t.clone());
    }
    let name = format!("opentmf-arena-{}-{}", std::process::id(), if size == Size::Small { "small" } else { "large" });
    let dir = std::env::temp_dir().join(name);
    let path = dir.join(format!("{}.Challenge.Gbx", size.title()));
    if !std::fs::read(&path).is_ok_and(|b| b == size.file()) {
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, size.file())).map_err(|e| e.to_string())?;
    }
    Track::from_bytes(size.file(), &path).map(Arc::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_are_tracks_with_a_pitch_of_their_size() {
        for s in Size::ALL {
            let t = track(s, &[]).unwrap();
            assert_eq!((size_of(&t), t.title.as_str()), (Some(s), s.title()));
            let p = tmf_modes::football::Pitch::of(&t.course.objects).unwrap();
            assert_eq!([p.width, p.length, p.bowl], s.pitch());
            assert_eq!(t.bytes().unwrap(), s.file());
            // A server's own copy is taken as it is.
            let own = Arc::new(Track { path: "here".into(), ..(*t).clone() });
            assert_eq!(track(s, &[own]).unwrap().path.to_str(), Some("here"));
        }
        assert_eq!(size_of(&Track::none()), None);
    }

    #[test]
    fn seven_play_on_the_small_one() {
        let of = |n: usize| wanted(0, n);
        assert!((0..=7).all(|n| of(n) == Size::Small) && (8..=32).all(|n| of(n) == Size::Large));
        assert!((0..=32).all(|n| (wanted(1, n), wanted(2, n)) == (Size::Small, Size::Large)));
    }
}
