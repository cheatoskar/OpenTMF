//! What is new in this version, for the news on the start page.

use crate::widgets::Icon;

/// The version [`NEWS`] tells of, without a preview suffix. For a release set the number and the points together; until
/// then the new version has no news rather than old ones. The game's main menu has the same points (`start_pages.rs`).
pub const NEWS_OF: &str = "0.5.0";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Picture {
    /// `assets/addons/<id>.jpg`; own pictures only, none of the original game.
    Addon(&'static str),
    /// Drawn, where there is no picture.
    Icon(Icon),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub title: &'static str,
    /// One short sentence.
    pub text: &'static str,
    pub picture: Picture,
}

const fn point(title: &'static str, text: &'static str, picture: Picture) -> Point {
    Point { title, text, picture }
}

static NEWS: &[Point] = &[
    point("Car Football", "Two teams, one big ball, two goals: alone, in split screen and on servers.", Picture::Addon("football")),
    point("Portal campaign", "Tracks from easy to hard, over water, up towers and through gates.", Picture::Addon("portal")),
    point("Tracks that move", "Gates, platforms, jump plates and switches, placed in the editor.", Picture::Addon("machines")),
    point("Public servers", "Join from the list, race for places and vote for the next track.", Picture::Icon(Icon::Servers)),
    point("Eight ghosts at once", "Drop replays on the window to race them; all your tracks and medals in the launcher.", Picture::Icon(Icon::Track)),
];

/// Shown instead while no mod is on: only what is new in the plain game.
static PLAIN: &[Point] = &[
    point("Public servers", "Join from the list, race for places and vote for the next track.", Picture::Icon(Icon::Servers)),
    point("Eight ghosts at once", "Drop replays on the window to race them; all your tracks and medals in the launcher.", Picture::Icon(Icon::Track)),
    point("Videos of your replays", "The MediaTracker turns a clip with its cameras, effects and sounds into an MP4.", Picture::Icon(Icon::Play)),
    point("Splits and attempts", "Compare each checkpoint with your best run, and keep every attempt as a replay.", Picture::Icon(Icon::Check)),
];

/// The news of `version`, empty when it has none.
pub fn of(version: &str, with_mods: bool) -> &'static [Point] {
    match version.split(['-', '+']).next() == Some(NEWS_OF) {
        true if with_mods => NEWS,
        true => PLAIN,
        false => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_belong_to_their_version() {
        for (with_mods, list) in [(true, NEWS), (false, PLAIN)] {
            assert_eq!(of(NEWS_OF, with_mods), list);
            assert_eq!(of(&format!("{NEWS_OF}-beta.1"), with_mods), list);
            assert!(of("0.4", with_mods).is_empty() && of(&format!("{NEWS_OF}0"), with_mods).is_empty());
            assert!((3..=5).contains(&list.len()));
        }
        assert!(PLAIN.iter().all(|p| !matches!(p.picture, Picture::Addon(_))));
    }

    #[test]
    fn points_are_short_and_their_pictures_exist() {
        for p in NEWS.iter().chain(PLAIN) {
            assert!(p.title.len() <= 24 && p.text.len() <= 110, "{}", p.title);
            if let Picture::Addon(id) = p.picture {
                assert!(tmf_ui::addons::find(id).is_some(), "{id}");
            }
        }
    }
}
