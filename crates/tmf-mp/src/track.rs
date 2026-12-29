//! Which track is played, known by its checksum: a challenge file, or a track made of a 3D model. The checksum of a
//! challenge is that of the file; of a 3D track that of its content, whatever it is packed in.

use crate::admin::MAX_UPLOAD;
use crate::crypto::{Hash, sha256};
use crate::details::ENVIRONMENTS;
use crate::game::{Modes, Needs};
use crate::identity::{hex, unhex};
use crate::msg::{MAX_TITLE_BYTES, MAX_UID_BYTES};
use crate::name;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tmf_modes::objects::Course;
use tmf_modes::portals;
use tmf_rules::match_rules::TrackInfo;
use tmf_rules::{ChallengeRules, GameMode};
use tmf_track3d::library::{Content, EXTENSION};

const MAX_CREDIT: usize = 300;
/// The picture lies in the header, at the start of the file.
const MAX_HEADER: u64 = 1024 * 1024;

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
    /// Author and licence of the model, or of all own blocks; `None`: at least one of them has none.
    pub credit: Option<String>,
    pub gold_ms: Option<u32>,
    /// Place in [`ENVIRONMENTS`].
    pub environment: Option<u8>,
    /// Of the file that is passed on.
    pub size: u64,
    pub path: PathBuf,
}

/// Held while an uploaded file is read.
static UPLOAD: Mutex<()> = Mutex::new(());

fn title(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_control()).take(MAX_TITLE_BYTES / 4).collect()
}

/// Checks the own blocks of a track as far as possible without the physics; `Some`: it has some, with who made them.
fn own_blocks(bytes: &[u8]) -> Result<Option<Option<String>>, String> {
    use tmf_track3d::pieces::{build, pack};
    let Some(data) = tmf_editor::pieces_chunk::read(bytes).map_err(|e| e.to_string())? else { return Ok(None) };
    let pieces = pack::read(&data).map_err(|e| e.to_string())?;
    // Blocks of the game are only named; who has the game checks them.
    let pieces = pieces.without_game_blocks();
    let used = pieces.used();
    let shapes = build::shapes(&used).map_err(|e| e.to_string())?;
    build::check(&used, &shapes).map_err(|e| e.to_string())?;
    Ok(Some(credits(pieces.models.iter().map(|m| (m.name.as_str(), m.credit.as_deref())))))
}

/// One line for all models, each author once; `None` as soon as one is not named.
fn credits<'a>(all: impl Iterator<Item = (&'a str, Option<&'a str>)>) -> Option<String> {
    let mut lines: Vec<&str> = all.map(|(_, c)| c.filter(|c| !c.trim().is_empty())).collect::<Option<_>>()?;
    lines.sort_unstable();
    lines.dedup();
    if lines.is_empty() {
        return Some("TrackMania".into());
    }
    let line: String = lines.join("; ").chars().filter(|c| !c.is_control()).collect();
    if line.chars().count() <= MAX_CREDIT {
        return Some(line);
    }
    // The rest is in the models themselves, which travel with the track.
    Some(line.chars().take(MAX_CREDIT - 4).chain(" ...".chars()).collect())
}

impl Track {
    /// In place of a track while a server has none to play; its empty UID tells a client.
    pub fn none() -> Track {
        let info = TrackInfo { is_lap_race: false, nb_laps: 0, author_time_ms: 0 };
        Track { uid: String::new(), sha256: [0; 32], title: String::new(), info, course: Course::default(), model: false, credit: None, gold_ms: None, environment: None, size: 0, path: PathBuf::new() }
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

    /// [`Track::from_bytes`] for a file that was uploaded: one at a time, as each may need a lot of memory.
    pub fn from_upload(bytes: &[u8]) -> Result<Track, String> {
        let _one = UPLOAD.lock().unwrap_or_else(|e| e.into_inner());
        Track::from_bytes(bytes, Path::new(""))
    }

    fn from_challenge(bytes: &[u8], path: &Path) -> Result<Track, String> {
        let xml = tmf_rules::challenge_header_xml(bytes).map_err(|e| e.to_string())?;
        let rules = ChallengeRules::from_challenge_gbx(bytes).map_err(|e| e.to_string())?;
        if !matches!(rules.mode, GameMode::Race | GameMode::Puzzle) {
            return Err(format!("{} tracks are not ranked by time and cannot be played over the network yet", rules.mode.header_name()));
        }
        let uid = tmf_rules::header_uid(&xml).filter(|u| !u.is_empty() && u.len() <= MAX_UID_BYTES).ok_or("no usable track UID")?;
        let mut course = match tmf_editor::mode_chunk::read(bytes).map_err(|e| e.to_string())? {
            Some(text) => Course::parse(&text)?,
            None => Course::default(),
        };
        let own = own_blocks(bytes)?;
        // Whatever the text says: clients without them would drive through holes.
        course.own_blocks = own.is_some();
        portals::parse(course.portals())?;
        let environment = tmf_rules::header_environment(&xml).map(|e| match e.as_str() {
            "Desert" => "Speed".into(),
            "Snow" => "Alpine".into(),
            _ => e,
        });
        Ok(Track {
            uid,
            sha256: sha256(bytes),
            // The name inside the track: a file name could tell something about its owner.
            title: title(&tmf_rules::header_name(&xml).unwrap_or_default()),
            info: TrackInfo { is_lap_race: rules.header_laps > 0, nb_laps: rules.header_laps, author_time_ms: rules.medals.author.unwrap_or(0) },
            course,
            model: false,
            credit: own.flatten(),
            gold_ms: rules.medals.gold.filter(|t| *t > 0),
            environment: environment.and_then(|e| ENVIRONMENTS.iter().position(|n| *n == e)).map(|i| i as u8),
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
            gold_ms: None,
            environment: None,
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
        self.kept_back().is_none()
    }

    /// Why the file may not go to other players.
    pub fn kept_back(&self) -> Option<&'static str> {
        if self.size > MAX_UPLOAD as u64 {
            Some("the file is too large")
        } else {
            ((self.model || self.course.own_blocks) && self.credit.is_none()).then_some("a model names no author")
        }
    }

    /// The file as it is passed on; for [`Track::from_bytes`].
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        let bytes = if self.model { Content::open(&self.path)?.pack()? } else { std::fs::read(&self.path).map_err(|e| e.to_string())? };
        if bytes.len() > MAX_UPLOAD { Err("too large".into()) } else { Ok(bytes) }
    }

    /// The picture in the file, a JPEG stored upside down; `None` for models and for tracks without one.
    pub fn picture(path: &Path) -> Option<Vec<u8>> {
        if is_model(path) {
            return None;
        }
        let mut head = Vec::new();
        std::fs::File::open(path).ok()?.take(MAX_HEADER).read_to_end(&mut head).ok()?;
        tmf_rules::challenge_picture(&head).map(<[u8]>::to_vec)
    }

    /// Name on disk for a file from somebody else; nothing in it comes from them but letters and digits of the title.
    pub fn file_name(&self) -> String {
        let plain: String = name::clean_title(&self.title).chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        let plain = plain.trim_matches('-');
        let ending = if self.model { EXTENSION } else { "Challenge.Gbx" };
        format!("{}{}{}.{ending}", plain, if plain.is_empty() { "" } else { "-" }, hex(&self.sha256[..6]))
    }
}

/// The other way round of [`Track::id`].
pub(crate) fn checksum(id: &str) -> Option<Hash> {
    unhex(id).map(|h| *h)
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
        named(kind, "My Track")
    }

    fn named(kind: &str, name: &str) -> Vec<u8> {
        let xml = format!(r#"<header type="challenge"><ident uid="Uid_1" name="{name}" author="a"/><desc envir="Desert" type="{kind}" nblaps="3"/><times bronze="3" silver="2" gold="1" authortime="60000" authorscore="0"/></header>"#);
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
        assert_eq!((t.gold_ms, t.environment.map(|e| ENVIRONMENTS[usize::from(e)])), (Some(1), Some("Speed")));
        assert!(t.may_be_shared() && t.course == Course::default());
        assert_eq!(t.file_name(), format!("My-Track-{}.Challenge.Gbx", &t.id()[..12]));
    }

    #[test]
    fn uploads_are_read_one_at_a_time() {
        let other = UPLOAD.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || tx.send(Track::from_upload(&challenge("Race")).is_ok()));
        assert!(rx.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "read beside another one");
        drop(other);
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(20)), Ok(true));
        reader.join().unwrap().unwrap();
    }

    #[test]
    fn a_title_is_read_as_it_was_written() {
        let title = |n: &str| Track::from_bytes(&named("Race", n), Path::new("x")).unwrap().title;
        assert_eq!(title("A &amp; B"), "A & B");
        assert_eq!(title("Sunset &lt;b&gt;Jump&lt;/b&gt;&#10;"), "Sunset <b>Jump</b>");
    }

    #[test]
    fn modes_without_a_ranking_by_time_are_refused() {
        assert!(Track::from_bytes(&challenge("Platform"), Path::new("x")).is_err());
        assert!(Track::from_bytes(b"no track", Path::new("x")).is_err());
    }

    #[test]
    fn own_blocks_are_told_checked_and_need_an_author() {
        use tmf_track3d::pieces::{GameBlock, ModelFile, Piece, Pieces, pack};
        let (circuit, _) = tmf_track3d::circuit::build();
        let small = tmf_track3d::model::Model { parts: circuit.parts[..1].to_vec(), ..circuit };
        let model = ModelFile::new("ramp", tmf_track3d::glb_write::write(&small).unwrap()).unwrap();
        let block = ModelFile::of_block(&GameBlock { environment: "Stadium".into(), name: "StadiumRoadMain".into(), variant: 0, ground: false });
        let file = |models: Vec<ModelFile>| {
            let list = (0..models.len()).map(|model| Piece { model, pose: Default::default(), ground: Default::default() }).collect();
            let data = pack::write(&Pieces { models: models.into_iter().map(Into::into).collect(), list }).unwrap();
            let mut m = tmf_editor::Map::new("Stadium", "Day", "Own", "ann");
            m.challenge.set_pieces(data).unwrap();
            m.challenge.xml = tmf_editor::map::header_xml(&m.challenge);
            m.to_bytes().unwrap()
        };
        let track = |b: &[u8]| Track::from_bytes(b, Path::new("x"));
        let plain = track(&file(vec![])).unwrap();
        assert!(plain.may_be_shared() && !plain.course.own_blocks && plain.credit.is_none());
        let unnamed = track(&file(vec![model.credited("")])).unwrap();
        assert!(unnamed.course.own_blocks && !unnamed.may_be_shared() && !unnamed.model);
        let named = track(&file(vec![model.credited("Ann, CC0"), block])).unwrap();
        assert!(named.may_be_shared());
        assert_eq!(named.credit.as_deref(), Some("Ann, CC0"));
        // Nothing but blocks of the game: there is no author to name.
        let block = ModelFile::of_block(&GameBlock { environment: "Stadium".into(), name: "StadiumRoadMain".into(), variant: 0, ground: false });
        assert!(track(&file(vec![block])).unwrap().may_be_shared());
        let mut m = tmf_editor::Map::new("Stadium", "Day", "Own", "ann");
        m.challenge.xml = tmf_editor::map::header_xml(&m.challenge);
        m.challenge.set_pieces(Some(b"opentmf-blocks\x01\x00\x05\x00".to_vec())).unwrap();
        assert!(track(&m.to_bytes().unwrap()).unwrap_err().contains("damaged"));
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
