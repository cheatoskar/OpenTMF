use std::path::PathBuf;

use tmf_editor::challenge::{Block, Challenge, Dir, flags};
use tmf_editor::ids::IdTable;
use tmf_editor::map::RoadShape;
use tmf_editor::{BlockCatalog, Error, Map};
use tmf_replay::gbx::{Id, Reader, Writer};

#[test]
fn lookback_keeps_ids_and_plain_strings_apart() {
    let mut t = IdTable::default();
    let mut w = Writer::new();
    let name = Id::Name("Nadeo".into());
    t.write(&mut w, &name, false);
    t.write(&mut w, &name, true);
    t.write(&mut w, &name, false);
    t.write(&mut w, &name, true);
    assert_eq!(t.entries.len(), 2);
    let mut back = IdTable::default();
    let mut r = Reader::new(&w.out);
    let got: Vec<_> = (0..4).map(|_| back.read(&mut r).unwrap()).collect();
    assert_eq!(got, vec![(name.clone(), false), (name.clone(), true), (name.clone(), false), (name, true)]);
    assert_eq!(back, t);
}

#[test]
fn road_shapes_cover_every_neighbour_set() {
    for world in 0u8..16 {
        let (shape, dir) = RoadShape::for_connections(world);
        assert_eq!(shape.world_mask(dir), world, "mask {world:04b}");
    }
    assert_eq!(RoadShape::for_connections(0b0101).0, RoadShape::Straight);
}

#[test]
fn empty_map_round_trip() {
    let mut map = Map::new("Stadium", "Day", "Empty", "tmnf-rust");
    map.challenge.blocks.push(Block::new("StadiumRoadMain", [3, 1, 4], Dir::East, flags::GROUND | 3));
    let bytes = map.to_bytes().unwrap();
    let back = Challenge::parse(&bytes).unwrap();
    assert_eq!(back, map.challenge);
    assert_eq!(back.write().unwrap(), bytes);
}

fn packs() -> tmf_pak::PackSet {
    let dir = tmf_paths::find_packs(None).expect("TrackMania packs folder");
    tmf_pak::PackSet::open(&dir).expect("open packs")
}

fn testdata(name: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata").join(name);
    let file = std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    tmf_editor::challenge::challenge_bytes(&file).unwrap()
}

#[test]
#[ignore = "needs the game packs"]
fn stadium_catalog() {
    let cat = BlockCatalog::load(&packs(), Some("Stadium")).unwrap();
    assert!(cat.blocks.len() >= 300, "{} block infos", cat.blocks.len());
    let start = cat.get("StadiumRoadMainStartLine").unwrap();
    assert_eq!(start.waypoint, tmf_editor::WaypointType::Start);
    assert_eq!(start.folder, "RoadMain/Race/");
    assert_eq!(cat.get("StadiumRoadMain").unwrap().size(true), [1, 1, 1]);
}

#[test]
#[ignore = "needs testdata/C15-Speed_4869.Replay.Gbx"]
fn campaign_map_round_trip_and_edits() {
    let bytes = testdata("C15-Speed_4869.Replay.Gbx");
    let ch = Challenge::parse(&bytes).unwrap();
    assert!(ch.tail.is_some(), "C15 carries MediaTracker clips");
    let written = ch.write().unwrap();
    assert_eq!(Challenge::parse(&written).unwrap(), ch);

    let cat = BlockCatalog::load(&packs(), Some("Stadium")).unwrap();
    let mut map = Map::from_challenge(ch.clone());
    assert!(map.is_complete(&cat));

    // Removing a block keeps the MediaTracker data (free placeholder entries keep the ids alive).
    let i = map.blocks().iter().position(|b| b.name == "StadiumRoadMain").unwrap();
    map.remove(i);
    let edited = map.to_bytes().unwrap();
    let back = Challenge::parse(&edited).unwrap();
    assert!(back.tail.is_some());
    assert_eq!(back.blocks.iter().filter(|b| !b.is_free()).count(), map.blocks().len());

    // A block name the tail's lookback table does not know cannot be added with the tail.
    let unused = cat.blocks.keys().find(|n| !ch.blocks.iter().any(|b| &b.name == *n)).unwrap();
    map.challenge.blocks.push(Block::new(unused, [0, 20, 0], Dir::North, 0));
    assert_eq!(map.to_bytes(), Err(Error::TailInvalidated));
    map.challenge.drop_media_tracker();
    let back = Challenge::parse(&map.to_bytes().unwrap()).unwrap();
    assert!(back.tail.is_none());
    assert_eq!(back.blocks.len(), map.blocks().len());
}

#[test]
#[ignore = "needs the game packs"]
fn programmatic_track_is_complete() {
    let cat = BlockCatalog::load(&packs(), Some("Stadium")).unwrap();
    let map = tmf_editor::demo::straight_track(&cat, 3).unwrap();
    assert!(map.validate(&cat).is_empty());
    let bytes = map.to_bytes().unwrap();
    assert_eq!(Challenge::parse(&bytes).unwrap(), map.challenge);
}

fn campaign_maps(sub: &str) -> Vec<PathBuf> {
    fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.to_string_lossy().to_ascii_lowercase().ends_with(".challenge.gbx") {
                out.push(p);
            }
        }
    }
    let Some(packs) = tmf_paths::find_packs(None) else { return Vec::new() };
    let mut out = Vec::new();
    walk(&tmf_paths::game_dir_of(&packs).join("GameData/Tracks/Campaigns").join(sub), &mut out);
    out.sort();
    out
}

/// Every United race campaign map parses (TMU-era node classes, null skin nodes) and writes back
/// the same header chunks and decoded body.
#[test]
#[ignore = "needs the game install"]
fn united_campaign_maps_round_trip() {
    let maps = campaign_maps(&std::env::var("CAMPAIGN_DIR").unwrap_or_else(|_| "United/Race".into()));
    assert!(!maps.is_empty());
    let (mut identical, mut same, mut same_body, mut same_headers, mut failed) = (0, 0, 0, 0, Vec::new());
    for p in &maps {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(p).unwrap();
        let ch = match Challenge::parse(&bytes) {
            Ok(c) => c,
            Err(e) => {
                failed.push(format!("{name}: {e}"));
                continue;
            }
        };
        let written = match ch.write() {
            Ok(w) => w,
            Err(e) => {
                failed.push(format!("{name}: write: {e}"));
                continue;
            }
        };
        let (a, b) = (tmf_replay::gbx::Container::parse(&bytes).unwrap(), tmf_replay::gbx::Container::parse(&written).unwrap());
        if a.body == b.body {
            same_body += 1;
        } else if std::env::var_os("ROUND_TRIP_DIFF").is_some() {
            let at = a.body.iter().zip(&b.body).position(|(x, y)| x != y).unwrap_or(a.body.len().min(b.body.len()));
            eprintln!("  {name}: body differs at {at} (len {} vs {})", a.body.len(), b.body.len());
        }
        if a.header_chunks == b.header_chunks {
            same_headers += 1;
        }
        if written == bytes {
            identical += 1;
        } else {
            match Challenge::parse(&written) {
                Ok(back) if back == ch => same += 1,
                Ok(_) => failed.push(format!("{name}: re-read differs")),
                Err(e) => failed.push(format!("{name}: re-read: {e}")),
            }
        }
    }
    eprintln!(
        "{} maps: {identical} byte-identical, {same} same map; decoded body identical {same_body}, header chunks identical {same_headers}; {} failed",
        maps.len(),
        failed.len()
    );
    for f in &failed {
        eprintln!("  {f}");
    }
    assert!(failed.is_empty());
    // Only the LZO compression of the body differs from the original files.
    assert_eq!((same_body, same_headers), (maps.len(), maps.len()));
}

#[test]
fn track_music_is_set_and_removed_also_behind_media_tracker_clips() {
    use tmf_editor::challenge::RawTail;
    use tmf_editor::ids::FileRef;
    let song = |n: &str| FileRef { version: 2, checksum: None, path: format!("ChallengeMusics\\{n}.ogg"), locator: Some(format!("http://example.org/{n}.ogg")) };
    let mut map = Map::new("Stadium", "Day", "Music", "tmnf-rust");
    assert_eq!(map.challenge.music(), None);
    map.challenge.set_music(Some(song("a"))).unwrap();
    let back = Challenge::parse(&map.to_bytes().unwrap()).unwrap();
    assert_eq!(back.music(), Some(song("a")));
    let mut c = map.challenge;

    let mut w = Writer::new();
    w.u32(0x0304_3021);
    // Clip data that happens to hold the chunk's id.
    w.u32(0x0304_3024);
    w.bytes(&[9; 40]);
    let head = w.out.len();
    w.u32(0x0304_3024);
    FileRef::default().write(&mut w);
    w.u32(0x0304_3025);
    w.bytes(&[7; 16]);
    c.tail = Some(RawTail { bytes: w.out, ids_before: IdTable::default(), next_node_before: 1 });
    assert_eq!(c.music(), None);
    let before = c.tail.clone();
    for m in [Some(song("b")), Some(song("longer name")), None] {
        c.set_music(m.clone()).unwrap();
        assert_eq!(c.music(), m);
        let t = &c.tail.as_ref().unwrap().bytes;
        assert_eq!(t[..head], before.as_ref().unwrap().bytes[..head]);
        assert!(t.ends_with(&[7; 16]));
    }
    assert_eq!(c.tail, before);
}
