//! Campaign progress of a profile: coppers for medals and tracks that open up.
//!
//! The unlock rule of the original: the first five tracks of a series are open, every further block of five opens
//! once all five tracks before it hold the series' target medal. Not covered: the medal-count unlocks of the
//! 13th track in Nations (25/50/80/120 medals), the action unlocks of tracks 14 and 15 (hotseat, buddy, editor) and
//! the Black series.
//!
//! The copper amounts are not in the data: the original takes them from the account zone (three values passed to
//! the medal-coppers dialog). [`copper_reward`] is our own rule (a share of the track's price).

use std::path::Path;

/// Medal numbers as `tmf_ui::Medal as u8`: 0 none, 1 bronze, 2 silver, 3 gold, 4 author.
pub const BRONZE: u8 = 1;
pub const SILVER: u8 = 2;
pub const GOLD: u8 = 3;

/// Medal the previous five tracks need for series `series` (0 White .. 4 Black).
pub fn target_medal(series: usize) -> u8 {
    match series {
        0 => BRONZE,
        1 | 2 => SILVER,
        _ => GOLD,
    }
}

/// Which tracks of a series are open, given the best medal on each (in track order).
pub fn unlocked(series: usize, medals: &[u8]) -> Vec<bool> {
    let need = target_medal(series);
    (0..medals.len())
        .map(|i| {
            let block = i / 5;
            block == 0 || medals[(block - 1) * 5..block * 5].iter().all(|&m| m >= need)
        })
        .collect()
}

/// Indices that are open with `after` but were not with `before`.
pub fn newly_unlocked(series: usize, before: &[u8], after: &[u8]) -> Vec<usize> {
    let (a, b) = (unlocked(series, before), unlocked(series, after));
    (0..after.len()).filter(|&i| b[i] && !a[i]).collect()
}

/// Coppers for reaching `medal` (BRONZE..=GOLD) on a track that costs `price`: a quarter, half and all of it.
/// Our rule, see the module comment.
pub fn copper_reward(price: u32, medal: u8) -> u32 {
    match medal {
        BRONZE => price / 4,
        SILVER => price / 2,
        GOLD => price,
        _ => 0,
    }
    .max(u32::from((BRONZE..=GOLD).contains(&medal)))
}

/// Key of a reward already paid out: track file and medal.
pub fn claim_key(track: &Path, medal: u8) -> String {
    let name = track.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    format!("{name}:{medal}")
}

/// Copper price from the track header (`<desc ... price="123"`), `None` for tracks without one.
pub fn track_price(track: &Path) -> Option<u32> {
    use std::io::Read;
    let mut head = Vec::new();
    std::fs::File::open(track).ok()?.take(16 * 1024).read_to_end(&mut head).ok()?;
    let at = head.windows(7).position(|w| w == b"price=\"")? + 7;
    let digits: String = head[at..].iter().take_while(|b| b.is_ascii_digit()).map(|&b| b as char).collect();
    digits.parse().ok()
}

/// Whether the track is one of the official campaigns' (`GameData\Tracks\Campaigns`): only they pay coppers.
pub fn is_campaign_track(track: &Path) -> bool {
    let parts: Vec<String> = track.components().map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase()).collect();
    parts.windows(2).any(|w| w[0] == "tracks" && w[1] == "campaigns")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_block_is_open_and_the_next_needs_five_target_medals() {
        let mut m = [0u8; 15];
        assert_eq!(unlocked(0, &m).iter().filter(|u| **u).count(), 5);
        m[..5].fill(BRONZE);
        assert_eq!(unlocked(0, &m).iter().filter(|u| **u).count(), 10);
        m[4] = 0;
        assert_eq!(unlocked(0, &m).iter().filter(|u| **u).count(), 5);
    }

    #[test]
    fn series_targets_follow_the_exe() {
        assert_eq!([0, 1, 2, 3, 4].map(target_medal), [BRONZE, SILVER, SILVER, GOLD, GOLD]);
        let mut m = [BRONZE; 15];
        assert_eq!(unlocked(1, &m).iter().filter(|u| **u).count(), 5);
        m[..5].fill(SILVER);
        assert_eq!(unlocked(1, &m).iter().filter(|u| **u).count(), 10);
    }

    #[test]
    fn the_run_that_completes_a_block_unlocks_the_next() {
        let mut before = [0u8; 15];
        before[..4].fill(BRONZE);
        let mut after = before;
        after[4] = BRONZE;
        assert_eq!(newly_unlocked(0, &before, &after), [5, 6, 7, 8, 9]);
        assert!(newly_unlocked(0, &after, &after).is_empty());
    }

    #[test]
    fn coppers_grow_with_the_medal_and_are_never_zero() {
        assert_eq!([BRONZE, SILVER, GOLD].map(|m| copper_reward(100, m)), [25, 50, 100]);
        assert_eq!(copper_reward(2, BRONZE), 1);
        assert_eq!(copper_reward(100, 4), 0);
    }

    #[test]
    fn campaign_paths_and_claim_keys() {
        assert!(is_campaign_track(Path::new("C:/Game/GameData/Tracks/Campaigns/Nations/White/A01-Race.Challenge.Gbx")));
        assert!(!is_campaign_track(Path::new("C:/Docs/TrackMania/Tracks/Challenges/My/A01.Challenge.Gbx")));
        assert_eq!(claim_key(Path::new("x/A01-Race.Challenge.Gbx"), 2), "a01-race.challenge.gbx:2");
    }
}
