//! Which track is played, known by its checksum: a challenge file, or a track made of a 3D model. The checksum of a
//! challenge is that of the file; of a 3D track that of its content, whatever it is packed in.

use crate::admin::MAX_UPLOAD;
use crate::crypto::{Hash, sha256};
use crate::game::{Modes, Needs};
use crate::identity::hex;
use crate::msg::{MAX_TITLE_BYTES, MAX_UID_BYTES};
use crate::name;
use std::path::{Path, PathBuf};
use tmf_modes::objects::Course;
use tmf_modes::portals;
use tmf_rules::match_rules::TrackInfo;
use tmf_rules::{ChallengeRules, GameMode};
use tmf_track3d::library::{Content, EXTENSION};

const MAX_CREDIT: usize = 300;

#[derive(Clone, Debug)]
pub struct Track {
    pub uid: String,
    pub sha256: Hash,
    pub title: String,
    pub info: TrackInfo,
    /// Item boxes, start places and what else a track says about the modes.
    pub course: Course,
    /// Made of a 3D model.
    pub model: bool,
    /// Author and licence of the model.
    pub credit: Option<String>,
    /// Of the file that is passed on.
    pub size: u64,
    pub path: PathBuf,
}

fn title(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_control()).take(MAX_TITLE_BYTES / 4).collect()
}

impl Track {
    /// In place of a track while a server has none to play; its empty UID tells a client.
    pub fn none() -> Track {
        Track { uid: String::new(), sha256: [0; 32], title: String::new(), info: TrackInfo { is_lap_race: false, nb_laps: 0, author_time_ms: 0 }, course: Course::default(), model: false, credit: None, size: 0, path: PathBuf::new() }
    }

    pub fn read(path: &Path) -> Result<Track, String> {
        let fail = |e: String| format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy());
        if is_model(path) {
            let content = Content::open(path).map_err(fail)?;
            let size = content.pack().map_err(fail)?.len() as u64;
            return Track::from_content(&content, size, path).map_err(fail);
        }
        let size = std::fs::metadata(path).map_err(|e| fail(e.to_string()))?.len();
        if size > MAX_UPLOAD as u64 {
            return Err(fail("too large for a track".into()));
        }
        let bytes = std::fs::read(path).map_err(|e| fail(e.to_string()))?;
        Track::from_challenge(&bytes, path).map_err(fail)
    }

    /// A file from somebody else, read in full; `path` is only noted.
    pub fn from_bytes(bytes: &[u8], path: &Path) -> Result<Track, String> {
        if bytes.starts_with(b"GBX") {
            Track::from_challenge(bytes, path)
        } else {
            // What is inside the zip counts, not what it claims.
            Track::from_content(&Content::unpack(bytes, 4 * MAX_UPLOAD as u64)?, bytes.len() as u64, path)
        }
    }

    fn from_challenge(bytes: &[u8], path: &Path) -> Result<Track, String> {
        let xml = tmf_rules::challenge_header_xml(bytes).map_err(|e| e.to_string())?;
        let rules = ChallengeRules::from_challenge_gbx(bytes).map_err(|e| e.to_string())?;
        if !matches!(rules.mode, GameMode::Race | GameMode::Puzzle) {
            return Err(format!("{} tracks are not ranked by time and cannot be played over the network yet", rules.mode.header_name()));
        }
        let uid = tmf_rules::header_uid(&xml).filter(|u| !u.is_empty() && u.len() <= MAX_UID_BYTES).ok_or("no usable track UID")?;
        let course = match tmf_editor::mode_chunk::read(bytes).map_err(|e| e.to_string())? {
            Some(text) => Course::parse(&text)?,
            None => Course::default(),
        };
        portals::parse(course.portals())?;
        Ok(Track {
            uid,
            sha256: sha256(bytes),
            // The name inside the track: a file name could tell something about its owner.
            title: title(&tmf_rules::header_name(&xml).unwrap_or_default()),
            info: TrackInfo { is_lap_race: rules.header_laps > 0, nb_laps: rules.header_laps, author_time_ms: rules.medals.author.unwrap_or(0) },
            course,
            model: false,
            credit: None,
            size: bytes.len() as u64,
            path: path.to_path_buf(),
        })
    }

    fn from_content(c: &Content, size: u64, path: &Path) -> Result<Track, String> {
        let sha256 = sha256(&[&(c.text.len() as u64).to_le_bytes(), c.text.as_bytes(), &c.model].concat());
        portals::parse(c.settings.modes.portals())?;
        Ok(Track {
            uid: format!("3d-{}", hex(&sha256[..16])),
            sha256,
            title: title(&c.settings.name),
            info: TrackInfo { is_lap_race: c.settings.laps > 1, nb_laps: if c.settings.laps > 1 { c.settings.laps } else { 0 }, author_time_ms: 0 },
            course: c.settings.modes.clone(),
            model: true,
            credit: c.settings.credit.as_deref().map(|t| t.chars().filter(|c| !c.is_control()).take(MAX_CREDIT).collect()).filter(|t: &String| !t.is_empty()),
            size,
            path: path.to_path_buf(),
        })
    }

    pub fn id(&self) -> String {
        hex(&self.sha256)
    }

    pub fn needs(&self) -> Needs<'_> {
        Needs { course: Some(&self.course), model: self.model }
    }

    pub fn needed_modes(&self) -> Modes {
        Modes::needed(&self.course)
    }

    /// Whether the file may go to other players. A model whose author is not named may not: nobody could tell under
    /// which licence it is.
    pub fn may_be_shared(&self) -> bool {
        self.size <= MAX_UPLOAD as u64 && (!self.model || self.credit.is_some())
    }

    /// The file as it is passed on; for [`Track::from_bytes`].
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        let bytes = if self.model { Content::open(&self.path)?.pack()? } else { std::fs::read(&self.path).map_err(|e| e.to_string())? };
        if bytes.len() > MAX_UPLOAD { Err("too large".into()) } else { Ok(bytes) }
    }

    /// Name on disk for a file from somebody else; nothing in it comes from them but letters and digits of the title.
    pub fn file_name(&self) -> String {
        let plain: String = name::clean_title(&self.title).chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let plain = plain.trim_matches('-');
        let ending = if self.model { EXTENSION } else { "Challenge.Gbx" };
        format!("{}{}{}.{ending}", plain, if plain.is_empty() { "" } else { "-" }, hex(&self.sha256[..6]))
    }
}

/// By its ending: a 3D track.
pub fn is_model(path: &Path) -> bool {
    path.is_dir() || path.extension().is_some_and(|e| [EXTENSION, "glb", "track3d"].iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// A track file by its name.
pub fn is_track(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    name.ends_with(".challenge.gbx") || name.ends_with(&format!(".{EXTENSION}"))
}

/// Whether the file is the track offered.
pub fn matches(path: &Path, sha256_of: &Hash) -> bool {
    if is_model(path) {
        return Track::read(path).is_ok_and(|t| t.sha256 == *sha256_of);
    }
    std::fs::metadata(path).is_ok_and(|m| m.len() <= MAX_UPLOAD as u64) && std::fs::read(path).is_ok_and(|b| sha256(&b) == *sha256_of)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn challenge(kind: &str) -> Vec<u8> {
        let xml = format!(r#"<header type="challenge"><ident uid="Uid_1" name="My Track" author="a"/><desc type="{kind}" nblaps="3"/><times bronze="3" silver="2" gold="1" authortime="60000" authorscore="0"/></header>"#);
        // Header, one node, no external references, and a body that is not packed and ends at once.
        let mut b = b"GBX\x06\x00BUUR".to_vec();
        b.extend(0x0304_3000u32.to_le_bytes());
        b.extend((8 + 4 + xml.len() as u32 + 4).to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(0x0304_3005u32.to_le_bytes());
        b.extend((xml.len() as u32 + 4).to_le_bytes());
        b.extend((xml.len() as u32).to_le_bytes());
        b.extend(xml.as_bytes());
        [1, 0, 0xFACA_DE01u32].iter().for_each(|v| b.extend(v.to_le_bytes()));
        b
    }

    #[test]
    fn a_track_is_known_by_uid_and_checksum() {
        let b = challenge("Race");
        let t = Track::from_bytes(&b, Path::new("x/private.Challenge.Gbx")).unwrap();
        assert_eq!((t.uid.as_str(), t.title.as_str(), t.sha256), ("Uid_1", "My Track", sha256(&b)));
        assert_eq!(t.info, TrackInfo { is_lap_race: true, nb_laps: 3, author_time_ms: 60_000 });
        assert!(t.may_be_shared() && t.course == Course::default());
        assert_eq!(t.file_name(), format!("My-Track-{}.Challenge.Gbx", &t.id()[..12]));
    }

    #[test]
    fn modes_without_a_ranking_by_time_are_refused() {
        assert!(Track::from_bytes(&challenge("Platform"), Path::new("x")).is_err());
        assert!(Track::from_bytes(b"no track", Path::new("x")).is_err());
    }

    #[test]
    fn a_model_without_an_author_stays_here() {
        let (model, mut settings) = tmf_track3d::circuit::build();
        let model = tmf_track3d::glb_write::write(&model).unwrap();
        let mut of = |credit: Option<&str>| {
            settings.credit = credit.map(Into::into);
            let c = Content { model: model.clone(), text: settings.to_string(), settings: settings.clone() };
            Track::from_bytes(&c.pack().unwrap(), Path::new("x")).unwrap()
        };
        let (named, unnamed) = (of(Some("Ring by Ann, CC-BY-4.0")), of(None));
        assert!(named.model && named.may_be_shared() && !unnamed.may_be_shared());
        assert!(named.sha256 != unnamed.sha256 && named.uid.len() <= MAX_UID_BYTES);
        assert!(named.file_name().ends_with(".otm3d"));
    }
}
