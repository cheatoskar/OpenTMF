//! Launcher texts. The launcher shows English only: the game's `.mo` catalogue covered
//! only some msgids, which mixed languages on one page. A full launcher translation can hook in at `t`.

/// The text of an English msgid (without a `|Context|` prefix).
pub fn t(msgid: &'static str) -> &'static str {
    strip_context(msgid)
}

/// Quality level names.
pub fn quality(q: tmf_ui::settings::Quality) -> &'static str {
    use crate::strings::graphics as S;
    use tmf_ui::settings::Quality;
    match q {
        Quality::Off => S::OFF(),
        Quality::Low => S::PRESET_LOW(),
        Quality::Medium => S::PRESET_MEDIUM(),
        Quality::High => S::PRESET_HIGH(),
    }
}

fn strip_context(t: &str) -> &str {
    match t.strip_prefix('|').and_then(|r| r.split_once('|')) {
        Some((_, text)) => text,
        None => t,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_prefix_is_never_shown() {
        assert_eq!(strip_context("|BackgroundQuality|Medium"), "Medium");
        assert_eq!(strip_context("Low"), "Low");
        assert_eq!(strip_context("|broken"), "|broken");
    }

    #[test]
    fn texts_stay_english() {
        assert_eq!(crate::strings::nav::PLAY(), "Play");
        assert_eq!(crate::strings::nav::CONTROLS(), "Inputs");
        assert_eq!(crate::strings::graphics::PRESET_MEDIUM(), "Medium");
    }
}
