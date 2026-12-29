//! Own and freely placed blocks of a recipe (`tmf_track3d::pieces`). Openings, gates in them and tunnels are written as the
//! track file itself writes them; `hole` and `bored` are the words of the portal campaigns' recipes.

use std::path::Path;
use std::sync::Arc;

use glam::Vec3;
use tmf_modes::doorway::Form;
use tmf_track3d::pieces::cut::{Cut, MAX_OPENINGS, Opening};
use tmf_track3d::pieces::doors::{self, OwnGate};
use tmf_track3d::pieces::tunnel::Way;
use tmf_track3d::pieces::{GameBlock, Ground, MAX_PIECES, ModelFile, Piece, Pieces, Pose, Refusal, Shape, build, dig, from_angles, pack, probe};
use tmf_track3d::surface::Surface;

const MAX_TUNNELS: usize = 16;
const MAX_HOLES: usize = 64;
const CELL: Vec3 = Vec3::new(32.0, 8.0, 32.0);

enum What {
    /// Name of a file of the work folder, without its ending.
    Model(String),
    Block { block: GameBlock, openings: Vec<(usize, Opening)> },
    /// A block in a cell of the grid that the holes go through.
    Bored(GameBlock, [i32; 3]),
}

struct Stone {
    line: usize,
    what: What,
    pose: Pose,
    ground: Ground,
}

/// The statements `model`, `free`, `opening`, `hole`, `tunnel` and blocks that are `bored`.
#[derive(Default)]
pub struct Own {
    stones: Vec<Stone>,
    holes: Vec<(usize, Opening)>,
    tunnels: Vec<(usize, Way, Pose, [Option<OwnGate>; 2])>,
}

/// What a track carries of them.
pub struct Laid {
    pub bytes: Vec<u8>,
    /// Lines of the mode text for the gates in openings.
    pub gates: Vec<String>,
    pub count: usize,
    pub notes: Vec<String>,
}

fn float(w: Option<&&str>) -> Result<f32, String> {
    let w = w.ok_or("a number is missing")?;
    w.parse::<f32>().ok().filter(|v| v.is_finite() && v.abs() < 1.0e5).ok_or_else(|| format!("`{w}` is no usable number"))
}

fn vec3(w: &[&str], i: usize) -> Result<Vec3, String> {
    Ok(Vec3::new(float(w.get(i))?, float(w.get(i + 1))?, float(w.get(i + 2))?))
}

/// The words as the file format writes its numbers: `12.0` is `12`.
fn plain(w: &[&str]) -> String {
    let word = |w: &&str| w.parse::<f32>().ok().filter(|v| v.is_finite()).map_or_else(|| w.to_string(), |v| (v + 0.0).to_string());
    w.iter().map(word).collect::<Vec<_>>().join(" ")
}

fn opening(w: &[&str]) -> Result<Opening, String> {
    let needed = "an opening is: square|arch|round, x y z, turn, tilt, width, height, length and maybe a gate, see recipe_help own";
    Opening::parse(&plain(w)).ok_or_else(|| needed.into())
}

/// `gate <kind> <seat> <at> <channel> [opens ...]`; the format has them behind an opening.
fn gate(w: &[&str]) -> Result<OwnGate, String> {
    let line = ["square", "0", "0", "0", "0", "0", "12", "8", "40"].iter().chain(w).copied().collect::<Vec<_>>();
    opening(&line).ok().and_then(|o| o.gate).ok_or_else(|| "a gate is: gate slide|roll|iris front|middle|back 0 <channel> [opens <across> <before> <behind> all|any hold|latch|<s> and 1 to 6 conditions], see recipe_help own".into())
}

/// Plain names only: what they stand for lies in the work folder itself.
pub fn is_file_name(name: &str) -> bool {
    (1..=60).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn block_name(name: &str) -> Result<String, String> {
    let plain = (1..=64).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if plain { Ok(name.into()) } else { Err(format!("`{}` is no name of a block", name.chars().take(80).collect::<String>())) }
}

impl Own {
    pub fn is_empty(&self) -> bool {
        self.stones.is_empty() && self.holes.is_empty() && self.tunnels.is_empty()
    }

    pub fn count(&self) -> usize {
        self.stones.len()
    }

    fn room(&self, more: usize) -> Result<(), String> {
        if self.stones.len() + more <= MAX_PIECES { Ok(()) } else { Err(format!("more than {MAX_PIECES} own blocks")) }
    }

    pub fn bored(&mut self, line: usize, name: &str, cells: impl Iterator<Item = [i32; 3]>) -> Result<(), String> {
        let block = GameBlock { environment: "Stadium".into(), name: block_name(name)?, variant: 0, ground: false };
        for c in cells {
            self.room(1)?;
            self.stones.push(Stone { line, what: What::Bored(block.clone(), c), pose: Pose::default(), ground: Ground::Named });
        }
        Ok(())
    }

    /// `None`: this is no statement about own blocks.
    pub fn line(&mut self, n: usize, w: &[&str]) -> Option<Result<(), String>> {
        Some(match w[0] {
            "model" | "free" => self.stone(n, w),
            "opening" => self.opening(n, w),
            "hole" => self.hole(n, w),
            "tunnel" => self.tunnel(n, w),
            _ => return None,
        })
    }

    fn stone(&mut self, n: usize, w: &[&str]) -> Result<(), String> {
        self.room(1)?;
        let name = *w.get(1).ok_or("the name is missing")?;
        let mut pose = Pose { position: vec3(w, 2)?, ..Default::default() };
        let (mut ground, mut variant, mut below, mut i) = (Ground::Named, 0, false, 5);
        while let Some(word) = w.get(i) {
            i += 1;
            match *word {
                "turn" => {
                    let v = vec3(w, i)?;
                    pose.rotation = from_angles(v.to_array());
                    i += 3;
                }
                "size" => {
                    pose.scale = float(w.get(i)).ok().filter(|s| tmf_track3d::pieces::SCALES.contains(s)).ok_or("a size is 0.01 to 100")?;
                    i += 1;
                }
                "on" => {
                    ground = match w.get(i).copied().unwrap_or("") {
                        "named" => Ground::Named,
                        "scenery" => Ground::Scenery,
                        s => Ground::All(Surface::from_name(s).ok_or_else(|| format!("the ground `{s}` is unknown"))?),
                    };
                    i += 1;
                }
                "ground" if w[0] == "free" => below = true,
                "shape" if w[0] == "free" => {
                    variant = w.get(i).and_then(|v| v.parse().ok()).filter(|v| *v < 64).ok_or("a shape is 0 to 63")?;
                    i += 1;
                }
                other => return Err(format!("`{other}` is unknown here")),
            }
        }
        let pose = pose.cleaned().filter(|p| p.position == pose.position).ok_or("this place is too far away")?;
        let what = if w[0] == "model" {
            let name = name.strip_suffix(".glb").unwrap_or(name);
            if !is_file_name(name) {
                return Err("a model is the plain name of a .glb file in the work folder: letters, digits, - and _".into());
            }
            What::Model(name.into())
        } else {
            What::Block { block: GameBlock { environment: "Stadium".into(), name: block_name(name)?, variant, ground: below }, openings: Vec::new() }
        };
        self.stones.push(Stone { line: n, what, pose, ground });
        Ok(())
    }

    fn opening(&mut self, n: usize, w: &[&str]) -> Result<(), String> {
        let o = opening(&w[1..])?;
        let Some(Stone { what: What::Block { openings, .. }, .. }) = self.stones.last_mut() else {
            return Err("an opening stands behind the `free` block it cuts".into());
        };
        if openings.len() >= MAX_OPENINGS {
            return Err(format!("a block has at most {MAX_OPENINGS} openings"));
        }
        openings.push((n, o));
        Ok(())
    }

    fn hole(&mut self, n: usize, w: &[&str]) -> Result<(), String> {
        if self.holes.len() >= MAX_HOLES {
            return Err(format!("more than {MAX_HOLES} holes"));
        }
        let form = Form::of(w.get(1).copied().unwrap_or("")).ok_or("a hole is square, arch or round")?;
        if w.len() != 9 {
            return Err("a hole is: form, x y z, heading, width, height, length".into());
        }
        let [turn, width, height, length] = [float(w.get(5))?, float(w.get(6))?, float(w.get(7))?, float(w.get(8))?];
        let o = Opening { form, at: vec3(w, 2)?, turn, width, height, length, ..Default::default() };
        if (Opening { at: Vec3::ZERO, ..o }).cleaned() != (Opening { at: Vec3::ZERO, ..o }) {
            return Err("its heading is within 360 degrees, its sizes 0.5 to 200 m".into());
        }
        self.holes.push((n, o));
        Ok(())
    }

    fn tunnel(&mut self, n: usize, w: &[&str]) -> Result<(), String> {
        if self.tunnels.len() >= MAX_TUNNELS {
            return Err(format!("more than {MAX_TUNNELS} tunnels"));
        }
        let ends = ["first", "last"].map(|e| w.iter().position(|x| *x == e));
        let stop = ends.iter().flatten().copied().min().unwrap_or(w.len());
        let mut gates = [None; 2];
        for (g, from) in gates.iter_mut().zip(ends) {
            let Some(from) = from else { continue };
            let to = ends.iter().flatten().copied().filter(|e| *e > from).min().unwrap_or(w.len());
            *g = Some(gate(&w[from + 1..to])?);
        }
        let needed = "a tunnel is: square|arch|round, width, height, round, lead, lead and 2 to 8 times x y z turn tilt roll, see recipe_help own";
        let numbers = w.get(7..stop).filter(|p| p.len() >= 12 && p.len() % 6 == 0).ok_or(needed)?;
        // Measured from its first place: the format only takes places near the piece itself.
        let at = vec3(numbers, 0)?;
        let mut line = plain(&w[1..7]);
        for p in numbers.chunks(6) {
            let near = (vec3(p, 0)? - at).to_array().map(|v| (v * 1000.0).round() / 1000.0 + 0.0);
            line += &format!(" {} {} {} {}", near[0], near[1], near[2], plain(&p[3..]));
        }
        let way = Way::parse(&line).ok_or_else(|| format!("{needed}; or a bend is too tight, or a size is outside 0.5 to 200 m"))?;
        self.tunnels.push((n, way, Pose { position: at, ..Default::default() }, gates));
        Ok(())
    }

    /// `load`: the file of a model by its checked name.
    pub fn lay(&self, packs: &Path, load: &dyn Fn(&str) -> Result<Vec<u8>, String>) -> Result<Laid, Vec<String>> {
        probe::set_packs(packs);
        let mut errors = Vec::new();
        let mut models: Vec<(String, Arc<ModelFile>)> = Vec::new();
        let (mut out, mut notes) = (Pieces::default(), Vec::new());
        let mut hit = vec![false; self.holes.len()];
        for s in &self.stones {
            let made = match &s.what {
                What::Model(name) => match models.iter().find(|m| m.0 == *name) {
                    Some(m) => Ok((m.1.clone(), s.pose)),
                    None => load(name).and_then(|b| read(name, b)).map(|m| {
                        models.push((name.clone(), m.clone()));
                        (m, s.pose)
                    }),
                },
                What::Block { block, openings } => cut(block, openings, s.pose.scale).map(|m| (m, s.pose)),
                What::Bored(block, cell) => self.bore(block, *cell, &mut hit),
            };
            match made {
                Ok((model, pose)) => {
                    let model = out.number_of(&model);
                    out.list.push(Piece { model, pose, ground: s.ground });
                }
                Err(e) => errors.push(format!("line {}: {e}", s.line)),
            }
            if errors.len() >= 20 {
                break;
            }
        }
        for ((n, _), _) in self.holes.iter().zip(&hit).filter(|(_, hit)| !**hit) {
            errors.push(format!("line {n}: this hole meets no `bored` block"));
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        for (n, way, at, gates) in &self.tunnels {
            match dig::lay(&out, way, at, *gates) {
                Ok(Some((with, d))) => {
                    out = with;
                    notes.push(format!("line {n}: the tunnel goes through {} blocks, its way is {:.0} m, with walls all around from {:.0} to {:.0} m", d.changed.len(), d.length, d.whole[0], d.whole[1]));
                }
                Ok(None) => errors.push(format!("line {n}: this tunnel meets no `free` or `bored` block")),
                Err(e) => errors.push(format!("line {n}: {e}")),
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        let whole = |e: Refusal| vec![format!("own blocks: {e}")];
        let shapes = build::shapes(&out).map_err(whole)?;
        build::check(&out, &shapes).map_err(whole)?;
        let bytes = pack::write(&out).map_err(whole)?.ok_or_else(|| vec!["own blocks: there are none".to_string()])?;
        Ok(Laid { bytes, gates: doors::gates(&out).iter().map(ToString::to_string).collect(), count: out.list.len(), notes })
    }

    /// The block in its cell with every hole that meets it.
    fn bore(&self, block: &GameBlock, cell: [i32; 3], hit: &mut [bool]) -> Result<(Arc<ModelFile>, Pose), String> {
        let whole = Shape::read(Arc::new(ModelFile::of_block(block))).map_err(|e| e.to_string())?;
        let corner = whole.corner().ok_or_else(|| format!("{} cannot be bored", block.name))?;
        let position = Vec3::from_array(cell.map(|v| v as f32)) * CELL - corner;
        let mut openings = Vec::new();
        for ((_, o), hit) in self.holes.iter().zip(hit) {
            let o = Opening { at: o.at - position, ..*o };
            // Far from the block: the format has no room for it and it does not meet it.
            if o.cleaned() != o {
                continue;
            }
            let s = Shape::read(Arc::new(ModelFile::of_cut(&Cut { block: block.clone(), openings: vec![o], ways: Vec::new() }))).map_err(|e| e.to_string())?;
            if s.missed == 0 {
                openings.push(o);
                *hit = true;
            }
        }
        if openings.is_empty() && self.tunnels.is_empty() {
            return Err(format!("no hole meets {} at {cell:?}", block.name));
        }
        if openings.len() > MAX_OPENINGS {
            return Err(format!("more than {MAX_OPENINGS} holes meet {} at {cell:?}", block.name));
        }
        let file = if openings.is_empty() { ModelFile::of_block(block) } else { ModelFile::of_cut(&Cut { block: block.clone(), openings, ways: Vec::new() }) };
        Ok((Arc::new(file), Pose { position, ..Default::default() }))
    }
}

fn read(name: &str, bytes: Vec<u8>) -> Result<Arc<ModelFile>, String> {
    let bad = |e: Refusal| format!("{name}.glb: {e}");
    let file = Arc::new(ModelFile::new(name, bytes).map_err(bad)?);
    // Files that only say the name of something of the game are written by `free`.
    if file.block().is_some() || file.bore().is_some() {
        return Err(format!("{name}.glb is no model"));
    }
    Shape::read(file.clone()).map_err(bad)?;
    Ok(file)
}

/// The block with its openings; a gate stands where its seat is in this block.
fn cut(block: &GameBlock, openings: &[(usize, Opening)], scale: f32) -> Result<Arc<ModelFile>, String> {
    let plain = Arc::new(ModelFile::of_block(block));
    Shape::read(plain.clone()).map_err(|e| e.to_string())?;
    if openings.is_empty() {
        return Ok(plain);
    }
    let of = |list: Vec<Opening>| Arc::new(ModelFile::of_cut(&Cut { block: block.clone(), openings: list, ways: Vec::new() }));
    let mut list = Vec::new();
    for (n, o) in openings {
        let alone = Shape::read(of(vec![Opening { gate: None, ..*o }])).map_err(|e| format!("the opening of line {n}: {e}"))?;
        if alone.missed > 0 {
            return Err(format!("the opening of line {n} meets nothing of {}", block.name));
        }
        let at = |g: OwnGate| OwnGate { at: alone.through.first().map_or(g.at, |t| t.seat(g.seat, scale)), ..g };
        list.push(Opening { gate: o.gate.map(at), ..*o });
    }
    Ok(of(list))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &str) -> Vec<Result<(), String>> {
        let mut own = Own::default();
        text.lines().enumerate().map(|(i, l)| own.line(i + 1, &l.split_whitespace().collect::<Vec<_>>()).unwrap()).collect()
    }

    #[test]
    fn statements_are_read_or_refused_without_a_panic() {
        let good = "model ramp 1 2 3 turn 90 0 0 size 2.0 on asphalt\nmodel sign.glb 1 2 3 on scenery\nfree StadiumPlatformRoad 1.0 2 3 size 0.5 shape 2 ground\n\
            opening round 0 1.0 0 0 0 12 12 40 gate iris middle 0 3\nopening square 0 1 0 90 0 12 8 40 gate slide front 0 0 opens 16 60 20 all hold cars 1 16\n\
            hole round 336 38.5 224 0 12 12 70\ntunnel square 14 9 1 1 1 1010 40 1000 0 0 0 1010 40 1024.5 0 0 0 last gate roll front 0 4 first gate slide back 0 2";
        assert!(all(good).iter().all(Result::is_ok), "{:?}", all(good));
        for bad in [
            "model", "model ../x 1 2 3", "model C:/x 1 2 3", "model a.b 1 2 3", "model x 1 2", "model x 1 2 nan", "model x 1 2 99999", "model x 1 2 3 size 0", "model x 1 2 3 size", "model x 1 2 3 on glue", "model x 1 2 3 ground",
            "free", "free a/b 1 2 3", "free X 1 2 3 shape 99", "free X 1 2 3 turn 1 2", "opening round 0 1 0 0 0 12 12 40", "hole", "hole round 1 2 3 0 12 12", "hole round 1 2 3 0 0 12 12", "hole oval 1 2 3 0 12 12 70",
            "tunnel", "tunnel square 14 9 1 1 1", "tunnel square 14 9 1 1 1 0 0 0 0 0 0", "tunnel square 14 9 1 1 1 0 0 0 0 0 0 0 0 9 0 0", "tunnel square 14 9 1 1 1 0 0 0 0 0 0 0 0 40 0 0 0 first gate", "tunnel first last",
        ] {
            let got = all(bad);
            assert!(got.len() == 1 && got[0].is_err(), "{bad}");
        }
        assert!(all("model x 1 2 3\nopening round 0 1 0 0 0 12 12 40")[1].is_err(), "a model of a file has no openings");
    }
}
