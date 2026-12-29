//! Own blocks: 3D models placed freely beside the blocks of a track. A track carries them in a chunk of its own
//! (`tmf_editor::pieces_chunk`), written and read by [`pack`]; [`build`] turns them into triangles for the physics and
//! meshes for the picture, [`folder`] finds the models of the player, [`icon`] draws them for the bar.
//!
//! Models and tracks may come from anybody: everything is counted before it is unpacked, and what is too much ends in a
//! [`Refusal`]. A model is moved so that the middle of its foot is its origin, whatever the file says; there it is held.

#[cfg(feature = "fv")]
pub mod arena;
pub mod build;
pub mod cube;
pub mod cut;
pub mod dig;
pub mod doors;
pub mod folder;
pub mod icon;
pub mod pack;
#[cfg(feature = "fv")]
pub mod physics;
#[cfg(feature = "fv")]
pub mod probe;
pub mod tunnel;

use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};

use crate::credit::Credit;
use cube::Cube;
use cut::Cut;
use tunnel::Bore;
use crate::mesh::{self, Collision, Visual};
use crate::model::{Model, Part};
use crate::settings::{Settings, value_text};
use crate::surface::Surface;

pub const MAX_MODEL_BYTES: usize = 16 << 20;
pub const MAX_MODEL_TRIANGLES: usize = 100_000;
pub const MAX_MODEL_MATERIALS: usize = 64;
/// Larger pictures are shown smaller.
const MAX_IMAGE_SIDE: u32 = 2048;
/// Unpacked pictures of one model; of a whole track see [`build`].
const MAX_IMAGE_BYTES: u64 = 128 << 20;
/// Different models in one track, without the blocks with openings and the tunnels, and how often all stand there together.
pub const MAX_MODELS: usize = 64;
pub const MAX_PIECES: usize = 2000;
/// Openings and tunnels in the blocks of a track: each one is cut when the track is loaded.
pub const MAX_CUTS: usize = 128;
pub const SCALES: std::ops::RangeInclusive<f32> = 0.01..=100.0;
/// Keeps the triangles of a piece within what the physics takes ([`mesh::MAX_COORDINATE`]).
pub const MAX_POSITION: f32 = 7000.0;
/// Different blocks of the game in all own blocks of a track: the shape of each is read from the game at the first race.
pub const MAX_GAME_BLOCKS: usize = 400;

/// Why a model or the own blocks of a track are not taken: a sentence with `%1` for the detail, translated by the caller.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub msgid: &'static str,
    pub detail: String,
}

pub const TOO_LARGE_FILE: &str = "The file is larger than %1 MB.";
pub const NOT_GLB: &str = "Only .glb files can be used here.";
pub const TOO_MANY_TRIANGLES: &str = "The model has more than %1 triangles.";
pub const TOO_MANY_MATERIALS: &str = "The model has more than %1 materials.";
pub const NOT_READABLE: &str = "Not readable: %1";
pub const NO_SIZE: &str = "The model has no size.";
pub const DAMAGED: &str = "The own blocks of this track are damaged (%1).";
pub const NEWER: &str = "The own blocks of this track were made with a newer version.";
pub const TOO_MANY_PIECES: &str = "No more than %1 own blocks fit on one track.";
pub const TOO_MANY_MODELS: &str = "No more than %1 different models fit on one track.";
pub const TOO_MANY_BYTES: &str = "The models of this track are larger than %1 MB together.";
pub const TOO_MANY_OPENINGS: &str = "No more than %1 openings fit into the blocks of one track.";
pub const TOO_MANY_BLOCKS: &str = "The own blocks of one track are made of no more than %1 different blocks of the game.";
pub const NO_BLOCK: &str = "The game has no shape for the block %1.";
pub const TOO_MUCH_TO_HIT: &str = "Too many triangles to drive on. Set large models to decoration.";
pub const TOO_MUCH_TO_DIG: &str = "The tunnels of this track are too much work together. Use fewer or shorter ones.";
pub const TOO_MUCH_TO_DRAW: &str = "Too many triangles to draw. Use fewer or simpler models.";

impl Refusal {
    pub fn new(msgid: &'static str) -> Refusal {
        Refusal { msgid, detail: String::new() }
    }

    pub fn with(msgid: &'static str, detail: impl ToString) -> Refusal {
        Refusal { msgid, detail: detail.to_string() }
    }
}

/// Whether an error of loading a track says what is wrong with its own blocks.
pub fn tells_of_own_blocks(error: &str) -> bool {
    let all = [
        DAMAGED, NEWER, TOO_MANY_PIECES, TOO_MANY_MODELS, TOO_MANY_BYTES, TOO_MANY_OPENINGS, TOO_MANY_BLOCKS, NO_BLOCK, TOO_MUCH_TO_HIT, TOO_MUCH_TO_DIG,
        TOO_MUCH_TO_DRAW, TOO_MANY_TRIANGLES, TOO_MANY_MATERIALS,
    ];
    all.iter().any(|m| m.split("%1").all(|part| error.contains(part)))
}

#[cfg(test)]
#[test]
fn refusals_are_known_again_in_an_error() {
    assert!(tells_of_own_blocks(&format!("open: {}", Refusal::with(DAMAGED, "tunnel"))));
    assert!(tells_of_own_blocks(TOO_MUCH_TO_DIG));
    assert!(!tells_of_own_blocks("open sandbox (Code 4): LoadScenario: MapLoadingFailed"));
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.msgid.replace("%1", &self.detail))
    }
}

/// What the car feels on a piece.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Ground {
    /// Guessed from the names of the model's materials (`road`, `grass`, `metal` ...), else concrete.
    #[default]
    Named,
    All(Surface),
    /// Cars drive through it.
    Scenery,
}

/// A block of the game that stands somewhere else than its cells allow. Only its name is stored; the shape comes from the
/// player's own game (`probe`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GameBlock {
    pub environment: String,
    pub name: String,
    /// Shape variant of the block, `tmf_editor::challenge::flags::VARIANT_MASK`.
    pub variant: u32,
    /// As it looks on the ground, not in the air.
    pub ground: bool,
}

impl GameBlock {
    const START: &str = "block";
    /// Of [`GameBlock::text`].
    const LINES: usize = 5;

    fn text(&self) -> String {
        format!("{}\n{}\n{}\n{}\n{}", Self::START, self.environment, self.name, self.variant, u8::from(self.ground))
    }

    /// Only what [`GameBlock::text`] writes, letter by letter.
    fn parse(text: &[u8]) -> Option<GameBlock> {
        let plain = |s: &str| (1..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        let text = std::str::from_utf8(text).ok()?;
        let [start, environment, name, variant, ground] = text.split('\n').collect::<Vec<_>>().try_into().ok()?;
        let b = GameBlock { environment: environment.into(), name: name.into(), variant: variant.parse().ok()?, ground: ground == "1" };
        (start == Self::START && plain(environment) && plain(name) && b.variant <= 0xFFF && b.text() == text).then_some(b)
    }
}

/// What a [`ModelFile`] holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Model,
    Block(GameBlock),
    Cut(Cut),
    Cube(Cube),
    /// The walls of a tunnel.
    Tunnel(Bore),
}

/// A model as it lies in the folder of the player or in a track.
#[derive(Debug)]
pub struct ModelFile {
    pub name: String,
    /// Author, licence and source as one line, see [`Credit::line`].
    pub credit: Option<String>,
    /// Checksum of `glb`, for finding the same model again; equal ones are compared before they count as the same.
    pub id: u128,
    /// For everything but [`Kind::Model`] a name and not a GLB.
    pub glb: Vec<u8>,
    /// `glb` as the track stores it.
    pub packed: Vec<u8>,
}

impl PartialEq for ModelFile {
    fn eq(&self, o: &ModelFile) -> bool {
        self.id == o.id && self.glb == o.glb
    }
}

/// FNV-1a.
fn checksum(bytes: &[u8]) -> u128 {
    bytes.iter().fold(0x6c62_272e_07bb_0142_62b8_2175_6295_c58d, |h, b| (h ^ u128::from(*b)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b))
}

impl ModelFile {
    pub fn of_block(b: &GameBlock) -> ModelFile {
        ModelFile::named(&b.name, b.text())
    }

    pub fn of_cut(c: &Cut) -> ModelFile {
        ModelFile::named(&c.block.name, c.text())
    }

    pub fn of_bore(b: &Bore) -> ModelFile {
        ModelFile::named("Tunnel", b.text())
    }

    pub fn of_cube(c: &Cube) -> ModelFile {
        ModelFile::named(&c.title(), c.text())
    }

    fn named(name: &str, text: String) -> ModelFile {
        let glb = text.into_bytes();
        ModelFile { name: value_text(name, 60), credit: None, id: checksum(&glb), packed: pack::deflate(&glb), glb }
    }

    /// The same with the author the player names, unless the file itself says who made it.
    #[must_use]
    pub fn credited(&self, by: &str) -> ModelFile {
        let by = Some(value_text(by, 300)).filter(|c| !c.is_empty());
        ModelFile { name: self.name.clone(), credit: Credit::of(&self.glb).line().or(by), id: self.id, glb: self.glb.clone(), packed: self.packed.clone() }
    }

    /// Whether the file names its author itself.
    pub fn names_author(&self) -> bool {
        Credit::of(&self.glb).line().is_some()
    }

    pub fn kind(&self) -> Kind {
        let cut = || Cut::parse(&self.glb).map(Kind::Cut);
        let cube = || Cube::parse(&self.glb).map(Kind::Cube);
        let bore = || Bore::parse(&self.glb).map(Kind::Tunnel);
        GameBlock::parse(&self.glb).map(Kind::Block).or_else(cut).or_else(cube).or_else(bore).unwrap_or(Kind::Model)
    }

    /// The block of the game this stands for, with or without openings.
    pub fn block(&self) -> Option<GameBlock> {
        match self.kind() {
            Kind::Block(b) => Some(b),
            Kind::Cut(c) => Some(c.block),
            Kind::Model | Kind::Cube(_) | Kind::Tunnel(_) => None,
        }
    }

    /// How many openings and tunnels it is cut by, itself counted for a tunnel.
    fn cuts(&self) -> usize {
        match self.kind() {
            Kind::Cut(c) => c.openings.len() + c.ways.len(),
            Kind::Tunnel(b) => 1 + b.ways.len(),
            _ => 0,
        }
    }

    pub fn bore(&self) -> Option<Bore> {
        if let Kind::Tunnel(b) = self.kind() { Some(b) } else { None }
    }

    pub fn openings(&self) -> Vec<cut::Opening> {
        if let Kind::Cut(c) = self.kind() { c.openings } else { Vec::new() }
    }

    pub fn new(name: &str, glb: Vec<u8>) -> Result<ModelFile, Refusal> {
        if glb.len() > MAX_MODEL_BYTES {
            return Err(Refusal::with(TOO_LARGE_FILE, MAX_MODEL_BYTES >> 20));
        }
        let packed = pack::deflate(&glb);
        Ok(ModelFile { name: value_text(name, 60), credit: Credit::of(&glb).line(), id: checksum(&glb), glb, packed })
    }
}

/// Where a piece stands: its foot, its turn, its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: f32,
}

impl Default for Pose {
    fn default() -> Pose {
        Pose { position: Vec3::ZERO, rotation: Quat::IDENTITY, scale: 1.0 }
    }
}

/// Degrees about the up axis, the side axis and the long axis, applied in the reverse order: a piece is first tilted
/// and then turned.
pub fn from_angles([yaw, pitch, roll]: [f32; 3]) -> Quat {
    Quat::from_euler(glam::EulerRot::YXZ, yaw.to_radians(), pitch.to_radians(), roll.to_radians())
}

/// Inverse of [`from_angles`], within half a turn to either side and rounded to a hundredth of a degree.
pub fn angles(q: Quat) -> [f32; 3] {
    let (y, x, z) = q.to_euler(glam::EulerRot::YXZ);
    // `+ 0.0` turns -0.0 into 0.0.
    [y, x, z].map(|a| (a.to_degrees() * 100.0).round() / 100.0 + 0.0)
}

impl Pose {
    pub fn matrix(&self) -> Mat4 {
        Mat4::from_scale_rotation_translation(Vec3::splat(self.scale), self.rotation, self.position)
    }

    /// Within the limits, the rotation of length 1; `None` for numbers that are none.
    pub fn cleaned(mut self) -> Option<Pose> {
        let l = self.rotation.length();
        let usable = self.position.is_finite() && self.scale.is_finite() && l.is_finite() && l > 0.1;
        if !usable {
            return None;
        }
        self.position = self.position.clamp(Vec3::splat(-MAX_POSITION), Vec3::splat(MAX_POSITION));
        self.scale = self.scale.clamp(*SCALES.start(), *SCALES.end());
        if (l - 1.0).abs() > 1e-5 {
            self.rotation = self.rotation.normalize();
        }
        Some(self)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// Index into [`Pieces::models`].
    pub model: usize,
    pub pose: Pose,
    pub ground: Ground,
}

/// The own blocks of a track. Every model is in it once.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pieces {
    pub models: Vec<Arc<ModelFile>>,
    pub list: Vec<Piece>,
}

impl Pieces {
    /// Only the models that lie in the track themselves, for those who do not have the game.
    #[must_use]
    pub fn without_game_blocks(&self) -> Pieces {
        let list = self.list.iter().filter(|p| self.models.get(p.model).is_some_and(|m| m.kind() == Kind::Model)).copied().collect();
        Pieces { models: self.models.clone(), list }.used()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The number of the model here; adds one that is not yet there.
    pub fn number_of(&mut self, model: &Arc<ModelFile>) -> usize {
        self.models.iter().position(|m| Arc::ptr_eq(m, model) || m == model).unwrap_or_else(|| {
            self.models.push(model.clone());
            self.models.len() - 1
        })
    }

    /// Without the models nothing stands for.
    #[must_use]
    pub fn used(&self) -> Pieces {
        let mut out = Pieces::default();
        for p in &self.list {
            let Some(m) = self.models.get(p.model) else { continue };
            let model = out.number_of(m);
            out.list.push(Piece { model, ..*p });
        }
        out
    }
}

/// A model that was read and checked, its origin in the middle of its foot.
pub struct Shape {
    pub file: Arc<ModelFile>,
    pub visual: Arc<Visual>,
    pub lo: Vec3,
    pub hi: Vec3,
    pub triangles: usize,
    /// Openings that do not meet the block.
    pub missed: usize,
    /// Where the material around each opening is.
    pub through: Vec<doors::Through>,
    /// Of a tunnel: from where to where there are walls all around, from its beginning (m).
    pub whole: [f32; 2],
    /// For its tunnels, see [`tunnel::MAX_WORK`].
    pub work: usize,
    model: Model,
    /// Of a block of the game, in place of `model`.
    of_game: Option<OfGame>,
}

struct OfGame {
    solid: Collision,
    /// Lowest corner of the block's cells, seen from its origin.
    corner: Vec3,
    /// Per mesh, as `tmf_scene::RenderSceneExtras` has them.
    uv1: Vec<Option<Vec<[f32; 2]>>>,
    uv_sets: Vec<Vec<Vec<[f32; 2]>>>,
    #[cfg(feature = "fv")]
    lawn: Option<f32>,
    /// What [`probe::Probed::lift`] moved in the picture.
    #[cfg(feature = "fv")]
    lifted: Vec<(u32, u32, f32)>,
}

#[cfg(feature = "fv")]
impl OfGame {
    /// The picture as the game has it: openings are cut into that.
    fn meshes(&self, v: &Visual) -> Vec<tmf_scene::Mesh> {
        let mut all = v.meshes.clone();
        for (m, k, y) in &self.lifted {
            all[*m as usize].vertices[*k as usize].position[1] = *y;
        }
        all
    }
}

impl Shape {
    pub fn read(file: Arc<ModelFile>) -> Result<Shape, Refusal> {
        match file.kind() {
            Kind::Model | Kind::Cube(_) => {}
            Kind::Block(_) => return Shape::of_blocks(&[file]).map(|mut s| s.remove(0)),
            Kind::Cut(c) => return Shape::of_cut(file, &c),
            Kind::Tunnel(b) => return Shape::of_bore(file, &b),
        }
        let model = if let Kind::Cube(c) = file.kind() { cube::model(&c) } else { crate::glb::parse(&file.glb).map_err(|e| Refusal::with(NOT_READABLE, e))? };
        Shape::of_model(file, model)
    }

    /// `model`: what the file stands for.
    pub fn of_model(file: Arc<ModelFile>, mut model: Model) -> Result<Shape, Refusal> {
        let triangles = model.parts.iter().map(|p| p.triangles.len()).sum();
        if triangles > MAX_MODEL_TRIANGLES {
            return Err(Refusal::with(TOO_MANY_TRIANGLES, MAX_MODEL_TRIANGLES));
        }
        let mut used: Vec<usize> = model.parts.iter().map(|p| p.material).collect();
        used.sort_unstable();
        used.dedup();
        if used.len() > MAX_MODEL_MATERIALS {
            return Err(Refusal::with(TOO_MANY_MATERIALS, MAX_MODEL_MATERIALS));
        }
        model.parts.iter_mut().for_each(keep_used_points);
        let (mut lo, mut hi) = (Vec3::INFINITY, Vec3::NEG_INFINITY);
        for p in &model.parts {
            for v in p.triangles.iter().flatten().filter_map(|&i| p.positions.get(i as usize)).map(|v| Vec3::from_array(*v)).filter(|v| v.is_finite()) {
                (lo, hi) = (lo.min(v), hi.max(v));
            }
        }
        let size = hi - lo;
        if !size.is_finite() || size.max_element() <= 0.0 {
            return Err(Refusal::new(NO_SIZE));
        }
        // By components in a fixed order: the physics of every machine has to see the same bits.
        let foot = [lo.x + size.x * 0.5, lo.y, lo.z + size.z * 0.5];
        model.parts.iter_mut().flat_map(|p| &mut p.positions).for_each(|v| (0..3).for_each(|k| v[k] -= foot[k]));
        let sizes: Vec<_> = model.images.iter().filter_map(|i| i.size()).collect();
        model.image_side = crate::model::side_within(&sizes, MAX_IMAGE_BYTES).min(model.image_side).min(MAX_IMAGE_SIDE);
        let mut visual = mesh::picture(&model, &settings(Ground::Named), None);
        if visual.meshes.is_empty() {
            return Err(Refusal::new(NO_SIZE));
        }
        build::rename(&mut visual, file.id);
        let foot = Vec3::from_array(foot);
        Ok(Shape { file, visual: Arc::new(visual), lo: lo - foot, hi: hi - foot, triangles, missed: 0, through: Vec::new(), whole: [0.0; 2], work: 0, model, of_game: None })
    }

    /// Blocks of the game, all in one go: each time costs as much as loading a track.
    #[cfg(feature = "fv")]
    fn of_blocks(files: &[Arc<ModelFile>]) -> Result<Vec<Shape>, Refusal> {
        let names: Vec<GameBlock> = files.iter().filter_map(|f| f.block()).collect();
        let found = probe::blocks(&names)?;
        Ok(files.iter().zip(found).map(|(f, p)| Shape::of_probed(f.clone(), p)).collect())
    }

    /// Bytes it takes in memory, about: some are only a name in their file.
    fn weight(&self) -> usize {
        self.file.glb.len() + if self.file.kind() == Kind::Model { 0 } else { self.triangles * 200 + self.visual.image_bytes() as usize }
    }

    /// Lowest corner of the cells of a block of the game, seen from its origin.
    pub fn corner(&self) -> Option<Vec3> {
        self.of_game.as_ref().map(|g| g.corner)
    }

    /// The block with its openings; one that does not meet it does nothing.
    #[cfg(feature = "fv")]
    fn of_cut(file: Arc<ModelFile>, c: &Cut) -> Result<Shape, Refusal> {
        let whole = build::shape(&Arc::new(ModelFile::of_block(&c.block)))?;
        let Some(g) = &whole.of_game else { return Err(Refusal::with(NO_BLOCK, &c.block.name)) };
        let v = &whole.visual;
        let mut p = probe::Probed { meshes: g.meshes(v), materials: v.materials.clone(), instances: v.instances.clone(), uv1: g.uv1.clone(), uv_sets: g.uv_sets.clone(), solid: g.solid.clone(), corner: g.corner, lawn: g.lawn, work: 0 };
        let (mut missed, mut through) = (0, Vec::new());
        for o in &c.openings {
            let Some((mut walls, lost, way)) = cut::apply(&mut p.meshes, &mut p.solid, &mut p.uv1, &mut p.uv_sets, o) else {
                missed += 1;
                through.push(Default::default());
                continue;
            };
            through.push(way);
            // The walls look like what was cut most.
            let most = p.instances.iter().filter_map(|i| Some((i, lost.get(i.mesh as usize)?))).filter(|(_, l)| l.picture > 0.0).max_by(|a, b| a.1.gone.total_cmp(&b.1.gone));
            let Some((i, l)) = most.filter(|_| !walls.indices.is_empty()) else { continue };
            let per_metre = (l.picture / l.metres).sqrt() as f32;
            walls.vertices.iter_mut().for_each(|v| v.uv0 = v.uv0.map(|c| c * per_metre));
            let i = tmf_scene::Instance { mesh: p.meshes.len() as u32, ..*i };
            p.instances.push(i);
            p.meshes.push(walls);
            p.uv1.push(None);
            p.uv_sets.push(Vec::new());
        }
        for (way, at) in &c.ways {
            missed += usize::from(!p.cut(way, at)?);
        }
        mesh::chunk(&mut p.solid);
        Ok(Shape { missed, through, ..Shape::of_probed(file, p) })
    }

    /// The walls of a tunnel. They look like what it takes most of.
    #[cfg(feature = "fv")]
    fn of_bore(file: Arc<ModelFile>, b: &Bore) -> Result<Shape, Refusal> {
        let tube = tunnel::Tube::of(&b.way).ok_or(Refusal::with(DAMAGED, "tunnel"))?;
        let files: Vec<_> = b.blocks.iter().map(|(b, _)| Arc::new(ModelFile::of_block(b))).collect();
        build::read_blocks(files.clone())?;
        let mut stones = Vec::new();
        let mut work = 0;
        let mut looks: Option<(f64, tmf_scene::Instance, tmf_scene::Material, f64)> = None;
        for (file, (_, at)) in files.iter().zip(&b.blocks) {
            let s = build::shape(file)?;
            let Some(g) = &s.of_game else { return Err(Refusal::with(NO_BLOCK, &file.name)) };
            let hit = g.solid.triangles.iter().map(|t| t.map(|i| g.solid.positions[i as usize]));
            let meshes = g.meshes(&s.visual);
            // No wall stands in the grass, and none looks like it.
            let instances = || s.visual.instances.iter().filter(|i| !s.visual.materials.get(i.material as usize).is_some_and(dig::is_grass));
            let seen = instances().filter_map(|i| meshes.get(i.mesh as usize)).flat_map(|m| m.indices.chunks_exact(3).filter_map(|t| cut::corners(&m.vertices, t)));
            stones.push(tunnel::Stone::new(at, hit, seen));
            let place = tunnel::Place::of(at);
            for i in instances() {
                let (Some(m), Some(material)) = (meshes.get(i.mesh as usize), s.visual.materials.get(i.material as usize)) else { continue };
                work += tube.work(m.indices.len() / 3);
                if work > tunnel::MAX_WORK {
                    return Err(Refusal::new(TOO_MUCH_TO_DIG));
                }
                let l = tunnel::lost(m, &place, &tube);
                if l.picture > 0.0 && l.gone > 1e-3 && looks.as_ref().is_none_or(|b| l.gone > b.0) {
                    looks = Some((l.gone, i.clone(), material.clone(), (l.picture / l.metres).sqrt()));
                }
            }
        }
        let walls = tunnel::lining(&b.way, &tube, &stones).ok_or(Refusal::new(TOO_MUCH_TO_DIG))?;
        if walls.triangles.len() > MAX_MODEL_TRIANGLES {
            return Err(Refusal::with(TOO_MANY_TRIANGLES, MAX_MODEL_TRIANGLES));
        }
        let Some((_, instance, material, per_metre)) = looks.filter(|_| !walls.triangles.is_empty()) else { return Err(Refusal::new(NO_SIZE)) };
        let vertices = (0..walls.points.len()).map(|i| tmf_scene::Vertex { position: walls.points[i].to_array(), normal: walls.normals[i].to_array(), color: [1.0; 4], uv0: walls.flat[i].map(|c| c * per_metre as f32) });
        let mut p = probe::Probed {
            meshes: vec![tmf_scene::Mesh { vertices: vertices.collect(), indices: walls.triangles.concat() }],
            materials: vec![material],
            instances: vec![tmf_scene::Instance { mesh: 0, material: 0, ..instance }],
            uv1: vec![None],
            uv_sets: vec![Vec::new()],
            solid: Collision { positions: walls.points.iter().map(|p| p.to_array()).collect(), surfaces: vec![Surface::CONCRETE.0; walls.triangles.len()], triangles: walls.triangles, ..Default::default() },
            corner: Vec3::ZERO,
            lawn: None,
            work: work + walls.work,
        };
        for (way, at) in &b.ways {
            p.cut(way, at)?;
        }
        mesh::chunk(&mut p.solid);
        Ok(Shape { whole: walls.whole.map(|w| w as f32), ..Shape::of_probed(file, p) })
    }

    #[cfg(not(feature = "fv"))]
    fn of_bore(_: Arc<ModelFile>, _: &Bore) -> Result<Shape, Refusal> {
        Err(Refusal::with(NOT_READABLE, "without the game"))
    }

    #[cfg(not(feature = "fv"))]
    fn of_cut(_: Arc<ModelFile>, _: &Cut) -> Result<Shape, Refusal> {
        Err(Refusal::with(NOT_READABLE, "without the game"))
    }

    #[cfg(not(feature = "fv"))]
    fn of_blocks(_: &[Arc<ModelFile>]) -> Result<Vec<Shape>, Refusal> {
        Err(Refusal::with(NOT_READABLE, "without the game"))
    }

    #[cfg(feature = "fv")]
    fn of_probed(file: Arc<ModelFile>, mut p: probe::Probed) -> Shape {
        let lifted = p.lift();
        let grey = |m: &tmf_scene::Material| crate::model::ModelMaterial { color: [0.45, 0.45, 0.47, 1.0], ..crate::model::ModelMaterial::named(&m.source_path) };
        let model_materials = p.materials.iter().map(grey).collect();
        let v = Visual { meshes: p.meshes, instances: p.instances, model_materials, materials: p.materials, ..Default::default() };
        let seen = v.meshes.iter().flat_map(|m| &m.vertices).map(|v| v.position).chain(p.solid.positions.iter().copied());
        let (lo, hi) = seen.map(Vec3::from_array).fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(lo, hi), p| (lo.min(p), hi.max(p)));
        let drawn: usize = v.meshes.iter().map(|m| m.indices.len() / 3).sum();
        let triangles = drawn.max(p.solid.triangles.len());
        Shape { file, visual: Arc::new(v), lo, hi, triangles, missed: 0, through: Vec::new(), whole: [0.0; 2], work: p.work, model: Model::default(), of_game: Some(OfGame { solid: p.solid, uv1: p.uv1, uv_sets: p.uv_sets, corner: p.corner, lawn: p.lawn, lifted }) }
    }

    /// Triangles about the origin of the model; empty for scenery.
    pub fn collision(&self, ground: Ground) -> Collision {
        if ground == Ground::Scenery {
            return Collision::default();
        }
        if let Some(g) = &self.of_game {
            let mut c = g.solid.clone();
            if let Ground::All(s) = ground {
                c.surfaces.fill(s.0);
            }
            return c;
        }
        let ground = match (ground, self.file.kind()) {
            (Ground::Named, Kind::Cube(c)) => Ground::All(c.surface()),
            _ => ground,
        };
        // An error says that there is nothing to touch.
        mesh::build(&self.model, &settings(ground), &mut Vec::new()).map(|(c, _)| c).unwrap_or_default()
    }

    /// A size to begin with: many models are drawn in centimetres or thumbnails of the real thing.
    pub fn first_scale(&self) -> f32 {
        let size = (self.hi - self.lo).max_element();
        let mut scale = 1.0;
        while size * scale > 300.0 && scale > *SCALES.start() {
            scale *= 0.1;
        }
        while size * scale < 0.3 && scale < *SCALES.end() {
            scale *= 10.0;
        }
        (scale * 1000.0_f32).round() / 1000.0
    }
}

/// Drops the points no triangle uses; the others stay in their order.
fn keep_used_points(p: &mut Part) {
    const NONE: u32 = u32::MAX;
    fn thin<T>(all: &mut Vec<T>, to: &[u32]) {
        let mut to = to.iter();
        all.retain(|_| to.next().is_some_and(|t| *t != NONE));
        all.shrink_to_fit();
    }
    let mut to = vec![NONE; p.positions.len()];
    for i in p.triangles.iter().flatten() {
        if let Some(t) = to.get_mut(*i as usize) {
            *t = 0;
        }
    }
    let mut n = 0;
    for t in to.iter_mut().filter(|t| **t != NONE) {
        *t = n;
        n += 1;
    }
    if n as usize == to.len() {
        return;
    }
    p.triangles.iter_mut().flatten().for_each(|i| *i = to.get(*i as usize).copied().unwrap_or(NONE));
    thin(&mut p.positions, &to);
    thin(&mut p.normals, &to);
    thin(&mut p.uvs, &to);
    thin(&mut p.colors, &to);
}

fn settings(ground: Ground) -> Settings {
    let text = match ground {
        // More names than for whole tracks, whose physics must not change any more.
        Ground::Named => "material *metal* = metal\nmaterial *wood* = wood".into(),
        Ground::All(s) => format!("material * = {}", s.name()),
        Ground::Scenery => "material * = scenery".into(),
    };
    Settings::parse_draft(&text).expect("a fixed text").settings
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::glb_write::write;
    use crate::model::{ImageData, ModelMaterial, Part};

    /// A box from `lo` to `hi`, faces outwards.
    pub fn block(name: &str, lo: [f32; 3], hi: [f32; 3]) -> Vec<u8> {
        write(&block_model(name, lo, hi)).unwrap()
    }

    pub fn block_model(name: &str, lo: [f32; 3], hi: [f32; 3]) -> Model {
        let at = |k: usize| std::array::from_fn(|i| if k >> i & 1 == 0 { lo[i] } else { hi[i] });
        // Counter-clockwise from outside; bit 0 = x, 1 = y, 2 = z.
        let quads = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
        let mut p = Part { positions: (0..8).map(at).collect(), node: name.into(), ..Default::default() };
        p.triangles = quads.iter().flat_map(|q: &[u32; 4]| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        Model { materials: vec![ModelMaterial::named(name)], parts: vec![p], ..Default::default() }
    }

    pub fn file(name: &str, glb: Vec<u8>) -> Arc<ModelFile> {
        Arc::new(ModelFile::new(name, glb).unwrap())
    }

    #[test]
    fn a_model_is_held_at_the_middle_of_its_foot() {
        let s = Shape::read(file("far", block("road", [100.0, 50.0, -40.0], [110.0, 54.0, -20.0]))).unwrap();
        assert_eq!((s.lo, s.hi, s.triangles), (Vec3::new(-5.0, 0.0, -10.0), Vec3::new(5.0, 4.0, 10.0), 12));
        let c = s.collision(Ground::Named);
        assert_eq!((c.triangles.len(), c.lowest), (12, 0.0));
        assert!(c.surfaces.iter().all(|s| *s == Surface::ASPHALT.0), "by the name of its material");
        assert!(s.collision(Ground::All(Surface::DIRT)).surfaces.iter().all(|s| *s == Surface::DIRT.0));
        assert!(s.collision(Ground::Scenery).triangles.is_empty());
        assert_eq!(s.visual.meshes.iter().map(|m| m.indices.len()).sum::<usize>(), 36);
    }

    #[test]
    fn the_faces_of_the_test_block_look_outwards() {
        let s = Shape::read(file("b", block("x", [0.0; 3], [2.0, 2.0, 2.0]))).unwrap();
        let c = s.collision(Ground::Named);
        for t in &c.triangles {
            let [a, b, d] = t.map(|i| Vec3::from_array(c.positions[i as usize]) - Vec3::Y);
            assert!((b - a).cross(d - a).dot(a + b + d) > 0.0);
        }
    }

    #[test]
    fn points_without_a_triangle_are_dropped() {
        let mut m = block_model("road", [0.0; 3], [4.0; 3]);
        let p = &mut m.parts[0];
        let used = p.positions.clone();
        p.positions = (0..5000).map(|i| [i as f32; 3]).chain(used).collect();
        p.uvs = (0..p.positions.len()).map(|i| [i as f32, 0.0]).collect();
        p.triangles.iter_mut().flatten().for_each(|i| *i += 5000);
        let s = Shape::read(file("m", write(&m).unwrap())).unwrap();
        let small = Shape::read(file("s", block("road", [0.0; 3], [4.0; 3]))).unwrap();
        let (a, b) = (s.collision(Ground::Named), small.collision(Ground::Named));
        assert_eq!((a.positions.len(), &a.positions, &a.triangles), (8, &b.positions, &b.triangles));
        assert_eq!((s.lo, s.hi, s.model.parts[0].uvs.first()), (small.lo, small.hi, Some(&[5000.0, 0.0])));
    }

    #[test]
    fn sizes_to_begin_with() {
        let scale = |m: f32| Shape::read(file("s", block("x", [0.0; 3], [m, 0.1 * m, m]))).unwrap().first_scale();
        assert_eq!([scale(16.0), scale(1600.0), scale(0.016)], [1.0, 0.1, 100.0]);
    }

    #[test]
    fn what_is_too_much_is_refused() {
        let msg = |m: Vec<u8>| Shape::read(file("m", m)).err().unwrap().msgid;
        assert_eq!(msg(b"no glb".to_vec()), NOT_READABLE);
        assert_eq!(ModelFile::new("m", vec![0; MAX_MODEL_BYTES + 1]).unwrap_err().msgid, TOO_LARGE_FILE);
        let flat = |n: u32| {
            let mut p = Part { positions: vec![[0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]], ..Default::default() };
            p.triangles = vec![[0, 1, 2]; n as usize];
            Model { materials: vec![ModelMaterial::named("m")], parts: vec![p], ..Default::default() }
        };
        assert_eq!(msg(write(&flat(MAX_MODEL_TRIANGLES as u32 + 1)).unwrap()), TOO_MANY_TRIANGLES);
        let mut many = flat(1);
        many.materials = (0..=MAX_MODEL_MATERIALS).map(|i| ModelMaterial::named(&format!("m{i}"))).collect();
        many.parts = (0..=MAX_MODEL_MATERIALS).map(|m| Part { material: m, ..many.parts[0].clone() }).collect();
        assert_eq!(msg(write(&many).unwrap()), TOO_MANY_MATERIALS);
        let mut dot = flat(1);
        dot.parts[0].positions = vec![[3.0; 3]; 3];
        assert_eq!(msg(write(&dot).unwrap()), NO_SIZE);
        let e = Refusal::with(TOO_MANY_PIECES, 5).to_string();
        assert_eq!(e, "No more than 5 own blocks fit on one track.");
    }

    #[test]
    fn any_damage_of_a_model_is_survived() {
        let mut m = block_model("road", [0.0; 3], [4.0; 3]);
        m.images = vec![ImageData::Rgba { width: 2, height: 2, pixels: vec![200; 16] }];
        m.materials[0].image = Some(0);
        let good = write(&m).unwrap();
        let mut x = 7u64;
        for _ in 0..3000 {
            let mut bad = good.clone();
            for _ in 0..3 {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let at = (x >> 33) as usize % bad.len();
                bad[at] = (x >> 25) as u8;
            }
            if x & 7 == 0 {
                bad.truncate((x >> 40) as usize % bad.len());
            }
            if let Ok(s) = Shape::read(file("m", bad)) {
                let c = s.collision(Ground::Named);
                assert!(c.positions.iter().flatten().all(|v| v.is_finite()));
                let _ = icon::draw(&s, 32);
            }
        }
    }

    #[test]
    fn angles_come_back() {
        for a in [[0.0, 0.0, 0.0], [30.0, 0.0, 0.0], [-150.0, 45.0, 10.0], [90.0, -80.0, 170.0]] {
            let b = angles(from_angles(a));
            assert!((0..3).all(|k| (a[k] - b[k]).abs() < 0.02), "{a:?} {b:?}");
        }
        // A positive tilt lowers the front (+Z).
        assert!((from_angles([0.0, 30.0, 0.0]) * Vec3::Z).y < -0.4);
    }

    #[test]
    fn poses_stay_within_the_limits() {
        let p = Pose { position: Vec3::new(1e9, 0.0, 0.0), rotation: Quat::from_xyzw(0.0, 2.0, 0.0, 0.0), scale: 1e9 }.cleaned().unwrap();
        assert_eq!((p.position.x, p.scale, p.rotation), (MAX_POSITION, 100.0, Quat::from_xyzw(0.0, 1.0, 0.0, 0.0)));
        for bad in [Pose { scale: f32::NAN, ..Default::default() }, Pose { rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0), ..Default::default() }, Pose { position: Vec3::splat(f32::INFINITY), ..Default::default() }] {
            assert!(bad.cleaned().is_none());
        }
        let exact = Pose { rotation: from_angles([33.0, 12.0, 5.0]), ..Default::default() };
        assert_eq!(exact.cleaned(), Some(exact), "a usable pose keeps its bits");
    }

    #[test]
    fn a_model_is_in_the_list_once() {
        let (a, b) = (file("a", block("x", [0.0; 3], [1.0; 3])), file("b", block("x", [0.0; 3], [2.0; 3])));
        let twin = file("other name", block("x", [0.0; 3], [1.0; 3]));
        let mut p = Pieces::default();
        assert_eq!([p.number_of(&a), p.number_of(&b), p.number_of(&twin)], [0, 1, 0]);
        p.list = vec![Piece { model: 1, pose: Pose::default(), ground: Ground::Named }];
        let u = p.used();
        assert_eq!((u.models.len(), u.models[0].name.as_str(), u.list[0].model), (1, "b", 0));
    }
}
