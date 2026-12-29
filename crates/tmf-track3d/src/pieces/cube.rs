//! Blocks of the Minecraft the player has installed, as own blocks. The track only names the block; its pictures are read
//! from the player's own game file, on every machine for itself, and never written anywhere. Without that game, or
//! without this block in it, a plain cube of the same size stands there. What a car hits comes from the name alone.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

use serde_json::Value;

use crate::model::{Alpha, ImageData, Model, ModelMaterial, Part};
use crate::surface::Surface;

/// Edge of a whole block (m): one level of the game's blocks, four of them are one cell long.
pub const EDGE: f32 = 8.0;
const MAX_NAME: usize = 64;
/// Bytes read of one entry, and points of a picture along one side.
const MAX_ENTRY: u64 = 4 << 20;
const MAX_SIDE: u32 = 256;
/// The small pictures are drawn larger, so that their points stay square.
const SIDE: u32 = 256;
/// Models that lead to other models.
const MAX_PARENTS: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cube {
    pub name: String,
    /// The lower half.
    pub half: bool,
}

impl Cube {
    const START: &str = "cube";

    pub(super) fn text(&self) -> String {
        format!("{}\n{}\n{}", Self::START, self.name, if self.half { "half" } else { "whole" })
    }

    pub(super) fn parse(text: &[u8]) -> Option<Cube> {
        let text = std::str::from_utf8(text).ok()?;
        let [start, name, size]: [&str; 3] = text.split('\n').collect::<Vec<_>>().try_into().ok()?;
        let c = Cube { name: name.into(), half: size == "half" };
        (start == Self::START && plain(name) && c.text() == text).then_some(c)
    }

    pub fn height(&self) -> f32 {
        if self.half { EDGE * 0.5 } else { EDGE }
    }

    /// `oak_planks` as `Oak planks`.
    pub fn title(&self) -> String {
        let mut c = self.name.chars();
        let first = c.next().map_or(' ', |c| c.to_ascii_uppercase());
        std::iter::once(first).chain(c).collect::<String>().replace('_', " ")
    }

    pub fn surface(&self) -> Surface {
        const WORDS: &[(&str, &[&str])] = &[
            ("snow", &["snow"]),
            ("ice", &["ice"]),
            ("rubber", &["slime", "honey", "sponge", "wool"]),
            ("wood", &["planks", "log", "wood", "stem", "hyphae", "bookshelf", "barrel", "crafting", "bamboo", "loom"]),
            ("concrete", &["stone", "concrete", "brick", "terracotta", "ore"]),
            ("sand", &["sand", "gravel"]),
            ("grass", &["grass", "moss", "leaves", "hay", "wart", "nylium"]),
            ("dirt", &["dirt", "mud", "podzol", "mycelium", "farmland", "soul", "clay", "netherrack"]),
            ("metal", &["iron", "gold", "copper", "netherite", "anvil"]),
        ];
        let has = |w: &&str| self.name.split('_').any(|p| p == *w || p.strip_suffix('s') == Some(*w));
        WORDS.iter().find(|(_, all)| all.iter().any(|w| has(w))).and_then(|w| Surface::from_name(w.0)).unwrap_or(Surface::CONCRETE)
    }
}

/// A name as the game writes them; nothing that could lead out of its folders.
fn plain(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Down, up, north, south, west, east.
const SIDES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];

#[derive(Clone, Debug, PartialEq)]
struct Picture {
    side: u32,
    rgba: Vec<u8>,
}

/// The pictures of the six sides, in the order of [`SIDES`].
#[derive(Clone, Debug, PartialEq)]
struct Look([Picture; 6]);

struct Jar {
    zip: zip::ZipArchive<File>,
    models: HashMap<String, Option<Value>>,
}

impl Jar {
    fn open(path: &std::path::Path) -> Option<Jar> {
        Some(Jar { zip: zip::ZipArchive::new(File::open(path).ok()?).ok()?, models: HashMap::new() })
    }

    fn read(&mut self, path: &str) -> Option<Vec<u8>> {
        let e = self.zip.by_name(&format!("assets/minecraft/{path}")).ok()?;
        let mut out = Vec::new();
        e.take(MAX_ENTRY + 1).read_to_end(&mut out).ok()?;
        (out.len() as u64 <= MAX_ENTRY).then_some(out)
    }

    fn model(&mut self, name: &str) -> Option<Value> {
        if !self.models.contains_key(name) {
            let v = self.read(&format!("models/{name}.json")).and_then(|b| serde_json::from_slice(&b).ok());
            self.models.insert(name.to_string(), v);
        }
        self.models[name].clone()
    }

    fn picture(&mut self, name: &str) -> Option<Picture> {
        let bytes = self.read(&format!("textures/{name}.png"))?;
        let (w, h, rgba) = ImageData::Encoded(bytes.into()).decode().ok()?;
        // One that moves has its pictures below each other.
        (w > 0 && w <= MAX_SIDE && h >= w).then(|| Picture { side: w, rgba: rgba[..(w * w * 4) as usize].to_vec() })
    }

    fn names(&self) -> Vec<String> {
        let all = self.zip.file_names().filter_map(|n| n.strip_prefix("assets/minecraft/blockstates/")?.strip_suffix(".json"));
        let mut out: Vec<String> = all.filter(|n| plain(n)).map(String::from).collect();
        out.sort();
        out
    }

    /// `None`: not in this version, or not a cube.
    fn look(&mut self, block: &str) -> Option<Look> {
        let state: Value = serde_json::from_slice(&self.read(&format!("blockstates/{block}.json"))?).ok()?;
        let all = state.get("variants")?.as_object()?;
        let first = |v: &Value| v.as_array().map_or(Some(v.clone()), |a| a.first().cloned());
        let straight = |v: &Value| v.get("x").is_none() && v.get("y").is_none();
        let choices: Vec<Value> = all.values().filter_map(first).collect();
        let model = choices.iter().find(|v| straight(v)).or(choices.first())?.get("model")?.as_str().map(local)??;

        let mut textures: HashMap<String, Value> = HashMap::new();
        let (mut elements, mut next) = (None, Some(model));
        for _ in 0..MAX_PARENTS {
            let Some(name) = next.take() else { break };
            let m = self.model(&name)?;
            for (k, v) in m.get("textures").and_then(Value::as_object).into_iter().flatten() {
                textures.entry(k.clone()).or_insert_with(|| v.clone());
            }
            elements = elements.or_else(|| m.get("elements").cloned());
            next = m.get("parent").and_then(Value::as_str).and_then(local);
        }
        let texture = |from: &str| {
            let mut now = from.to_string();
            for _ in 0..MAX_PARENTS {
                let Some(key) = now.strip_prefix('#') else { return local(&now) };
                let v = textures.get(key)?;
                now = v.as_str().or_else(|| v.get("sprite")?.as_str())?.to_string();
            }
            None
        };
        let mut out: [Option<Picture>; 6] = Default::default();
        for e in elements?.as_array()? {
            let corner = |k: &str| Some(e.get(k)?.as_array()?.iter().filter_map(Value::as_f64).collect::<Vec<_>>());
            if corner("from")? != [0.0; 3] || corner("to")? != [16.0; 3] {
                return None;
            }
            for (side, was) in SIDES.iter().zip(&mut out) {
                let Some(f) = e.get("faces").and_then(|f| f.get(side)) else { continue };
                let mut p = self.picture(&texture(f.get("texture")?.as_str()?)?)?;
                if f.get("tintindex").is_some() {
                    p.tint(tint(block));
                }
                *was = Some(match was.take() {
                    Some(under) => under.below(&p),
                    None => p,
                });
            }
        }
        let [a, b, c, d, e, f] = out;
        Some(Look([a?, b?, c?, d?, e?, f?]))
    }
}

/// A path within the game's own names; another add-on's files are not used.
fn local(path: &str) -> Option<String> {
    let p = path.strip_prefix("minecraft:").unwrap_or(path);
    let fine = !p.contains("..") && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-./".contains(&b));
    (fine && p.len() < 200).then(|| p.to_string())
}

/// Grass and leaves are grey in the files and take their colour from the climate; this is a mild one.
fn tint(block: &str) -> [u32; 3] {
    match block {
        "spruce_leaves" => [97, 153, 97],
        "birch_leaves" => [128, 167, 85],
        b if b.ends_with("leaves") => [89, 174, 48],
        _ => [121, 192, 90],
    }
}

impl Picture {
    fn tint(&mut self, by: [u32; 3]) {
        for p in self.rgba.chunks_exact_mut(4) {
            (0..3).for_each(|k| p[k] = (u32::from(p[k]) * by[k] / 255) as u8);
        }
    }

    fn below(mut self, over: &Picture) -> Picture {
        if over.side == self.side {
            for (a, b) in self.rgba.chunks_exact_mut(4).zip(over.rgba.chunks_exact(4)) {
                let w = u32::from(b[3]);
                (0..3).for_each(|k| a[k] = ((u32::from(a[k]) * (255 - w) + u32::from(b[k]) * w) / 255) as u8);
                a[3] = a[3].max(b[3]);
            }
        }
        self
    }

    fn alpha(&self) -> Alpha {
        let mut found = Alpha::Opaque;
        for p in self.rgba.chunks_exact(4) {
            match p[3] {
                255 => {}
                0 => found = Alpha::Mask,
                _ => return Alpha::Blend,
            }
        }
        found
    }

    /// In whole steps, so that every point stays a square.
    fn larger(&self, side: u32) -> ImageData {
        let n = (side / self.side).max(1);
        let to = self.side * n;
        let mut pixels = Vec::with_capacity((to * to * 4) as usize);
        for y in 0..to {
            for x in 0..to {
                let i = ((y / n * self.side + x / n) * 4) as usize;
                pixels.extend_from_slice(&self.rgba[i..i + 4]);
            }
        }
        ImageData::Rgba { width: to, height: to, pixels }
    }

    /// For a block whose pictures are not there: plain, with an edge, its colour tells the ground.
    fn plain(s: Surface) -> Picture {
        let c = match s.name() {
            "ice" | "snow" => [190, 208, 218],
            "sand" => [196, 180, 140],
            "grass" => [112, 140, 88],
            "dirt" => [132, 108, 84],
            "wood" => [160, 128, 88],
            _ => [150, 152, 154],
        };
        let side = 32;
        let near = |v: u32| v.min(side - 1 - v);
        let shade = |x: u32, y: u32| if near(x).min(near(y)) == 0 { 70 } else if near(x).min(near(y)) == 1 { 112 } else { 100 };
        let rgba = (0..side * side).flat_map(|i| {
            let by = shade(i % side, i / side);
            let [r, g, b] = c.map(|v: u32| (v * by / 100).min(255) as u8);
            [r, g, b, 255]
        });
        Picture { side, rgba: rgba.collect() }
    }
}

enum Game {
    Unasked,
    None,
    Open(Box<Jar>),
}

static GAME: Mutex<Game> = Mutex::new(Game::Unasked);

fn game() -> MutexGuard<'static, Game> {
    let mut g = GAME.lock().unwrap_or_else(|e| e.into_inner());
    if matches!(*g, Game::Unasked) {
        *g = jars().into_iter().find_map(|p| Jar::open(&p)).map_or(Game::None, |j| Game::Open(Box::new(j)));
    }
    g
}

#[cfg(feature = "fv")]
fn jars() -> Vec<PathBuf> {
    tmf_paths::minecraft_jars()
}

#[cfg(not(feature = "fv"))]
fn jars() -> Vec<PathBuf> {
    Vec::new()
}

/// Whether this block is shown with the pictures of the player's game. Those may not get into files that are passed on.
pub fn has_pictures(c: &Cube) -> bool {
    look(c).is_some()
}

fn look(c: &Cube) -> Option<Look> {
    if let Game::Open(j) = &mut *game() { j.look(&c.name) } else { None }
}

/// All cubes of the player's game; `None`: there is no game. Takes a second or two.
pub fn offered(mut each: impl FnMut(Cube, Model) -> bool) -> Option<usize> {
    let names = if let Game::Open(j) = &*game() { j.names() } else { return None };
    let mut n = 0;
    for name in names {
        let c = Cube { name, half: false };
        if let Some(l) = look(&c) {
            n += 1;
            if !each(c.clone(), model_of(&c, &l, 1)) {
                break;
            }
        }
    }
    Some(n)
}

pub(super) fn model(c: &Cube) -> Model {
    look(c).map_or_else(|| plain_model(c), |l| model_of(c, &l, SIDE))
}

/// What stands there without the player's game.
pub fn plain_model(c: &Cube) -> Model {
    model_of(c, &Look(std::array::from_fn(|_| Picture::plain(c.surface()))), SIDE)
}

/// `side`: the pictures are drawn as large as this if they are smaller.
fn model_of(c: &Cube, look: &Look, side: u32) -> Model {
    let (e, h) = (EDGE * 0.5, c.height());
    // Four corners from the upper left one of the picture on against the clock, as seen from outside.
    let faces: [[[f32; 3]; 4]; 6] = [
        [[-e, 0.0, e], [-e, 0.0, -e], [e, 0.0, -e], [e, 0.0, e]],
        [[-e, h, -e], [-e, h, e], [e, h, e], [e, h, -e]],
        [[e, h, -e], [e, 0.0, -e], [-e, 0.0, -e], [-e, h, -e]],
        [[-e, h, e], [-e, 0.0, e], [e, 0.0, e], [e, h, e]],
        [[-e, h, -e], [-e, 0.0, -e], [-e, 0.0, e], [-e, h, e]],
        [[e, h, e], [e, 0.0, e], [e, 0.0, -e], [e, h, -e]],
    ];
    let mut m = Model::default();
    let mut known: Vec<&Picture> = Vec::new();
    for (i, (corners, p)) in faces.into_iter().zip(&look.0).enumerate() {
        let material = known.iter().position(|k| *k == p).unwrap_or_else(|| {
            known.push(p);
            m.images.push(p.larger(side));
            let alpha = p.alpha();
            // Through the holes of leaves the inside is seen.
            m.materials.push(ModelMaterial { image: Some(known.len() - 1), alpha, double_sided: alpha == Alpha::Mask, ..ModelMaterial::named("cube") });
            known.len() - 1
        });
        let top = if c.half && i > 1 { 0.5 } else { 0.0 };
        m.parts.push(Part {
            material,
            positions: corners.to_vec(),
            uvs: vec![[0.0, top], [0.0, 1.0], [1.0, 1.0], [1.0, top]],
            triangles: vec![[0, 1, 2], [0, 2, 3]],
            ..Default::default()
        });
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn png(side: u32, of: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let img = image::RgbaImage::from_fn(side, side, |x, y| image::Rgba(of(x, y)));
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    /// A file with blocks made here.
    fn jar(name: &str) -> Jar {
        let path = std::env::temp_dir().join(format!("tmf-cube-{}-{name}.jar", std::process::id()));
        let mut z = zip::ZipWriter::new(File::create(&path).unwrap());
        let mut put = |n: &str, b: &[u8]| {
            z.start_file(format!("assets/minecraft/{n}"), zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b).unwrap();
        };
        let faces: Vec<String> = SIDES.iter().map(|s| format!(r##""{s}":{{"texture":"#{s}"}}"##)).collect();
        put("models/block/cube.json", format!(r#"{{"elements":[{{"from":[0,0,0],"to":[16,16,16],"faces":{{{}}}}}]}}"#, faces.join(",")).as_bytes());
        put("models/block/red.json", br##"{"parent":"block/cube","textures":{"all":{"sprite":"minecraft:block/red"},"down":"#all","up":"minecraft:block/holes","north":"#all","south":"#all","west":"#all","east":"#all"}}"##);
        put("models/block/thin.json", br##"{"elements":[{"from":[0,0,0],"to":[16,2,16],"faces":{}}]}"##);
        put("models/block/endless.json", br##"{"parent":"block/endless","textures":{"a":"#a"},"elements":[{"from":[0,0,0],"to":[16,16,16],"faces":{"up":{"texture":"#a"}}}]}"##);
        put("models/block/away.json", br##"{"parent":"block/cube","textures":{"down":"../../../secret"}}"##);
        for (n, m) in [("red_block", "red"), ("thin", "thin"), ("endless", "endless"), ("away", "away"), ("lost", "nowhere")] {
            put(&format!("blockstates/{n}.json"), format!(r#"{{"variants":{{"":[{{"model":"minecraft:block/{m}"}}]}}}}"#).as_bytes());
        }
        put("blockstates/broken.json", b"{");
        put("textures/block/red.png", &png(16, |x, _| [200, x as u8, 0, 255]));
        put("textures/block/holes.png", &png(16, |x, _| [0, 0, 200, if x < 8 { 255 } else { 0 }]));
        z.finish().unwrap();
        Jar::open(&path).unwrap()
    }

    #[test]
    fn cubes_are_read_and_everything_else_is_not() {
        let mut j = jar("read");
        assert_eq!(j.names().len(), 6);
        let l = j.look("red_block").unwrap();
        assert_eq!((l.0[0].alpha(), l.0[1].alpha()), (Alpha::Opaque, Alpha::Mask));
        for bad in ["thin", "endless", "away", "lost", "broken", "missing"] {
            assert!(j.look(bad).is_none(), "{bad}");
        }
        let c = Cube { name: "red_block".into(), half: false };
        let m = model_of(&c, &l, SIDE);
        assert_eq!((m.materials.len(), m.images.len(), m.parts.len()), (2, 2, 6));
        assert_eq!(m.images[0].size(), Some((256, 256)));
        let ImageData::Rgba { pixels, .. } = &m.images[0] else { panic!() };
        assert_eq!((pixels[4 * 15 + 1], pixels[4 * 16 + 1]), (0, 1), "sharp points");
    }

    #[test]
    fn the_shape_comes_from_the_name_alone() {
        for half in [false, true] {
            let c = Cube { name: "no_such_block".into(), half };
            let plain = plain_model(&c);
            let real = model_of(&c, &jar(if half { "a" } else { "b" }).look("red_block").unwrap(), SIDE);
            for (a, b) in plain.parts.iter().zip(&real.parts) {
                assert_eq!((&a.positions, &a.triangles), (&b.positions, &b.triangles));
                // Outwards.
                let [p, q, r] = [0, 1, 2].map(|i| glam::Vec3::from_array(a.positions[i]));
                assert!((q - p).cross(r - p).dot(p - glam::Vec3::Y * c.height() * 0.5) > 0.0);
            }
        }
    }

    #[test]
    fn names_are_read_strictly_and_tell_the_ground() {
        let c = Cube { name: "oak_planks".into(), half: true };
        assert_eq!(Cube::parse(c.text().as_bytes()), Some(c.clone()));
        assert_eq!(c.title(), "Oak planks");
        for bad in ["cube\n../x\nwhole", "cube\nOak\nwhole", "cube\noak\nthird", "cube\noak", "cube\noak\nhalf\n", "cube\n\nhalf", "block\noak\nhalf"] {
            assert!(Cube::parse(bad.as_bytes()).is_none(), "{bad}");
        }
        assert!(Cube::parse(format!("cube\n{}\nhalf", "a".repeat(65)).as_bytes()).is_none());
        for (name, ground) in [("packed_ice", "ice"), ("sandstone", "concrete"), ("red_sand", "sand"), ("grass_block", "grass"), ("oak_log", "wood"), ("iron_block", "metal"), ("iron_ore", "concrete"), ("stone_bricks", "concrete"), ("dirt", "dirt"), ("glass", "concrete")] {
            assert_eq!(Cube { name: name.into(), half: false }.surface().name(), ground, "{name}");
        }
    }
}
