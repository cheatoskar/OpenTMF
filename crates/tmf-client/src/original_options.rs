//! Options of the original's pages that the client has no effect for yet but must keep (`key=value` lines in the
//! settings folder, next to `settings.toml`, which belongs to the launcher). Read by the original menus only.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct OriginalOptions {
    /// Rumble intensity of `FrameDialogInputSettings`, 0..1.
    pub rumble: f32,
}

impl Default for OriginalOptions {
    fn default() -> Self {
        OriginalOptions { rumble: 1.0 }
    }
}

impl OriginalOptions {
    pub fn path() -> Option<PathBuf> {
        tmf_paths::settings_file().and_then(|p| p.parent().map(|d| d.join("original-options.txt")))
    }

    pub fn parse(text: &str) -> OriginalOptions {
        let mut o = OriginalOptions::default();
        for line in text.lines() {
            if let Some(("rumble", v)) = line.split_once('=')
                && let Ok(v) = v.trim().parse::<f32>()
                && v.is_finite()
            {
                o.rumble = v.clamp(0.0, 1.0);
            }
        }
        o
    }

    pub fn load(path: &Path) -> OriginalOptions {
        std::fs::read_to_string(path).map(|t| Self::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(path, format!("rumble={:.3}\n", self.rumble))
    }
}

/// Rows per page of the display dialog's resolution list (`GridResolution` of `FrameDialogGraphicSettings`);
/// reference `28-optionen-monitor.png` shows 15 rows, "640 x 480" to "1440 x 1080", with pager "1 / 2".
pub const RESOLUTION_PAGE: usize = 15;

/// The monitor's video modes as the original lists them: every size once (refresh rates and depths collapse),
/// ascending by width, then height, no lower bound (the reference starts at 640 x 480).
pub fn display_modes(raw: impl IntoIterator<Item = [u32; 2]>) -> Vec<[u32; 2]> {
    let mut v: Vec<[u32; 2]> = raw.into_iter().filter(|r| r[0] > 0 && r[1] > 0).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// Entry text of a mode, spaced as in the reference ("1280 x 720").
pub fn mode_label(r: [u32; 2]) -> String {
    format!("{} x {}", r[0], r[1])
}

/// Number of resolution pages (at least 1).
pub fn mode_pages(count: usize) -> usize {
    count.div_ceil(RESOLUTION_PAGE).max(1)
}

/// Modes of page `page` (0-based, clamped to the last page).
pub fn mode_page(modes: &[[u32; 2]], page: usize) -> &[[u32; 2]] {
    let start = page.min(mode_pages(modes.len()) - 1) * RESOLUTION_PAGE;
    &modes[start.min(modes.len())..(start + RESOLUTION_PAGE).min(modes.len())]
}

/// Page and row of the mode in use, if the list has it.
pub fn current_mode(modes: &[[u32; 2]], current: [u32; 2]) -> Option<(usize, usize)> {
    modes.iter().position(|r| *r == current).map(|i| (i / RESOLUTION_PAGE, i % RESOLUTION_PAGE))
}

/// Antialiasing entries for the device's sample counts (the original lists
/// only what the device supports: the reference shows None, 2x, 4x, 8x though the original also names 6 and 16).
pub fn antialias_names(levels: &[u8]) -> Vec<&'static str> {
    levels
        .iter()
        .filter_map(|l| match l {
            1 => Some("|Antialiasing|None"),
            2 => Some("|Antialiasing| 2 samples"),
            4 => Some("|Antialiasing| 4 samples"),
            6 => Some("|Antialiasing| 6 samples"),
            8 => Some("|Antialiasing| 8 samples"),
            16 => Some("|Antialiasing|16 samples"),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_sorted_deduplicated_and_paged_like_the_reference() {
        // The 15 sizes of the reference's first page plus a second page, shuffled and with refresh-rate duplicates.
        let page1 = [
            [640, 480], [720, 480], [720, 576], [800, 600], [1024, 768], [1152, 864], [1176, 664], [1280, 720],
            [1280, 768], [1280, 800], [1280, 960], [1280, 1024], [1360, 768], [1366, 768], [1440, 1080],
        ];
        let mut raw: Vec<[u32; 2]> = page1.iter().rev().copied().collect();
        raw.extend([[1920, 1080], [1600, 900], [1920, 1080], [640, 480], [0, 0]]);
        let modes = display_modes(raw);
        assert_eq!(modes.len(), 17);
        assert_eq!(mode_pages(modes.len()), 2);
        assert_eq!(mode_page(&modes, 0), &page1[..]);
        assert_eq!(mode_page(&modes, 1), &[[1600, 900], [1920, 1080]]);
        assert_eq!(mode_page(&modes, 9), &[[1600, 900], [1920, 1080]]);
        assert_eq!(mode_label(modes[0]), "640 x 480");
        assert_eq!(current_mode(&modes, [1920, 1080]), Some((1, 1)));
        assert_eq!(current_mode(&modes, [1080, 607]), None);
        assert_eq!(mode_pages(0), 1);
        assert!(mode_page(&[], 0).is_empty());
    }

    #[test]
    fn antialias_list_follows_device_levels() {
        assert_eq!(antialias_names(&[1, 2, 4, 8]), ["|Antialiasing|None", "|Antialiasing| 2 samples", "|Antialiasing| 4 samples", "|Antialiasing| 8 samples"]);
        assert_eq!(antialias_names(&[1, 4]), ["|Antialiasing|None", "|Antialiasing| 4 samples"]);
    }

    #[test]
    fn round_trip_and_bad_input() {
        assert_eq!(OriginalOptions::parse("rumble=0.25\n").rumble, 0.25);
        assert_eq!(OriginalOptions::parse("rumble=7").rumble, 1.0);
        assert_eq!(OriginalOptions::parse("rumble=nan\nx=1").rumble, 1.0);
        assert_eq!(OriginalOptions::parse("").rumble, 1.0);
    }
}
