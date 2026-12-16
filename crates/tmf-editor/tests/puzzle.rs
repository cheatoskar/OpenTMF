//! Puzzle stock of the United puzzle campaign (read-only). Run with `--ignored`.

use std::path::PathBuf;

use tmf_editor::challenge::{Block, Challenge, Dir, flags};
use tmf_editor::puzzle::PuzzleError;
use tmf_editor::{BlockCatalog, Map, Puzzle};

fn puzzle_file(color: &str, name: &str) -> PathBuf {
    tmf_paths::campaigns_dir()
        .expect("campaigns folder: set TMF_CAMPAIGNS_DIR or TMF_PACKS")
        .join("United/Puzzle")
        .join(color)
        .join(format!("{name}.Challenge.Gbx"))
}

fn load(color: &str, name: &str) -> Challenge {
    Challenge::parse(&std::fs::read(puzzle_file(color, name)).unwrap()).unwrap()
}

fn stock(ch: &Challenge) -> Vec<(String, u32)> {
    Puzzle::from_challenge(ch)
        .unwrap()
        .inventory
        .entries
        .iter()
        .map(|e| (e.block.clone(), e.total))
        .collect()
}

#[test]
#[ignore = "needs game data"]
fn united_puzzle_stocks() {
    let a1 = load("White", "PuzzleA1");
    assert_eq!(stock(&a1), vec![("StadiumRoadMain".into(), 20)]);
    assert_eq!(a1.blocks.len(), 122);
    let a3 = load("White", "PuzzleA3");
    assert_eq!(
        stock(&a3),
        [
            ("StadiumRoadMain", 30),
            ("StadiumRoadMainGTCurve2", 1),
            ("StadiumRoadMainGTCurve3", 1),
            ("StadiumRoadMainGTCurve4", 1),
            ("StadiumRoadMainGTCurve5", 1)
        ]
        .map(|(b, n)| (b.to_string(), n))
    );
    let e = load("Black", "PuzzleE");
    assert_eq!(Puzzle::from_challenge(&e).unwrap().inventory.total(), 202);

    let mut n = 0;
    for color in ["White", "Green", "Blue", "Red", "Black"] {
        for f in std::fs::read_dir(puzzle_file(color, "x").parent().unwrap())
            .unwrap()
            .flatten()
        {
            let ch = Challenge::parse(&std::fs::read(f.path()).unwrap()).unwrap();
            let p = Puzzle::from_challenge(&ch)
                .unwrap_or_else(|| panic!("{}: not a puzzle", f.path().display()));
            assert!(!p.inventory.entries.is_empty(), "{}", f.path().display());
            assert_eq!(p.fixed_blocks(), ch.blocks.len());
            n += 1;
        }
    }
    assert_eq!(n, 21);
}

#[test]
#[ignore = "needs the game packs"]
fn place_and_return_on_puzzle_a1() {
    let set = tmf_pak::PackSet::open(&tmf_paths::find_packs(None).expect("packs")).unwrap();
    let cat = BlockCatalog::load(&set, Some("Stadium")).unwrap();
    let ch = load("White", "PuzzleA1");
    let mut p = Puzzle::from_challenge(&ch).unwrap();
    let mut map = Map::from_challenge(ch);
    let fixed = p.fixed_blocks();

    let free = (2u8..30)
        .flat_map(|x| (2u8..30).map(move |z| [x, 9, z]))
        .find(|&pos| {
            map.check_block(
                &cat,
                &Block::new("StadiumRoadMain", pos, Dir::North, 0),
                None,
            )
            .is_empty()
        })
        .expect("free cell");
    let i = p
        .place(
            &mut map,
            &cat,
            Block::new("StadiumRoadMain", free, Dir::North, 0),
        )
        .unwrap();
    assert_eq!(i, fixed);
    assert_eq!(p.inventory.get("StadiumRoadMain").unwrap().remaining(), 19);

    let ramp = Block::new("StadiumRampLow", free, Dir::North, flags::GROUND);
    assert_eq!(
        p.place(&mut map, &cat, ramp),
        Err(PuzzleError::NotInStock("StadiumRampLow".into()))
    );
    assert!(matches!(
        p.remove(&mut map, 0),
        Err(PuzzleError::FixedBlock(0))
    ));

    let back = p.remove(&mut map, i).unwrap();
    assert_eq!(back.name, "StadiumRoadMain");
    assert_eq!(p.inventory.get("StadiumRoadMain").unwrap().remaining(), 20);
    assert_eq!(map.blocks().len(), fixed);
}

/// The game's puzzle editor removes only blocks whose flag 0x2000 is set (analysis of the original executable,
/// analysis of the original executable). Of the blocks shipped with the puzzle maps only clips (generated, never removable by the
/// player) carry it in the file, so no shipped block can be removed.
#[test]
#[ignore = "needs game data"]
fn shipped_puzzle_blocks_lack_the_removable_flag() {
    let mut seen = 0;
    let mut flagged = std::collections::BTreeSet::new();
    for color in ["White", "Green", "Blue", "Red", "Black"] {
        for f in std::fs::read_dir(puzzle_file(color, "x").parent().unwrap()).unwrap().flatten() {
            let ch = Challenge::parse(&std::fs::read(f.path()).unwrap()).unwrap();
            for b in ch.blocks.iter().filter(|b| !b.is_free()) {
                if b.flags & 0x2000 != 0 {
                    flagged.insert(b.name.clone());
                }
                seen += 1;
            }
        }
    }
    assert!(seen > 1000);
    assert!(flagged.iter().all(|n: &String| n.ends_with("Clip")), "{flagged:?}");
    let a1 = load("White", "PuzzleA1");
    let mut names: Vec<(String, usize)> = Vec::new();
    for b in &a1.blocks {
        match names.iter_mut().find(|(n, _)| *n == b.name) {
            Some(e) => e.1 += 1,
            None => names.push((b.name.clone(), 1)),
        }
    }
    eprintln!("PuzzleA1 blocks: {names:?}");
    for b in a1.blocks.iter().filter(|b| b.name.contains("Start") || b.name == "StadiumPool").take(12) {
        eprintln!("{} {:?} {:?}", b.name, b.pos, b.dir);
    }
}
