//! The two pitches that come with the game: tracks of their own, a small and a large one.

/// As a setting: 0 = by the number of players, 1 = always the small one, 2 = always the large one.
pub const WORDS: [&str; 3] = ["auto", "small", "large"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    /// Up to 3 against 3.
    #[default]
    Small,
    /// 4 against 4 and 5 against 5.
    Large,
}

/// More players than this in a match need the large one.
pub const SMALL_MOST: usize = 6;

impl Size {
    pub const ALL: [Size; 2] = [Size::Small, Size::Large];

    pub fn for_players(n: usize) -> Size {
        if n > SMALL_MOST { Size::Large } else { Size::Small }
    }

    /// Across, along and the radius of the foot of the walls. The large one: 4.5 s from goal to goal at the speed of thrust,
    /// with 6300 m² for each of ten cars. The small one: as much room for each of six, which makes 3.5 s.
    pub fn pitch(self) -> [f32; 3] {
        match self {
            Size::Small => [160.0, 240.0, 8.0],
            Size::Large => [208.0, 304.0, 8.0],
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Size::Small => "OpenTMF Arena 3v3",
            Size::Large => "OpenTMF Arena 5v5",
        }
    }

    /// The challenge file.
    pub fn file(self) -> &'static [u8] {
        match self {
            Size::Small => include_bytes!("../../assets/OpenTMF-Arena-3v3.Challenge.Gbx"),
            Size::Large => include_bytes!("../../assets/OpenTMF-Arena-5v5.Challenge.Gbx"),
        }
    }
}

/// The setting in a file or on the network is a word.
pub(crate) mod word {
    use super::WORDS;
    use serde::{Deserialize, Deserializer, Serializer, de};

    pub fn serialize<S: Serializer>(v: &u8, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(WORDS[usize::from(*v).min(WORDS.len() - 1)])
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
        let w = String::deserialize(d)?;
        WORDS.iter().position(|k| *k == w).map(|i| i as u8).ok_or_else(|| de::Error::unknown_variant(&w, &WORDS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::options::FootballOptions;

    #[test]
    fn up_to_three_against_three_play_on_the_small_one() {
        let of = |n: usize| Size::for_players(n);
        assert!((0..=6).all(|n| of(n) == Size::Small) && (7..=10).all(|n| of(n) == Size::Large));
        let [s, l] = Size::ALL.map(Size::pitch);
        let room = |p: [f32; 3], cars: f32| p[0] * p[1] / cars;
        assert!((room(s, 6.0) / room(l, 10.0) - 1.0).abs() < 0.03);
    }

    #[test]
    fn the_setting_is_a_word() {
        for (i, w) in WORDS.iter().enumerate() {
            let o: FootballOptions = serde_json::from_str(&format!(r#"{{"arena":"{w}"}}"#)).unwrap();
            assert_eq!(usize::from(o.arena), i);
            assert!(serde_json::to_string(&o).unwrap().contains(&format!(r#""arena":"{w}""#)));
        }
        assert!(serde_json::from_str::<FootballOptions>(r#"{"arena":"huge"}"#).is_err());
        assert_eq!(serde_json::from_str::<FootballOptions>("{}").unwrap(), FootballOptions::default());
    }
}
