//! What the track of the current race says about the game modes (`tmf_modes::objects`). It lies in the track file itself;
//! for a track that is not saved yet, in a file of its own next to the settings, named by the track's uid.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use tmf_modes::objects::{self, Course};

static CURRENT: Mutex<Option<Arc<Course>>> = Mutex::new(None);
/// The scene of the current race has own blocks, whatever the text says.
static OWN_BLOCKS: AtomicBool = AtomicBool::new(false);

fn lock() -> MutexGuard<'static, Option<Arc<Course>>> {
    CURRENT.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads the course of the track that is about to be loaded. One that cannot be read is reported, and the track runs as
/// an ordinary one.
pub fn begin(track: Option<&Path>) -> Arc<Course> {
    let found = track.map(|t| crate::track3d::modes(t).map_or_else(|| read(t, tmf_paths::modes_dir().as_deref()), |c| Ok(Some(c)))).unwrap_or(Ok(None));
    let course = Arc::new(found.unwrap_or_else(|e| {
        eprintln!("Game modes of the track: {e}; it runs without them");
        None
    }).unwrap_or_default());
    *lock() = Some(course.clone());
    course
}

/// The course of a recorded race: what the track said when it was driven.
pub fn watch(text: &str) -> Arc<Course> {
    let course = Arc::new(Course::parse(text).unwrap_or_else(|e| {
        eprintln!("Game modes of the replay: {e}");
        Course::default()
    }));
    *lock() = Some(course.clone());
    course
}

/// Whether the track brings modes of its own; then nothing is left to choose.
pub fn brings_modes(track: &Path) -> bool {
    matches!(read(track, tmf_paths::modes_dir().as_deref()), Ok(Some(c)) if c.modes().next().is_some())
}

/// The modes a track, or that of a replay, asks for and that change its runs.
pub fn asked(track: &Path) -> Vec<String> {
    let course = read(track, tmf_paths::modes_dir().as_deref()).unwrap_or_default().unwrap_or_default();
    course.modes().filter(|m| crate::experiment::changes_runs(m)).map(str::to_string).collect()
}

/// Whether the track is made for two players or more.
pub fn is_for_two(track: &Path) -> bool {
    matches!(read(track, tmf_paths::modes_dir().as_deref()), Ok(Some(c)) if c.modes().any(|m| m == "coop"))
}

/// Whether the scene shows own blocks (`tmf_track3d::pieces`).
pub fn shows_own_blocks(scene: &tmf_scene::RenderScene) -> bool {
    scene.materials.iter().any(|m| m.source_path.starts_with(tmf_track3d::pieces::build::PREFIX))
}

/// Notes what the loaded track shows; see [`counts`].
pub fn loaded(scene: &tmf_scene::RenderScene) {
    OWN_BLOCKS.store(shows_own_blocks(scene), Ordering::Release);
}

/// Whether races here may become records and medals: the original game knows neither the modes nor own blocks.
pub fn counts() -> bool {
    !crate::experiment::any() && !current().own_blocks && !OWN_BLOCKS.load(Ordering::Acquire)
}

/// The same for a track that is raced in the puzzle editor, where the last race says nothing: by its file alone.
pub fn file_counts(track: &Path) -> bool {
    let own = std::fs::read(track).map(|f| tmf_editor::pieces_chunk::read(&f));
    let course = read(track, tmf_paths::modes_dir().as_deref()).unwrap_or_default().unwrap_or_default();
    matches!(own, Ok(Ok(None))) && !course.own_blocks && course.modes().next().is_none()
}

/// The course of the current race; empty for an ordinary track.
pub fn current() -> Arc<Course> {
    lock().clone().unwrap_or_default()
}

/// `dir`: where the files of unsaved tracks lie. The track's own text wins.
fn read(track: &Path, dir: Option<&Path>) -> Result<Option<Course>, String> {
    // A missing or foreign file is the loader's to report.
    let Ok(file) = std::fs::read(track) else { return Ok(None) };
    match tmf_editor::mode_chunk::read(&file) {
        Ok(Some(text)) => return Course::parse(&text).map(Some),
        Ok(None) => {}
        Err(e) => return Err(e.to_string()),
    }
    // Most players have no such folder: their tracks are not read twice.
    let Some(dir) = dir.filter(|d| d.is_dir()) else { return Ok(None) };
    let uid = tmf_editor::challenge::challenge_bytes(&file).and_then(|b| tmf_editor::Challenge::parse(&b)).map(|c| c.uid().to_string());
    uid.map_or(Ok(None), |uid| if objects::file_name(&uid).is_some() { objects::load(dir, &uid) } else { Ok(None) })
}

#[cfg(test)]
mod tests {
    use super::*;

    const UID: &str = "CourseTestTrack01";

    #[test]
    fn own_blocks_show_in_the_scene() {
        let mut s = tmf_scene::RenderScene::default();
        s.materials.push(tmf_scene::Material { source_path: "Stadium/Road".into(), ..Default::default() });
        assert!(!shows_own_blocks(&s));
        s.materials.push(tmf_scene::Material { source_path: tmf_track3d::pieces::build::PREFIX.into(), ..Default::default() });
        assert!(shows_own_blocks(&s));
    }

    fn track(text: Option<&str>) -> Vec<u8> {
        let mut c = tmf_editor::Map::new("Stadium", "Day", "Course", "tmnf-rust").challenge;
        c.ident.id = tmf_editor::ids::Ident::named(UID, "Stadium", "").id;
        c.set_mode_text(text).unwrap();
        c.write().unwrap()
    }

    #[test]
    fn the_track_brings_its_modes_and_a_local_file_fills_in() {
        let dir = std::env::temp_dir().join(format!("tmf-course-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.Challenge.Gbx");
        let modes = |c: Result<Option<Course>, String>| c.unwrap().map(|c| c.modes().collect::<Vec<_>>());

        std::fs::write(&file, track(None)).unwrap();
        assert_eq!(modes(read(&file, Some(&dir))), None);
        objects::save(&dir, UID, &Course::parse("opentmf-mode 1\nneeds firewater").unwrap()).unwrap();
        assert_eq!(modes(read(&file, Some(&dir))), Some(vec!["firewater"]));
        assert_eq!(modes(read(&file, None)), None);

        std::fs::write(&file, track(Some("opentmf-mode 1\nneeds coop\nitembox 1 2 3\n"))).unwrap();
        assert_eq!(modes(read(&file, Some(&dir))), Some(vec!["coop", "items"]), "the track itself wins");

        std::fs::write(&file, track(Some("opentmf-mode 7\n"))).unwrap();
        assert!(read(&file, Some(&dir)).unwrap_err().contains("newer version"));
        assert_eq!(modes(read(&dir.join("missing"), Some(&dir))), None);

        // Whatever was raced before.
        for (text, counts) in [(None, true), (Some("opentmf-mode 1\nground open\n"), true), (Some("opentmf-mode 1\nneeds coop\n"), false), (Some("opentmf-mode 1\nblocks own\n"), false)] {
            std::fs::write(&file, track(text)).unwrap();
            assert_eq!(file_counts(&file), counts, "{text:?}");
        }
        assert!(!file_counts(&dir.join("missing")));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
