//! Track recipes: the text of the portal campaigns' `.track` files (tmf-client `modes/portal_tracks.rs`), read with
//! every mistake reported by its line instead of a panic.

use std::path::Path;

use tmf_editor::catalog::BlockCatalog;
use tmf_editor::challenge::{Block, Dir, flags};
use tmf_editor::map::{BASE_GROUND_Y, Issue, Map};
use tmf_editor::terrain::{AROUND, Terrain, border};
use tmf_modes::objects::Course;

use crate::own::Own;

pub const MAX_BYTES: usize = 256 * 1024;
const MAX_BLOCKS: usize = 5000;
const MAX_AREAS: usize = 256;
const SIZE: i32 = 32;
const MOODS: [&str; 4] = ["Sunrise", "Day", "Sunset", "Night"];

fn lines(text: &str) -> impl Iterator<Item = (usize, Vec<&str>)> {
    text.lines().enumerate().map(|(i, l)| (i + 1, l.split('#').next().unwrap_or("").split_whitespace().collect::<Vec<_>>())).filter(|(_, w)| !w.is_empty())
}

struct Stone {
    line: usize,
    name: String,
    cell: [i32; 3],
    dir: Dir,
    ground: Option<bool>,
    shape: u32,
}

#[derive(Default)]
pub struct Recipe {
    name: String,
    uid: Option<String>,
    mood: String,
    blocks: Vec<Stone>,
    water: Vec<(usize, [i32; 4])>,
    dirt: Vec<(usize, [i32; 4])>,
    hills: Vec<[i32; 5]>,
    text: Vec<(usize, String)>,
    medals: Option<[i32; 4]>,
    own: Own,
    /// How far portal shots go (m); 0: as far as one sees.
    pub reach: u16,
    /// How many drive it together.
    pub players: Option<usize>,
}

/// What came of a recipe; `file` only without errors.
#[derive(Default)]
pub struct Built {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub open_ends: Vec<String>,
    pub file: Option<Vec<u8>>,
    pub name: String,
    pub uid: String,
    pub blocks: usize,
    pub checkpoints: usize,
    /// What is good to know about the own blocks.
    pub notes: Vec<String>,
    /// Why the original game cannot play it; empty: it can.
    pub only_opentmf: Vec<String>,
}

fn numbers<const N: usize>(w: &[&str], range: std::ops::RangeInclusive<i32>) -> Result<[i32; N], String> {
    let mut out = [0; N];
    for (i, o) in out.iter_mut().enumerate() {
        let word = w.get(i).ok_or_else(|| format!("{N} numbers are needed, there are {i}"))?;
        *o = word.parse().map_err(|_| format!("`{word}` is no whole number"))?;
        if !range.contains(o) {
            return Err(format!("{word} is outside {} to {}", range.start(), range.end()));
        }
    }
    Ok(out)
}

impl Recipe {
    pub fn parse(text: &str) -> (Recipe, Vec<String>) {
        let mut r = Recipe { name: "Unnamed".into(), mood: "Day".into(), ..Default::default() };
        let mut errors = Vec::new();
        for (n, w) in lines(text) {
            if let Err(e) = r.line(n, &w) {
                errors.push(format!("line {n}: {e}"));
                if errors.len() >= 50 {
                    errors.push("more mistakes follow".into());
                    break;
                }
            }
        }
        (r, errors)
    }

    fn line(&mut self, n: usize, w: &[&str]) -> Result<(), String> {
        let cells = 0..=SIZE - 1;
        let area = |w: &[&str]| {
            let a: [i32; 4] = numbers(w, cells.clone())?;
            if w.len() > 4 {
                return Err(format!("`{}` is too much", w[4]));
            }
            if a[0] > a[2] || a[1] > a[3] { Err("the first corner has to be the lower one".to_string()) } else { Ok(a) }
        };
        let room = |len: usize| if len < MAX_AREAS { Ok(()) } else { Err(format!("more than {MAX_AREAS} areas")) };
        if let Some(done) = self.own.line(n, w) {
            return done;
        }
        match w[0] {
            "name" => {
                let name = w[1..].join(" ");
                if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
                    return Err("a name has 1 to 60 characters".into());
                }
                self.name = name;
            }
            "uid" => {
                let uid = w.get(1).copied().unwrap_or("");
                if !(1..=40).contains(&uid.len()) || !uid.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
                    return Err("a uid has 1 to 40 letters, digits, _ or -".into());
                }
                self.uid = Some(uid.into());
            }
            "mood" => {
                let mood = MOODS.iter().find(|m| w.get(1) == Some(m)).ok_or_else(|| format!("moods are {}", MOODS.join(", ")))?;
                self.mood = (*mood).into();
            }
            "medals" => self.medals = Some(numbers(&w[1..], 0..=36_000_000)?),
            "water" => {
                room(self.water.len())?;
                self.water.push((n, area(&w[1..])?));
            }
            "dirt" => {
                room(self.dirt.len())?;
                self.dirt.push((n, area(&w[1..])?));
            }
            "hill" => {
                room(self.hills.len())?;
                let a = area(w.get(1..5).ok_or("5 numbers are needed")?)?;
                let [h] = numbers(&w[5..], 1..=8)?;
                self.hills.push([a[0], a[1], a[2], a[3], h]);
            }
            "reach" => {
                let [m] = numbers(&w[1..], 0..=1000)?;
                self.reach = m as u16;
            }
            "players" => {
                let [n] = numbers(&w[1..], 1..=4)?;
                self.players = Some(n as usize);
            }
            // Of the campaign's own recipes; they concern its tests and its menu.
            "stage" | "view" => {}
            "text" => self.text.push((n, w[1..].join(" "))),
            "block" => self.block(n, w)?,
            other => return Err(format!("`{other}` is unknown")),
        }
        Ok(())
    }

    fn block(&mut self, n: usize, w: &[&str]) -> Result<(), String> {
        let name = *w.get(1).ok_or("the name of the block is missing")?;
        let from: [i32; 3] = numbers(&w[2..], 0..=SIZE - 1)?;
        let dir = w.get(5).filter(|d| d.len() == 1).and_then(|d| "NESW".find(*d)).ok_or("after the cell comes a direction: N, E, S or W")?;
        let (mut to, mut ground, mut shape, mut bored, mut i) = (from, None, 0, false, 6);
        while let Some(word) = w.get(i) {
            i += 1;
            match *word {
                "to" => {
                    to = numbers(&w[i..], 0..=SIZE - 1)?;
                    i += 3;
                }
                "shape" => {
                    let [s] = numbers(&w[i..], 0..=63)?;
                    shape = s as u32;
                    i += 1;
                }
                "ground" => ground = Some(true),
                "air" => ground = Some(false),
                "bored" => bored = true,
                other => return Err(format!("`{other}` is unknown here")),
            }
        }
        if from[1] == 0 {
            return Err("y 0 is below the ground; the physics loads no track with a block there".into());
        }
        if (0..3).any(|k| from[k] > to[k]) {
            return Err("`to` has to be the upper corner of the box".into());
        }
        let count: i32 = (0..3).map(|k| to[k] - from[k] + 1).product();
        if self.blocks.len() + count as usize > MAX_BLOCKS {
            return Err(format!("more than {MAX_BLOCKS} blocks"));
        }
        let cells = (from[0]..=to[0]).flat_map(|x| (from[1]..=to[1]).flat_map(move |y| (from[2]..=to[2]).map(move |z| [x, y, z])));
        if bored {
            if dir != 0 || ground.is_some() || shape != 0 {
                return Err("a `bored` block looks to N and has neither ground, air nor shape".into());
            }
            return self.own.bored(n, name, cells);
        }
        self.blocks.extend(cells.map(|cell| Stone { line: n, name: name.into(), cell, dir: Dir::from_u8(dir as u8), ground, shape }));
        Ok(())
    }

    /// Hills on the dirt; which block a cell takes is the rule of its borders (dirt lies at 0, 2 and 4).
    fn raise(&self, map: &mut Map) -> Result<(), String> {
        let high = |x: i32, z: i32| self.hills.iter().filter(|[x0, z0, x1, z1, _]| (*x0..=*x1).contains(&x) && (*z0..=*z1).contains(&z)).map(|h| h[4]).max().unwrap_or(0);
        for i in (0..map.blocks().len()).rev() {
            let b = map.blocks()[i].clone();
            let (x, z) = (i32::from(b.pos[0]), i32::from(b.pos[2]));
            let h = high(x, z);
            if b.name != "StadiumDirt" || h == 0 {
                continue;
            }
            let outside = AROUND.iter().enumerate().fold(0u8, |m, (i, d)| m | u8::from(high(x + d.0, z + d.1) < h) << i);
            let (name, variant, dir) = border(outside).map_or(("StadiumDirt", 0, Dir::North), |(v, d)| ("StadiumDirtHill", v, d));
            let y = u8::try_from(i32::from(b.pos[1]) + h * 2).map_err(|_| "a hill is too high")?;
            map.remove(i);
            map.challenge.blocks.push(Block::new(name, [b.pos[0], y, b.pos[2]], dir, variant | flags::GROUND));
        }
        Ok(())
    }

    /// `packs`: the game, for the shapes of its blocks; `load`: a model by its checked name.
    pub fn build(&self, cat: &BlockCatalog, packs: &Path, load: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Built {
        let mut out = Built { name: self.name.clone(), blocks: self.blocks.len() + self.own.count(), ..Default::default() };
        let mut map = Map::new("Stadium", &self.mood, &self.name, "opentmf");
        out.uid = self.uid.clone().unwrap_or_else(|| tmf_editor::map::new_uid(&self.name, "opentmf"));
        map.challenge.ident.id = tmf_editor::ids::Ident::named(&out.uid, "Stadium", "").id;

        // The map may hold blocks of its own already.
        let first = map.blocks().len();
        for s in &self.blocks {
            let wet = self.water.iter().any(|(_, [x0, z0, x1, z1])| (*x0..=*x1).contains(&s.cell[0]) && (*z0..=*z1).contains(&s.cell[2]));
            let has_ground = cat.get(&s.name).is_some_and(|i| i.has_ground());
            let ground = s.ground.unwrap_or(s.cell[1] == 1 && !wet && has_ground);
            map.put(Block::new(&s.name, s.cell.map(|v| v as u8), s.dir, if ground { flags::GROUND } else { 0 } | s.shape));
        }
        let whose = |i: usize| i.checked_sub(first).and_then(|i| self.blocks.get(i));
        let mut unknown = std::collections::BTreeSet::new();
        for issue in map.validate(cat) {
            let Some(text) = describe(&issue, &whose, cat) else { continue };
            match issue {
                Issue::UnknownBlock { ref name, .. } if !unknown.insert(name.clone()) => {}
                Issue::OpenClip { .. } => out.open_ends.push(text),
                // Judged after the painting.
                Issue::GroundNotOnTerrain { .. } => {}
                _ => out.errors.push(text),
            }
        }

        match Terrain::new(cat, 0) {
            Some(terrain) => {
                for (areas, name) in [(&self.water, "StadiumWater"), (&self.dirt, "StadiumDirt")] {
                    // All at once: what is painted alone has a border where the next area begins.
                    let cells: Vec<[i32; 2]> = areas.iter().flat_map(|(_, [x0, z0, x1, z1])| (*x0..=*x1).flat_map(move |x| (*z0..=*z1).map(move |z| [x, z]))).collect();
                    if let (false, Err(e)) = (cells.is_empty(), terrain.paint(&mut map, &cells, name)) {
                        let at: Vec<String> = areas.iter().map(|a| a.0.to_string()).collect();
                        out.errors.push(format!("line {}: {name} cannot be painted there: {e}", at.join(", ")));
                    }
                }
            }
            None => out.errors.push("the terrain of the game data is not readable".into()),
        }
        if let Err(e) = self.raise(&mut map) {
            out.errors.push(e);
        }
        let heights = map.terrain_heights(cat);
        let occupied = map.occupancy(cat);
        for (i, s) in self.blocks.iter().enumerate() {
            let Some(b) = map.blocks().get(first + i) else { break };
            for issue in map.check_block_in(cat, b, Some(first + i), &occupied, &heights) {
                if let Issue::GroundNotOnTerrain { y, terrain, .. } = issue {
                    out.warnings.push(format!("line {}: {} at {:?} is the ground variant at y {y}, but the ground there is at y {terrain}", s.line, s.name, s.cell));
                }
            }
        }

        if let Some(m) = self.medals {
            let p = &mut map.challenge.parameters;
            [p.bronze, p.silver, p.gold, p.author_time] = m;
            if !m.is_sorted_by(|a, b| a >= b) {
                out.warnings.push("medals: the order is bronze, silver, gold, author, from slow to fast".into());
            }
        }
        map.shape_roads(cat);
        // The end pieces of open sides, as the editor stores them.
        tmf_editor::clips::sync(&mut map, cat, BASE_GROUND_Y - 1);
        map.prepare_save(cat);
        let mut text = format!("opentmf-mode 2\n{}\n", self.text.iter().map(|t| t.1.as_str()).collect::<Vec<_>>().join("\n"));
        if !self.own.is_empty() && out.errors.is_empty() {
            match self.own.lay(packs, load) {
                Ok(laid) => {
                    text += "blocks own\n";
                    laid.gates.iter().for_each(|g| text += &format!("{g}\n"));
                    if let Err(e) = map.challenge.set_pieces(Some(laid.bytes)) {
                        out.errors.push(format!("own blocks: {e}"));
                    }
                    out.notes = laid.notes;
                    out.only_opentmf.push(format!("it has {} own or freely placed block(s)", laid.count));
                }
                Err(e) => out.errors.extend(e),
            }
        }
        if !self.text.is_empty() || !self.own.is_empty() {
            if let Err(e) = Course::parse(&text) {
                out.errors.push(self.at_recipe_line(&e));
            } else if let Err(e) = map.challenge.set_mode_text(Some(&text)) {
                out.errors.push(format!("mode text: {e}"));
            }
        }
        if !self.text.is_empty() {
            out.only_opentmf.push(format!("it has {} line(s) of OpenTMF mode text (`text`)", self.text.len()));
        }
        out.checkpoints = map.waypoints(cat).checkpoints;
        if out.errors.is_empty() {
            match map.to_bytes() {
                Ok(bytes) => out.file = Some(bytes),
                Err(e) => out.errors.push(format!("the track file cannot be written: {e}")),
            }
        }
        out
    }

    /// `line <n>` of the mode text, whose first line is its header, as the line of the recipe.
    fn at_recipe_line(&self, e: &str) -> String {
        let split = e.strip_prefix("line ").and_then(|r| r.split_once(": ")).and_then(|(n, r)| Some((n.parse::<usize>().ok()?, r)));
        match split.and_then(|(n, r)| Some((self.text.get(n.checked_sub(2)?)?.0, r))) {
            Some((n, r)) => format!("line {n}: {r}"),
            None => format!("mode text: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The recipes of the campaigns give the blocks, the own blocks and the mode text of the tracks that ship.
    #[test]
    #[ignore = "needs the installed game"]
    fn the_campaigns_come_out_the_same() {
        let packs = tmf_paths::find_packs(None).unwrap();
        let cat = BlockCatalog::load(&tmf_pak::PackSet::open(&packs).unwrap(), Some("Stadium")).unwrap();
        let mut seen = 0;
        for folder in ["portal", "portal-coop"] {
            let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tmf-client/assets/campaigns").join(folder);
            for n in 1..=20 {
                let Ok(text) = std::fs::read_to_string(folder.join(format!("src/{n}.track"))) else { continue };
                let (r, errors) = Recipe::parse(&text);
                assert!(errors.is_empty(), "{n}: {errors:?}");
                let built = r.build(&cat, &packs, &|_| Err("no models".into()));
                let ours = built.file.unwrap_or_else(|| panic!("{n}: {:?}", built.errors));
                let theirs = std::fs::read(folder.join(format!("{n}.Challenge.Gbx"))).unwrap();
                assert_eq!(tmf_editor::mode_chunk::read(&ours).unwrap(), tmf_editor::mode_chunk::read(&theirs).unwrap(), "{n}");
                assert!(tmf_editor::pieces_chunk::read(&ours).unwrap() == tmf_editor::pieces_chunk::read(&theirs).unwrap(), "{n}: own blocks");
                let [a, b] = [&ours, &theirs].map(|f| tmf_editor::Challenge::parse(f).unwrap());
                assert_eq!(a.blocks, b.blocks, "{n}");
                assert_eq!(a.parameters, b.parameters, "{n}");
                seen += 1;
            }
        }
        assert!(seen >= 13, "{seen}");
    }

    #[test]
    fn damaged_lines_are_mistakes_not_panics() {
        for l in ["block", "block X", "block X 1 1", "block X 1 1 1", "block X 1 1 1 NE", "block X 1 1 1 N to", "block X 1 1 1 N to 0 0 0", "block X 1 1 1 N shape", "block X -1 1 1 N",
            "medals 1 2", "water 5 5 1 1", "water 1", "hill 1 1 2 2", "hill 1", "uid", "uid ä", "mood", "name", "block X 0 1 0 N to 31 31 31", "block X 1 0 1 N", "dirt 99999999999 0 0 0", "reach 2000", "players 5", "players", "block X 1 1 1 E bored", "model ../a 1 2 3", "opening", "tunnel"] {
            assert_eq!(Recipe::parse(l).1.len(), 1, "{l}");
        }
    }
}

fn describe<'a>(issue: &Issue, whose: &dyn Fn(usize) -> Option<&'a Stone>, cat: &BlockCatalog) -> Option<String> {
    let of = |i: usize| whose(i).map_or_else(|| "the map".to_string(), |s| format!("line {}: {} at {:?}", s.line, s.name, s.cell));
    Some(match issue {
        Issue::UnknownBlock { index, name } => {
            let near = nearest(cat, name);
            format!("{}: there is no such block{}", of(*index), if near.is_empty() { String::new() } else { format!("; similar: {}", near.join(", ")) })
        }
        Issue::OutOfBounds { index, cell } => format!("{} reaches cell {cell:?} outside the map", of(*index)),
        Issue::Overlap { a, b, cell } => format!("{} overlaps {} in cell {cell:?}", of(*b), of(*a)),
        Issue::NoGroundVariant { index } => format!("{} has no ground variant", of(*index)),
        Issue::GroundNotOnTerrain { index, .. } => format!("{} is not on the ground", of(*index)),
        Issue::OpenClip { index, cell, clip } => {
            whose(*index)?;
            format!("{}: nothing connects in cell {cell:?} ({clip})", of(*index))
        }
        Issue::NoStart => "there is no start block".into(),
        Issue::MultipleStarts(n) => format!("there are {n} starts, one is allowed"),
        Issue::NoFinish => "there is no finish block".into(),
        Issue::LapsWithoutCheckpoint => "a track with a start/finish block needs a checkpoint".into(),
    })
}

/// Up to four names that share most with an unknown one.
fn nearest(cat: &BlockCatalog, name: &str) -> Vec<String> {
    let pairs = |s: &str| -> std::collections::HashSet<[u8; 3]> { s.to_ascii_lowercase().as_bytes().windows(3).map(|w| [w[0], w[1], w[2]]).collect() };
    let asked = pairs(&name.chars().take(80).collect::<String>());
    let mut all: Vec<(usize, &String)> = cat
        .blocks
        .keys()
        .map(|k| (k, pairs(k)))
        .filter_map(|(k, p)| {
            let same = p.intersection(&asked).count();
            (same * 2 > asked.len()).then(|| (same * 1000 / (p.len() + asked.len()), k))
        })
        .collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().take(4).map(|(_, k)| k.clone()).collect()
}
