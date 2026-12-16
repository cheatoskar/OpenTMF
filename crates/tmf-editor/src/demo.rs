//! Tracks built with the editor API (probe and tests).

use crate::catalog::BlockCatalog;
use crate::challenge::{Block, Dir, flags};
use crate::map::{Issue, Map, RoadShape};

/// Start line, `n` straight roads, checkpoint, `n` straight roads, finish line, driving along +Z
/// from cell (16, 1, 4). Medal times are placeholders (nobody drove it yet).
pub fn straight_track(cat: &BlockCatalog, n: u8) -> Result<Map, Vec<Issue>> {
    let mut map = Map::new("Stadium", "Day", "Editor Probe", "tmnf-rust");
    let g = flags::GROUND;
    let road = g | RoadShape::Straight as u32;
    let (x, mut z) = (16u8, 4u8);
    let mut pieces = vec![("StadiumRoadMainStartLine", g)];
    pieces.extend(std::iter::repeat_n(("StadiumRoadMain", road), n.into()));
    pieces.push(("StadiumRoadMainCheckpoint", g));
    pieces.extend(std::iter::repeat_n(("StadiumRoadMain", road), n.into()));
    pieces.push(("StadiumRoadMainFinishLine", g));
    for (name, f) in pieces {
        map.place(cat, Block::new(name, [x, 1, z], Dir::North, f))?;
        z += 1;
    }
    let p = &mut map.challenge.parameters;
    (p.bronze, p.silver, p.gold, p.author_time) = (30_000, 20_000, 15_000, 12_000);
    map.prepare_save(cat);
    Ok(map)
}
