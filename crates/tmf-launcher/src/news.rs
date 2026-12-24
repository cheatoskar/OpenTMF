//! What is new in this version, for the news on the start page.

use crate::widgets::Icon;

/// The version [`NEWS`] tells of, without a preview suffix. For a release set the number and the points together; until
/// then the new version has no news rather than old ones. The game's main menu has the same points (`start_pages.rs`).
pub const NEWS_OF: &str = "0.4.2";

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
    point("Kart Items reworked", "Hubcaps, banana peel, star and bomb, with pictures, 3D models and a warning sound.", Picture::Addon("kart")),
    point("Tracks for your cup", "Folders, search, sorting and a preview; change the order or take tracks out again.", Picture::Icon(Icon::Track)),
    point("Chat and votes", "On OpenTMF servers, with the menu on Escape and the race display of the original.", Picture::Icon(Icon::Servers)),
    point("One menu on Insert", "Mods, add-ons and graphics in one place, in the look of the launcher.", Picture::Icon(Icon::Controls)),
    point("Camera in loops", "Stays inside until the loop is done and changes in split screen too.", Picture::Icon(Icon::Graphics)),
];

/// The news of `version`, empty when it has none.
pub fn of(version: &str) -> &'static [Point] {
    if version.split(['-', '+']).next() == Some(NEWS_OF) { NEWS } else { &[] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_belong_to_their_version() {
        assert_eq!(of(NEWS_OF), NEWS);
        assert_eq!(of(&format!("{NEWS_OF}-beta.1")), NEWS);
        assert!(of("0.4").is_empty() && of(&format!("{NEWS_OF}0")).is_empty());
        assert!((3..=5).contains(&NEWS.len()));
    }

    #[test]
    fn points_are_short_and_their_pictures_exist() {
        for p in NEWS {
            assert!(p.title.len() <= 24 && p.text.len() <= 110, "{}", p.title);
            if let Picture::Addon(id) = p.picture {
                assert!(tmf_ui::addons::find(id).is_some(), "{id}");
            }
        }
    }
}
