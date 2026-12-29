//! A replay with a changed MediaTracker clip stays a valid replay: it parses, the clip reads back unchanged, and the
//! physics is untouched (C15 still finishes in 48690 ms). Needs the TMUF packs and `testdata/C15-Speed_4869.Replay.Gbx`.
//! Run with `cargo test -p tmf-replay --test clip_write -- --ignored`.

use std::path::PathBuf;

use tmf_gbx::mediatracker::{Block, Clip};
use tmf_media::edit::{BlockKind, add_block, add_track, new_block};
use tmf_replay::ReplayFile;
use tmf_replay::clip::{read_clip, with_clip};
use tmf_replay::gbx::Container;

const FINISH_MS: u32 = 48_690;

fn packs() -> PathBuf {
    tmf_paths::find_packs(None).expect("packs missing (set TMF_PACKS)")
}

fn c15() -> (PathBuf, Vec<u8>) {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/C15-Speed_4869.Replay.Gbx");
    let bytes = std::fs::read(&p).expect("test replay missing");
    (p, bytes)
}

fn campaign_files(ext: &str) -> Vec<PathBuf> {
    fn walk(dir: &std::path::Path, ext: &str, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, ext, out);
            } else if p.to_string_lossy().to_ascii_lowercase().ends_with(ext) {
                out.push(p);
            }
        }
    }
    let mut v = Vec::new();
    walk(&tmf_paths::game_dir_of(&packs()).join("GameData").join("Tracks"), ext, &mut v);
    v.sort();
    v
}

/// The intro clip of the first campaign challenge that has one, edited the way the replay editor does.
fn edited_clip() -> Clip {
    let intro = campaign_files(".challenge.gbx")
        .iter()
        .find_map(|f| tmf_gbx::media_clips(&std::fs::read(f).ok()?).ok()?.intro)
        .expect("a campaign intro");
    let mut clip = intro;
    let t = add_track(&mut clip, "Replay editor");
    add_block(&mut clip, t, new_block(BlockKind::Text, 1.0, 3.0));
    add_block(&mut clip, t, new_block(BlockKind::Bloom, 0.0, 5.0));
    add_block(&mut clip, t, new_block(BlockKind::CameraGame, 2.0, 4.0));
    add_block(&mut clip, t, Block::Ghost { start: 0.0, end: 10.0, ghost_node: 1, inline: false, offset: 0.0, ghost_raw: Vec::new() });
    clip
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tmf-clip-write-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

#[test]
#[ignore = "needs packs, test replay and the physics DLL"]
fn replay_with_changed_clip_keeps_its_physics() {
    let (_, original) = c15();
    assert_eq!(read_clip(&original).unwrap(), None, "the game's replay has no clip");
    let clip = edited_clip();
    let bytes = with_clip(&original, Some(&clip)).unwrap();
    let path = temp("C15-with-clip.Replay.Gbx");
    std::fs::write(&path, &bytes).unwrap();

    // Clip data are the same after reading the file again, also through the generic clip reader.
    assert_eq!(read_clip(&bytes).unwrap().as_ref(), Some(&clip));
    assert_eq!(tmf_gbx::media_clips(&bytes).unwrap().replay.as_ref(), Some(&clip));

    // The rest of the replay is unchanged.
    let (a, b) = (ReplayFile::parse(&original).unwrap(), ReplayFile::parse(&bytes).unwrap());
    assert_eq!(a.embedded_map, b.embedded_map);
    assert_eq!(a.info, b.info);
    assert_eq!(a.ghost.race_time_ms, b.ghost.race_time_ms);
    assert_eq!(a.ghost.checkpoints, b.ghost.checkpoints);
    assert_eq!(a.ghost.inputs.as_ref().map(|i| i.events.len()), b.ghost.inputs.as_ref().map(|i| i.events.len()));
    let (ca, cb) = (Container::parse(&original).unwrap(), Container::parse(&bytes).unwrap());
    let keep = ca.body.len() - 8;
    assert_eq!(ca.body[..keep], cb.body[..keep]);

    // Physics: FV still reproduces the recorded time.
    let outcome = tmf_replay::roundtrip::simulate(&packs(), &path).unwrap();
    assert_eq!(outcome.finish_ms, Some(FINISH_MS));

    // Writing the clip that was read gives an identical file; removing it restores the original body.
    let again = with_clip(&bytes, read_clip(&bytes).unwrap().as_ref()).unwrap();
    assert_eq!(Container::parse(&again).unwrap().body, cb.body);
    let removed = with_clip(&bytes, None).unwrap();
    assert_eq!(Container::parse(&removed).unwrap().body, ca.body);
}

/// All campaign replays (446, some installs have fewer): the clip chunk is found, a clip can be written into each and
/// reads back. The one with a clip in the chunk of older game versions stays as it is.
#[test]
#[ignore = "needs the TMUF game data"]
fn campaign_replays_take_a_clip() {
    let clip = edited_clip();
    let files = campaign_files(".replay.gbx");
    assert!(files.len() > 350, "{} replays", files.len());
    let (mut with_own_clip, mut done, mut old_format, mut refused) = (0, 0, 0, Vec::new());
    for f in &files {
        let bytes = std::fs::read(f).unwrap();
        let before = ReplayFile::parse(&bytes).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        let old = before.body_chunk_ids.last() == Some(&0x0309_3004);
        old_format += usize::from(old);
        // The old clip chunk 0x0309300C with a node instead of null.
        let own = [0x0Cu8, 0xF0, 0x03, 0x24, 5, 0, 0, 0];
        if old && before.body_tail.windows(8).any(|w| w == own) {
            assert!(read_clip(&bytes).unwrap().is_none() && with_clip(&bytes, Some(&clip)).is_err(), "{}", f.display());
            refused.push(f.file_name().unwrap().to_owned());
            continue;
        }
        let existing = read_clip(&bytes).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        with_own_clip += usize::from(existing.is_some());
        let out = with_clip(&bytes, Some(&clip)).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        assert_eq!(read_clip(&out).unwrap().as_ref(), Some(&clip), "{}", f.display());
        let parsed = ReplayFile::parse(&out).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        assert_eq!(parsed.ghost.race_time_ms, before.ghost.race_time_ms);
        assert_eq!(parsed.ghost.checkpoints, before.ghost.checkpoints);
        // Track and ghosts are the same bytes.
        let (a, b) = (Container::parse(&bytes).unwrap(), Container::parse(&out).unwrap());
        let ghosts = a.body.len() - before.body_tail.len();
        assert!(a.body[..ghosts] == b.body[..ghosts] && a.header_chunks == b.header_chunks, "{}", f.display());
        assert!(with_clip(&out, Some(&clip)).unwrap() == out, "{}: saving again changes nothing", f.display());
        // The embedded challenge keeps its own intro and in-game clips.
        let (m0, m1) = (tmf_gbx::media_clips(&bytes).unwrap(), tmf_gbx::media_clips(&out).unwrap());
        assert_eq!(m0.intro, m1.intro, "{}", f.display());
        assert_eq!(m0.in_game, m1.in_game, "{}", f.display());
        done += 1;
    }
    assert!(done > 250, "only {done} replays took a clip");
    println!("{} replays: {done} took a clip, {old_format} of an older format, {with_own_clip} had a clip of their own, not written: {refused:?}", files.len());
    assert!(refused.len() <= 1);
}
