//! `.Challenge.Gbx` (`CGameCtnChallenge`, class 0x03043000) as a complete file model: read, write.
//!
//! Layout of files written by TmForever 2.11.26 (measured on campaign and user maps, see NOTIZEN.md).
//! Chunks the editor understands become fields; unknown skippable chunks are kept as raw payloads and
//! written back unchanged. MediaTracker clips (chunk 0x03043021 with nodes) are not parsed: from that
//! chunk on the body is kept as a raw tail, which is only valid while the lookback strings and node
//! indices written before it are unchanged ([`Error::TailInvalidated`]).

use tmf_replay::gbx::{Container, FACADE, HeaderChunk, Id, Reader, SKIP, Writer, normalize_class};

use crate::ids::{FileRef, IdTable, Ident};
use crate::{Error, Result};

pub const CLASS_CHALLENGE: u32 = 0x0304_3000;
pub const CLASS_COLLECTOR_LIST: u32 = 0x0301_B000;
pub const CLASS_PARAMETERS: u32 = 0x0305_B000;
pub const CLASS_BLOCK_SKIN: u32 = 0x0305_9000;
const NULL_NODE: u32 = 0xFFFF_FFFF;

/// Block direction (rotation about +Y in quarter turns), as stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Dir {
    North = 0,
    East = 1,
    South = 2,
    West = 3,
}

impl Dir {
    pub fn from_u8(v: u8) -> Dir {
        match v & 3 {
            0 => Dir::North,
            1 => Dir::East,
            2 => Dir::South,
            _ => Dir::West,
        }
    }
    pub fn rotate(self, quarter_turns: u8) -> Dir {
        Dir::from_u8(self as u8 + quarter_turns)
    }
}

/// Block flags as stored in chunk 0x0304301F (u32 from block list version 1 on).
pub mod flags {
    /// Shape variant (road straight/curve/T, dirt hill slope, pool edge ...).
    pub const VARIANT_MASK: u32 = 0x0FFF;
    /// Placed on the terrain (ground units/mobils) instead of in the air.
    pub const GROUND: u32 = 0x1000;
    /// Skin (author + `CGameCtnBlockSkin` node) follows the block.
    pub const SKIN: u32 = 0x8000;
    /// Waypoint special property node follows (later games; not seen in TMUF maps).
    pub const WAYPOINT_PROPERTY: u32 = 0x10_0000;
    /// Entry that does not count towards the block count (later games). Never seen in TMUF maps,
    /// and ForeverValidator rejects maps containing one: the writer never produces it.
    pub const FREE: u32 = 0xFFFF_FFFF;
}

/// Sign text and image of a skinnable block (advertisement panels, start/finish banners).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockSkin {
    pub author: Id,
    /// Author stored as plain string (see [`IdTable`]).
    pub author_plain: bool,
    pub text: String,
    pub pack_desc: Option<FileRef>,
    pub parent_pack_desc: Option<FileRef>,
    /// Chunk id the skin was stored with (0x03059000..=0x03059002).
    pub chunk: u32,
    /// Old class id 0x2403A000 in legacy maps; 0 = the file stored a null node (some TMU
    /// campaign maps set the skin flag without a skin).
    pub class_id: u32,
    /// The file referenced the skin node of an earlier block instead of storing a copy: ordinal of
    /// that node among the skin nodes in file order.
    pub shared: Option<usize>,
    /// For inline skins: ordinal among the inline skin nodes of the file it was read from.
    pub ordinal: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub name: String,
    pub dir: Dir,
    /// Grid coordinates (x, y, z); y = 0 is below the ground level of the terrain.
    pub pos: [u8; 3],
    pub flags: u32,
    pub skin: Option<BlockSkin>,
}

impl Block {
    pub fn new(name: &str, pos: [u8; 3], dir: Dir, flags: u32) -> Self {
        Block { name: name.to_string(), dir, pos, flags, skin: None }
    }
    pub fn is_free(&self) -> bool {
        self.flags == flags::FREE
    }
    pub fn is_ground(&self) -> bool {
        !self.is_free() && self.flags & flags::GROUND != 0
    }
    pub fn variant(&self) -> u32 {
        self.flags & flags::VARIANT_MASK
    }
}

/// `CGameCtnChallengeParameters` (node in chunk 0x03043011).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameters {
    pub tips: [String; 4],
    /// Bronze, silver, gold, author (ms; Platform: respawns; Stunts: points), -1 = unset.
    pub bronze: i32,
    pub silver: i32,
    pub gold: i32,
    pub author_time: i32,
    /// Trailing u32 of chunk 0x0305B004.
    pub times_extra: u32,
    pub time_limit: i32,
    pub author_score: i32,
    /// Chunks in file order: known ids or raw skippable payloads.
    pub order: Vec<Slot>,
}

impl Default for Parameters {
    fn default() -> Self {
        Parameters {
            tips: Default::default(),
            bronze: -1,
            silver: -1,
            gold: -1,
            author_time: -1,
            times_extra: 0,
            time_limit: 60_000,
            author_score: 0,
            order: [0x0305_B001, 0x0305_B004, 0x0305_B008]
                .into_iter()
                .map(Slot::Known)
                .collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Slot {
    Known(u32),
    /// Skippable chunk kept as is.
    Raw { id: u32, data: Vec<u8> },
    /// Non-skippable chunk of known length kept as is (legacy parameters 0x0305B005/6).
    Plain { id: u32, data: Vec<u8> },
}

/// Camera of a custom thumbnail (chunk 0x03043028), kept as raw bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbnailCamera(pub Vec<u8>);

/// Body from chunk 0x03043021 on, when it holds MediaTracker clips.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawTail {
    pub bytes: Vec<u8>,
    /// Lookback strings and next node index the tail was read with.
    pub ids_before: IdTable,
    pub next_node_before: u32,
}

const MUSIC_CHUNK: u32 = 0x0304_3024;

/// The music reference in a raw tail. The chunk is not skippable and lies behind clips we do not parse, so it is found by
/// its id followed by a reference that ends exactly at the id of the next chunk.
fn find_music(tail: &[u8]) -> Option<(std::ops::Range<usize>, FileRef)> {
    let id = MUSIC_CHUNK.to_le_bytes();
    tail.windows(4).enumerate().filter(|(_, w)| **w == id).find_map(|(i, _)| {
        let start = i + 4;
        let mut r = Reader::new(&tail[start..]);
        let f = FileRef::read(&mut r).ok().filter(|f| f.version <= 3)?;
        let end = start + r.pos;
        (tail.get(end..end + 4)? == 0x0304_3025u32.to_le_bytes()).then_some((start..end, f))
    })
}

/// Header chunk 0x03043002.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderInfo {
    pub version: u8,
    pub flag: u32,
    /// Copper price of the map.
    pub cost: u32,
    pub is_lap_race: bool,
    pub play_mode: u32,
    pub unknown_9: u32,
    pub author_score: u32,
    pub editor_mode: u32,
    pub unknown_12: u32,
    pub checkpoints: u32,
    pub laps: u32,
}

impl Default for HeaderInfo {
    fn default() -> Self {
        HeaderInfo {
            version: 11,
            flag: 0,
            cost: 0,
            is_lap_race: false,
            play_mode: 0,
            unknown_9: 0,
            author_score: 0,
            editor_mode: 0,
            unknown_12: 0,
            checkpoints: 0,
            laps: 0,
        }
    }
}

/// Header chunk 0x03043003.
#[derive(Clone, Debug, PartialEq)]
pub struct HeaderCommon {
    pub version: u8,
    pub kind: u8,
    pub locked: u32,
    pub password: String,
    pub map_origin: [f32; 2],
    pub map_target: [f32; 2],
    pub pack_mask: [u8; 16],
    pub map_type: String,
    pub map_style: String,
    /// Version >= 8 fields (later games), kept raw.
    pub rest: Vec<u8>,
}

impl Default for HeaderCommon {
    fn default() -> Self {
        HeaderCommon {
            version: 5,
            kind: 6,
            locked: 0,
            password: String::new(),
            map_origin: [0.0; 2],
            map_target: [0.0; 2],
            pack_mask: [0; 16],
            map_type: String::new(),
            map_style: String::new(),
            rest: Vec::new(),
        }
    }
}

/// Header chunk 0x03043008.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct AuthorInfo {
    pub version: u32,
    pub author_version: u32,
    pub login: String,
    pub nickname: String,
    pub zone: String,
    pub extra: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Thumbnail {
    pub version: u32,
    pub jpeg: Vec<u8>,
    pub comments: String,
}

/// A complete challenge file.
#[derive(Clone, Debug, PartialEq)]
pub struct Challenge {
    /// Class id as stored (0x03043000, legacy 0x24003000).
    pub class_id: u32,
    /// `(uid, collection, author)`.
    pub ident: Ident,
    pub name: String,
    /// `(mood, collection, author)`, e.g. `("Day", "Stadium", "Nadeo")`.
    pub decoration: Ident,
    pub vehicle: Ident,
    pub size: [u32; 3],
    pub need_unlock: bool,
    pub blocks_version: u32,
    pub blocks: Vec<Block>,
    pub info: HeaderInfo,
    pub common: HeaderCommon,
    /// Header chunk 0x03043004.
    pub header_version: u32,
    pub xml: String,
    pub thumbnail: Option<Thumbnail>,
    pub author: Option<AuthorInfo>,
    /// Header chunks this editor does not model, kept as is.
    pub extra_header: Vec<HeaderChunk>,
    /// Header chunk ids in file order.
    pub header_order: Vec<u32>,
    /// Block stock of the map (puzzle inventory): block ident + count.
    pub collector_list: Vec<(Ident, u32)>,
    /// Class ids of the collector list and parameters nodes as stored (legacy files use
    /// 0x2403C000 and 0x2400C000, also for their chunk ids).
    pub legacy_node_classes: Option<(u32, u32)>,
    pub parameters: Parameters,
    /// Third value of chunk 0x03043011 (map kind).
    pub kind: u32,
    /// Chunk 0x03043017: coordinates of the checkpoint blocks.
    pub checkpoints: Vec<[u32; 3]>,
    /// Chunk 0x03043018.
    pub lap_race: bool,
    pub laps: u32,
    pub mod_pack: Option<FileRef>,
    pub play_mode: u32,
    pub value_22: u32,
    pub custom_music: Option<FileRef>,
    pub map_coord_origin: [f32; 2],
    pub map_coord_target: [f32; 2],
    pub thumbnail_camera: Option<ThumbnailCamera>,
    pub comments: String,
    pub value_2a: u32,
    /// Body chunks in file order (up to the raw tail, if any).
    pub order: Vec<Slot>,
    pub tail: Option<RawTail>,
    /// `num_nodes` of the original file (kept when a raw tail holds nodes).
    pub num_nodes: u32,
}

impl Challenge {
    pub fn uid(&self) -> &str {
        self.ident.id.as_str()
    }
    pub fn environment(&self) -> String {
        crate::ids::collection_name(&self.ident.collection)
    }
    pub fn mood(&self) -> &str {
        self.decoration.id.as_str()
    }

    /// An empty challenge with the chunk layout of TmForever 2.11.26.
    pub fn empty(environment: &str, mood: &str, size: [u32; 3]) -> Self {
        let order = [
            0x0304_300D, 0x0304_3011, 0x0304_3017, 0x0304_3018, 0x0304_3019, 0x0304_301C, 0x0304_301F,
            0x0304_3021, 0x0304_3022, 0x0304_3024, 0x0304_3025, 0x0304_3026, 0x0304_3028, 0x0304_302A,
        ]
        .into_iter()
        .map(Slot::Known)
        .collect();
        Challenge {
            class_id: CLASS_CHALLENGE,
            legacy_node_classes: None,
            ident: Ident::named("", environment, ""),
            name: String::new(),
            decoration: Ident::named(mood, environment, "Nadeo"),
            vehicle: Ident::named("", "", ""),
            size,
            need_unlock: false,
            blocks_version: 1,
            blocks: Vec::new(),
            info: HeaderInfo::default(),
            common: HeaderCommon::default(),
            header_version: 6,
            xml: String::new(),
            thumbnail: None,
            author: None,
            extra_header: Vec::new(),
            header_order: vec![0x0304_3002, 0x0304_3003, 0x0304_3004, 0x0304_3005],
            collector_list: Vec::new(),
            parameters: Parameters::default(),
            kind: 6,
            checkpoints: Vec::new(),
            lap_race: false,
            laps: 3,
            mod_pack: None,
            play_mode: 0,
            value_22: 1,
            custom_music: None,
            map_coord_origin: [0.0; 2],
            map_coord_target: [0.0; 2],
            thumbnail_camera: None,
            comments: String::new(),
            value_2a: 0,
            order,
            tail: None,
            num_nodes: 3,
        }
    }

    /// The track's own music, also when it lies in the raw tail behind MediaTracker clips.
    pub fn music(&self) -> Option<FileRef> {
        match &self.tail {
            Some(t) => find_music(&t.bytes).map(|(_, f)| f).filter(|f| !f.path.is_empty()),
            None => self.custom_music.clone(),
        }
    }

    /// Sets or removes the track's own music.
    pub fn set_music(&mut self, music: Option<FileRef>) -> Result<()> {
        let Some(tail) = self.tail.as_mut() else {
            self.custom_music = music;
            if !self.order.contains(&Slot::Known(MUSIC_CHUNK)) {
                let at = self.order.iter().rposition(|s| matches!(s, Slot::Known(0x0304_3021 | 0x0304_3022))).map_or(self.order.len(), |i| i + 1);
                self.order.insert(at, Slot::Known(MUSIC_CHUNK));
            }
            return Ok(());
        };
        let (range, _) = find_music(&tail.bytes).ok_or_else(|| Error::Unsupported("no music chunk behind the MediaTracker clips".into()))?;
        let mut w = Writer::new();
        music.unwrap_or_default().write(&mut w);
        tail.bytes.splice(range, w.out);
        Ok(())
    }

    /// Removes the MediaTracker clips kept as raw tail; the chunks stored after them (custom music,
    /// map coordinates, thumbnail camera, comments) go back to defaults.
    pub fn drop_media_tracker(&mut self) {
        if self.tail.take().is_some() {
            self.custom_music = None;
            self.map_coord_origin = [0.0; 2];
            self.map_coord_target = [0.0; 2];
            self.thumbnail_camera = None;
            self.comments.clear();
            for id in [0x0304_3021, 0x0304_3022, 0x0304_3024, 0x0304_3025, 0x0304_3026, 0x0304_3028, 0x0304_302A] {
                if !self.order.contains(&Slot::Known(id)) {
                    self.order.push(Slot::Known(id));
                }
            }
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let c = Container::parse(bytes)?;
        let class = normalize_class(c.class_id);
        if class != CLASS_CHALLENGE {
            return Err(Error::Format(format!("class {:08x} is not a challenge", c.class_id)));
        }
        let mut ch = Challenge::empty("", "", [32, 32, 32]);
        ch.class_id = c.class_id;
        ch.num_nodes = c.num_nodes;
        ch.header_order.clear();
        ch.order.clear();
        ch.parameters.order.clear();
        for h in &c.header_chunks {
            let id = normalize_class(h.id);
            ch.header_order.push(id);
            read_header_chunk(&mut ch, id, h).map_err(|e| e.context(format!("header chunk {id:08x}")))?;
        }
        let mut body = BodyReader {
            r: Reader::new(&c.body),
            ids: IdTable::default(),
            next_node: 1,
            skins: Default::default(),
            legacy_classes: Vec::new(),
        };
        body.read(&mut ch)?;
        Ok(ch)
    }

    pub fn write(&self) -> Result<Vec<u8>> {
        let mut header_chunks = Vec::new();
        let mut order = self.header_order.clone();
        if self.thumbnail.is_some() && !order.contains(&0x0304_3007) {
            let at = order.iter().position(|&i| i > 0x0304_3007).unwrap_or(order.len());
            order.insert(at, 0x0304_3007);
        }
        for &id in &order {
            let (heavy, data) = match id {
                0x0304_3002 => (false, self.write_info()),
                0x0304_3003 => (false, self.write_common()),
                0x0304_3004 => (false, self.header_version.to_le_bytes().to_vec()),
                0x0304_3005 => {
                    let mut w = Writer::new();
                    w.string(&self.xml);
                    (true, w.out)
                }
                0x0304_3007 => match &self.thumbnail {
                    Some(t) => (true, write_thumbnail(t)),
                    None => continue,
                },
                0x0304_3008 => match &self.author {
                    Some(a) => {
                        let mut w = Writer::new();
                        w.u32(a.version);
                        w.u32(a.author_version);
                        for s in [&a.login, &a.nickname, &a.zone, &a.extra] {
                            w.string(s);
                        }
                        (false, w.out)
                    }
                    None => continue,
                },
                other => match self.extra_header.iter().find(|h| h.id == other) {
                    Some(h) => (h.heavy, h.data.clone()),
                    None => continue,
                },
            };
            let stored_id = if self.class_id == CLASS_CHALLENGE { id } else { (self.class_id & 0xFFFF_F000) | (id & 0xFFF) };
            header_chunks.push(HeaderChunk { id: stored_id, heavy, data });
        }
        let mut b = BodyWriter {
            w: Writer::new(),
            ids: IdTable::default(),
            next_node: 1,
            skins: Default::default(),
        };
        b.write(self)?;
        let num_nodes = if self.tail.is_some() { self.num_nodes.max(b.next_node) } else { b.next_node };
        let container = Container {
            version: 6,
            format: *b"BUCR",
            class_id: self.class_id,
            header_chunks,
            num_nodes,
            body: b.w.out,
        };
        Ok(container.write()?)
    }

    fn write_info(&self) -> Vec<u8> {
        let i = &self.info;
        let p = &self.parameters;
        let mut w = Writer::new();
        w.u8(i.version);
        if i.version < 3 {
            // Never seen in TMUF files; written like version 3.
        }
        w.u32(i.flag);
        if i.version >= 1 {
            for t in [p.bronze, p.silver, p.gold, p.author_time] {
                w.i32(t);
            }
        }
        if i.version >= 4 {
            w.u32(i.cost);
        }
        if i.version >= 5 {
            w.u32(i.is_lap_race.into());
        }
        if i.version >= 7 {
            w.u32(i.play_mode);
        }
        if i.version >= 9 {
            w.u32(i.unknown_9);
        }
        if i.version >= 10 {
            w.u32(i.author_score);
        }
        if i.version >= 11 {
            w.u32(i.editor_mode);
        }
        if i.version >= 12 {
            w.u32(i.unknown_12);
        }
        if i.version >= 13 {
            w.u32(i.checkpoints);
            w.u32(i.laps);
        }
        w.out
    }

    fn write_common(&self) -> Vec<u8> {
        let c = &self.common;
        let mut w = Writer::new();
        let mut ids = IdTable::default();
        w.u8(c.version);
        self.ident.write(&mut ids, &mut w);
        w.string(&self.name);
        w.u8(c.kind);
        if c.version >= 1 {
            w.u32(c.locked);
            w.string(&c.password);
        }
        if c.version >= 2 {
            self.decoration.write(&mut ids, &mut w);
        }
        if c.version >= 3 {
            w.f32(c.map_origin[0]);
            w.f32(c.map_origin[1]);
        }
        if c.version >= 4 {
            w.f32(c.map_target[0]);
            w.f32(c.map_target[1]);
        }
        if c.version >= 5 {
            w.bytes(&c.pack_mask);
        }
        if c.version >= 6 {
            w.string(&c.map_type);
            w.string(&c.map_style);
        }
        w.bytes(&c.rest);
        w.out
    }
}

/// Challenge bytes of a file: the file itself, or the map embedded in a replay (chunk 0x03093002,
/// the first body chunk of game replays).
pub fn challenge_bytes(file: &[u8]) -> Result<Vec<u8>> {
    let c = Container::parse(file)?;
    match normalize_class(c.class_id) {
        CLASS_CHALLENGE => Ok(file.to_vec()),
        0x0309_3000 | 0x0309_2000 => {
            let mut r = Reader::new(&c.body);
            if normalize_class(r.u32()?) & 0xFFF != 0x002 {
                return Err(Error::Unsupported("replay without the map as first chunk".into()));
            }
            let n = r.u32()? as usize;
            Ok(r.take(n)?.to_vec())
        }
        other => Err(Error::Format(format!("class {other:08x} is neither a challenge nor a replay"))),
    }
}

fn write_thumbnail(t: &Thumbnail) -> Vec<u8> {
    let mut w = Writer::new();
    w.u32(t.version);
    if t.version != 0 {
        w.u32(t.jpeg.len() as u32);
        w.bytes(b"<Thumbnail.jpg>");
        w.bytes(&t.jpeg);
        w.bytes(b"</Thumbnail.jpg>");
        w.bytes(b"<Comments>");
        w.string(&t.comments);
        w.bytes(b"</Comments>");
    }
    w.out
}

fn read_header_chunk(ch: &mut Challenge, id: u32, h: &HeaderChunk) -> Result<()> {
    let mut r = Reader::new(&h.data);
    match id {
        0x0304_3002 => {
            let i = &mut ch.info;
            i.version = r.u8()?;
            if i.version < 3 {
                return Err(Error::Unsupported(format!("header info version {}", i.version)));
            }
            i.flag = r.u32()?;
            if i.version >= 1 {
                let p = &mut ch.parameters;
                p.bronze = r.i32()?;
                p.silver = r.i32()?;
                p.gold = r.i32()?;
                p.author_time = r.i32()?;
            }
            if i.version >= 4 {
                i.cost = r.u32()?;
            }
            if i.version >= 5 {
                i.is_lap_race = r.u32()? != 0;
            }
            if i.version >= 7 {
                i.play_mode = r.u32()?;
            }
            if i.version >= 9 {
                i.unknown_9 = r.u32()?;
            }
            if i.version >= 10 {
                i.author_score = r.u32()?;
            }
            if i.version >= 11 {
                i.editor_mode = r.u32()?;
            }
            if i.version >= 12 {
                i.unknown_12 = r.u32()?;
            }
            if i.version >= 13 {
                i.checkpoints = r.u32()?;
                i.laps = r.u32()?;
            }
        }
        0x0304_3003 => {
            let mut ids = IdTable::default();
            let c = &mut ch.common;
            c.version = r.u8()?;
            ch.ident = Ident::read(&mut ids, &mut r)?;
            ch.name = r.string()?;
            c.kind = r.u8()?;
            if c.version >= 1 {
                c.locked = r.u32()?;
                c.password = r.string()?;
            }
            if c.version >= 2 {
                ch.decoration = Ident::read(&mut ids, &mut r)?;
            }
            if c.version >= 3 {
                c.map_origin = [r.f32()?, r.f32()?];
            }
            if c.version >= 4 {
                c.map_target = [r.f32()?, r.f32()?];
            }
            if c.version >= 5 {
                c.pack_mask = r.take(16)?.try_into().unwrap();
            }
            if c.version >= 6 {
                c.map_type = r.string()?;
                c.map_style = r.string()?;
            }
            c.rest = r.rest().to_vec();
        }
        0x0304_3004 => ch.header_version = r.u32()?,
        0x0304_3005 => ch.xml = r.string()?,
        0x0304_3007 => {
            let version = r.u32()?;
            let mut t = Thumbnail { version, ..Default::default() };
            if version != 0 {
                let n = r.u32()? as usize;
                expect(&mut r, b"<Thumbnail.jpg>")?;
                t.jpeg = r.take(n)?.to_vec();
                expect(&mut r, b"</Thumbnail.jpg>")?;
                expect(&mut r, b"<Comments>")?;
                t.comments = r.string()?;
                expect(&mut r, b"</Comments>")?;
            }
            ch.thumbnail = Some(t);
        }
        0x0304_3008 => {
            ch.author = Some(AuthorInfo {
                version: r.u32()?,
                author_version: r.u32()?,
                login: r.string()?,
                nickname: r.string()?,
                zone: r.string()?,
                extra: r.string()?,
            })
        }
        _ => {
            ch.extra_header.push(HeaderChunk { id, heavy: h.heavy, data: h.data.clone() });
            return Ok(());
        }
    }
    if r.remaining() != 0 {
        return Err(Error::Format(format!("{} bytes left", r.remaining())));
    }
    Ok(())
}

fn expect(r: &mut Reader<'_>, tag: &[u8]) -> Result<()> {
    if r.take(tag.len())? != tag {
        return Err(Error::Format(format!("expected {}", String::from_utf8_lossy(tag))));
    }
    Ok(())
}

struct BodyReader<'a> {
    r: Reader<'a>,
    ids: IdTable,
    next_node: u32,
    /// Skin node index -> (ordinal, skin).
    skins: std::collections::HashMap<u32, (usize, BlockSkin)>,
    /// Legacy class ids of the nodes read in the current chunk.
    legacy_classes: Vec<u32>,
}

impl BodyReader<'_> {
    fn chunk_id(&mut self) -> Result<u32> {
        Ok(normalize_legacy(self.r.u32()?))
    }

    /// Payload of a skippable chunk (after its id), or `None` if the chunk is not skippable.
    fn skippable(&mut self) -> Result<Option<Vec<u8>>> {
        if self.r.peek_u32()? != SKIP {
            return Ok(None);
        }
        self.r.u32()?;
        let n = self.r.u32()? as usize;
        Ok(Some(self.r.take(n)?.to_vec()))
    }

    /// Inline node header: returns the class or `None` for a null reference.
    fn node_start(&mut self, expected: &[u32]) -> Result<Option<u32>> {
        let index = self.r.u32()?;
        if index == NULL_NODE {
            return Ok(None);
        }
        if index < self.next_node {
            return Err(Error::Unsupported(format!("node back reference {index}")));
        }
        self.next_node = index + 1;
        let raw = self.r.u32()?;
        let class = normalize_legacy(raw);
        let base = class & 0xFFFF_F000;
        if raw != class {
            self.legacy_classes.push(raw & 0xFFFF_F000);
        }
        if !expected.contains(&base) {
            return Err(Error::Unsupported(format!("node class {class:08x}")));
        }
        Ok(Some(class))
    }

    fn read(&mut self, ch: &mut Challenge) -> Result<()> {
        loop {
            let at = self.r.pos;
            let id = self.chunk_id()?;
            if id == FACADE {
                break;
            }
            if id == 0x0304_3021 {
                let save = (self.r.pos, self.ids.clone(), self.next_node);
                let nodes = [self.r.u32()?, self.r.u32()?, self.r.u32()?];
                if nodes.iter().any(|&n| n != NULL_NODE) {
                    ch.tail = Some(RawTail {
                        bytes: self.r.bytes[at..].to_vec(),
                        ids_before: save.1,
                        next_node_before: save.2,
                    });
                    return Ok(());
                }
                ch.order.push(Slot::Known(id));
                continue;
            }
            if let Some(data) = self.skippable()? {
                self.read_skippable(ch, id, data).map_err(|e| e.context(format!("chunk {id:08x}")))?;
                continue;
            }
            self.read_chunk(ch, id).map_err(|e| e.context(format!("chunk {id:08x} at {at}")))?;
            ch.order.push(Slot::Known(id));
        }
        if self.r.remaining() != 0 {
            return Err(Error::Format(format!("{} bytes after the end marker", self.r.remaining())));
        }
        Ok(())
    }

    fn read_skippable(&mut self, ch: &mut Challenge, id: u32, data: Vec<u8>) -> Result<()> {
        let mut r = Reader::new(&data);
        match id {
            0x0304_3017 => {
                let n = r.u32()?;
                ch.checkpoints = (0..n).map(|_| Ok([r.u32()?, r.u32()?, r.u32()?])).collect::<Result<_>>()?;
            }
            0x0304_3018 => {
                ch.lap_race = r.u32()? != 0;
                ch.laps = r.u32()?;
            }
            0x0304_3019 => {
                let f = FileRef::read(&mut r)?;
                ch.mod_pack = (f != FileRef::default()).then_some(f);
            }
            0x0304_301C => ch.play_mode = r.u32()?,
            _ => {
                ch.order.push(Slot::Raw { id, data });
                return Ok(());
            }
        }
        if r.remaining() != 0 {
            // Unexpected layout: keep the chunk as it was.
            ch.order.push(Slot::Raw { id, data });
            return Ok(());
        }
        ch.order.push(Slot::Known(id));
        Ok(())
    }

    fn read_chunk(&mut self, ch: &mut Challenge, id: u32) -> Result<()> {
        match id {
            0x0304_300D => ch.vehicle = Ident::read(&mut self.ids, &mut self.r)?,
            0x0304_3011 => {
                self.legacy_classes.clear();
                if self.node_start(&[CLASS_COLLECTOR_LIST])?.is_some() {
                    self.collector_list(ch)?;
                }
                if self.node_start(&[CLASS_PARAMETERS])?.is_some() {
                    self.parameters(ch)?;
                }
                ch.legacy_node_classes = match self.legacy_classes[..] {
                    [] => None,
                    [LEGACY_COLLECTOR_LIST, LEGACY_PARAMETERS] => Some((LEGACY_COLLECTOR_LIST, LEGACY_PARAMETERS)),
                    _ => return Err(Error::Unsupported("mixed legacy node classes".into())),
                };
                ch.kind = self.r.u32()?;
            }
            0x0304_301F => {
                ch.ident = Ident::read(&mut self.ids, &mut self.r)?;
                ch.name = self.r.string()?;
                ch.decoration = Ident::read(&mut self.ids, &mut self.r)?;
                ch.size = [self.r.u32()?, self.r.u32()?, self.r.u32()?];
                ch.need_unlock = self.r.u32()? != 0;
                ch.blocks_version = self.r.u32()?;
                let count = self.r.u32()?;
                ch.blocks.clear();
                let mut real = 0;
                while real < count {
                    let b = self.block(ch.blocks_version)?;
                    if !b.is_free() {
                        real += 1;
                    }
                    ch.blocks.push(b);
                }
            }
            0x0304_3022 => ch.value_22 = self.r.u32()?,
            0x0304_3024 => {
                let f = FileRef::read(&mut self.r)?;
                ch.custom_music = (f != FileRef::default()).then_some(f);
            }
            0x0304_3025 => {
                ch.map_coord_origin = [self.r.f32()?, self.r.f32()?];
                ch.map_coord_target = [self.r.f32()?, self.r.f32()?];
            }
            0x0304_3026 => {
                if self.r.u32()? != NULL_NODE {
                    return Err(Error::Unsupported("global clip (MediaTracker)".into()));
                }
            }
            0x0304_3028 => {
                let has_camera = self.r.u32()?;
                if has_camera != 0 {
                    // u8, 3x3 rotation, position, fov, near, far: 1 + 15 * 4 bytes.
                    let raw = self.r.take(1 + 15 * 4)?;
                    ch.thumbnail_camera = Some(ThumbnailCamera(raw.to_vec()));
                }
                ch.comments = self.r.string()?;
            }
            0x0304_302A => ch.value_2a = self.r.u32()?,
            _ => return Err(Error::Unsupported(format!("body chunk {id:08x}"))),
        }
        Ok(())
    }

    fn block(&mut self, version: u32) -> Result<Block> {
        let name = self.ids.read_id(&mut self.r)?.as_str().to_string();
        let dir = Dir::from_u8(self.r.u8()?);
        let pos = [self.r.u8()?, self.r.u8()?, self.r.u8()?];
        let flags = if version >= 1 { self.r.u32()? } else { u32::from(self.r.u16()?) };
        let mut b = Block { name, dir, pos, flags, skin: None };
        if b.is_free() {
            return Ok(b);
        }
        if flags & flags::SKIN != 0 {
            let (author, plain) = self.ids.read(&mut self.r)?;
            let mut skin = self.skin(author)?;
            skin.author_plain = plain;
            b.skin = Some(skin);
        }
        if flags & flags::WAYPOINT_PROPERTY != 0 {
            return Err(Error::Unsupported("waypoint property node".into()));
        }
        Ok(b)
    }

    fn skin(&mut self, author: Id) -> Result<BlockSkin> {
        let index = self.r.u32()?;
        if let Some((ordinal, earlier)) = self.skins.get(&index) {
            return Ok(BlockSkin { author, shared: Some(*ordinal), ordinal: *ordinal, ..earlier.clone() });
        }
        if index == NULL_NODE {
            return Ok(BlockSkin {
                author,
                author_plain: false,
                text: String::new(),
                pack_desc: None,
                parent_pack_desc: None,
                chunk: 0,
                class_id: 0,
                shared: None,
                ordinal: 0,
            });
        }
        if index < self.next_node {
            return Err(Error::Unsupported(format!("skin node reference {index:08x}")));
        }
        self.next_node = index + 1;
        let class_id = self.r.u32()?;
        if normalize_skin(class_id) != CLASS_BLOCK_SKIN {
            return Err(Error::Unsupported(format!("skin class {class_id:08x}")));
        }
        let mut skin =
            BlockSkin { author, author_plain: false, text: String::new(), pack_desc: None, parent_pack_desc: None, chunk: 0, class_id, shared: None, ordinal: 0 };
        loop {
            let id = normalize_skin(self.r.u32()?);
            match id {
                FACADE => break,
                0x0305_9000 => {
                    skin.text = self.r.string()?;
                    // Old layout: a second string (pack path).
                    skin.pack_desc = Some(FileRef { path: self.r.string()?, ..Default::default() });
                }
                0x0305_9001 => {
                    skin.text = self.r.string()?;
                    skin.pack_desc = Some(FileRef::read(&mut self.r)?);
                }
                0x0305_9002 => {
                    skin.text = self.r.string()?;
                    skin.pack_desc = Some(FileRef::read(&mut self.r)?);
                    skin.parent_pack_desc = Some(FileRef::read(&mut self.r)?);
                }
                other => return Err(Error::Unsupported(format!("skin chunk {other:08x}"))),
            }
            skin.chunk = id;
        }
        let ordinal = self.skins.len();
        skin.ordinal = ordinal;
        self.skins.insert(index, (ordinal, skin.clone()));
        Ok(skin)
    }

    fn collector_list(&mut self, ch: &mut Challenge) -> Result<()> {
        loop {
            let id = self.chunk_id()?;
            match id {
                FACADE => return Ok(()),
                0x0301_B000 => {
                    let n = self.r.u32()?;
                    ch.collector_list = (0..n)
                        .map(|_| Ok((Ident::read(&mut self.ids, &mut self.r)?, self.r.u32()?)))
                        .collect::<Result<_>>()?;
                }
                other => return Err(Error::Unsupported(format!("collector list chunk {other:08x}"))),
            }
        }
    }

    fn parameters(&mut self, ch: &mut Challenge) -> Result<()> {
        let p = &mut ch.parameters;
        p.order.clear();
        loop {
            let id = self.chunk_id()?;
            if id == FACADE {
                return Ok(());
            }
            if let Some(data) = self.skippable()? {
                // 0x0305B00A repeats the times; written back from the fields.
                let known = id == 0x0305_B00A && data.len() == 36;
                p.order.push(if known { Slot::Known(id) } else { Slot::Raw { id, data } });
                continue;
            }
            match id {
                0x0305_B001 => {
                    for t in &mut p.tips {
                        *t = self.r.string()?;
                    }
                }
                0x0305_B004 => {
                    p.bronze = self.r.i32()?;
                    p.silver = self.r.i32()?;
                    p.gold = self.r.i32()?;
                    p.author_time = self.r.i32()?;
                    p.times_extra = self.r.u32()?;
                }
                0x0305_B008 => {
                    p.time_limit = self.r.i32()?;
                    p.author_score = self.r.i32()?;
                }
                0x0305_B00D => {
                    if self.r.u32()? != NULL_NODE {
                        return Err(Error::Unsupported("validation ghost in parameters".into()));
                    }
                }
                // Seen only in TMU campaign maps: three words, and a counted word list.
                0x0305_B005 | 0x0305_B006 => {
                    let start = self.r.pos;
                    let words = if id == 0x0305_B005 {
                        3
                    } else {
                        let n = self.r.u32()?;
                        if n > 0x1000 {
                            return Err(Error::Unsupported(format!("parameters chunk {id:08x} count {n}")));
                        }
                        n as usize
                    };
                    for _ in 0..words {
                        self.r.u32()?;
                    }
                    p.order.push(Slot::Plain { id, data: self.r.bytes[start..self.r.pos].to_vec() });
                    continue;
                }
                other => return Err(Error::Unsupported(format!("parameters chunk {other:08x}"))),
            }
            p.order.push(Slot::Known(id));
        }
    }
}

/// [`normalize_class`] plus the TMU-era ids of the collector list and parameters nodes.
fn normalize_legacy(id: u32) -> u32 {
    match id & 0xFFFF_F000 {
        LEGACY_COLLECTOR_LIST => CLASS_COLLECTOR_LIST | (id & 0xFFF),
        LEGACY_PARAMETERS => CLASS_PARAMETERS | (id & 0xFFF),
        _ => normalize_class(id),
    }
}

const LEGACY_COLLECTOR_LIST: u32 = 0x2403_C000;
const LEGACY_PARAMETERS: u32 = 0x2400_C000;

fn normalize_skin(id: u32) -> u32 {
    if id & 0xFFFF_F000 == 0x2403_A000 { 0x0305_9000 | (id & 0xFFF) } else { id }
}

struct BodyWriter {
    w: Writer,
    ids: IdTable,
    next_node: u32,
    /// Ordinal of inline skin nodes written so far -> node index.
    skins: std::collections::HashMap<usize, u32>,
}

impl BodyWriter {
    fn node(&mut self, class: u32) {
        self.w.u32(self.next_node);
        self.w.u32(class);
        self.next_node += 1;
    }

    fn skippable(&mut self, id: u32, payload: &[u8]) {
        self.w.u32(id);
        self.w.u32(SKIP);
        self.w.u32(payload.len() as u32);
        self.w.bytes(payload);
    }

    fn write(&mut self, ch: &Challenge) -> Result<()> {
        let legacy = ch.class_id != CLASS_CHALLENGE;
        // Chunks of other classes (`mode_chunk`) keep their id.
        let cid = |id: u32| if legacy && id & 0xFFFF_F000 == CLASS_CHALLENGE { (ch.class_id & 0xFFFF_F000) | (id & 0xFFF) } else { id };
        for slot in &ch.order {
            let id = match slot {
                Slot::Raw { id, data } => {
                    self.skippable(cid(*id), data);
                    continue;
                }
                Slot::Plain { id, data } => {
                    self.w.u32(cid(*id));
                    self.w.bytes(data);
                    continue;
                }
                Slot::Known(id) => *id,
            };
            match id {
                0x0304_3017 => {
                    let mut w = Writer::new();
                    w.u32(ch.checkpoints.len() as u32);
                    for c in &ch.checkpoints {
                        c.iter().for_each(|&v| w.u32(v));
                    }
                    self.skippable(cid(id), &w.out);
                    continue;
                }
                0x0304_3018 => {
                    let mut w = Writer::new();
                    w.u32(ch.lap_race.into());
                    w.u32(ch.laps);
                    self.skippable(cid(id), &w.out);
                    continue;
                }
                0x0304_3019 => {
                    let mut w = Writer::new();
                    ch.mod_pack.clone().unwrap_or_default().write(&mut w);
                    self.skippable(cid(id), &w.out);
                    continue;
                }
                0x0304_301C => {
                    self.skippable(cid(id), &ch.play_mode.to_le_bytes());
                    continue;
                }
                _ => {}
            }
            self.w.u32(cid(id));
            match id {
                0x0304_300D => ch.vehicle.write(&mut self.ids, &mut self.w),
                0x0304_3011 => {
                    let (list, params) = ch.legacy_node_classes.unwrap_or((CLASS_COLLECTOR_LIST, CLASS_PARAMETERS));
                    self.node(list);
                    self.w.u32(list);
                    self.w.u32(ch.collector_list.len() as u32);
                    for (ident, n) in &ch.collector_list {
                        ident.write(&mut self.ids, &mut self.w);
                        self.w.u32(*n);
                    }
                    self.w.u32(FACADE);
                    self.node(params);
                    self.parameters(&ch.parameters, params);
                    self.w.u32(FACADE);
                    self.w.u32(ch.kind);
                }
                0x0304_301F => {
                    ch.ident.write(&mut self.ids, &mut self.w);
                    self.w.string(&ch.name);
                    ch.decoration.write(&mut self.ids, &mut self.w);
                    ch.size.iter().for_each(|&v| self.w.u32(v));
                    self.w.u32(ch.need_unlock.into());
                    self.w.u32(ch.blocks_version);
                    self.w.u32(ch.blocks.iter().filter(|b| !b.is_free()).count() as u32);
                    for i in self.block_order(ch)? {
                        self.block(&ch.blocks[i], ch.blocks_version)?;
                    }
                }
                0x0304_3021 => {
                    if let Some(tail) = &ch.tail {
                        if tail.ids_before.entries != self.ids.entries || self.next_node != tail.next_node_before {
                            return Err(Error::TailInvalidated);
                        }
                        // The tail starts with this chunk id, already written.
                        self.w.bytes(&tail.bytes[4..]);
                        return Ok(());
                    }
                    (0..3).for_each(|_| self.w.u32(NULL_NODE));
                }
                0x0304_3022 => self.w.u32(ch.value_22),
                0x0304_3024 => ch.custom_music.clone().unwrap_or_default().write(&mut self.w),
                0x0304_3025 => {
                    ch.map_coord_origin.iter().chain(&ch.map_coord_target).for_each(|&v| self.w.f32(v));
                }
                0x0304_3026 => self.w.u32(NULL_NODE),
                0x0304_3028 => {
                    match &ch.thumbnail_camera {
                        Some(c) => {
                            self.w.u32(1);
                            self.w.bytes(&c.0);
                        }
                        None => self.w.u32(0),
                    }
                    self.w.string(&ch.comments);
                }
                0x0304_302A => self.w.u32(ch.value_2a),
                other => return Err(Error::Unsupported(format!("cannot write body chunk {other:08x}"))),
            }
        }
        if let Some(tail) = &ch.tail {
            // Tail without a 0x03043021 slot in `order` (not produced by `parse`).
            if tail.ids_before.entries != self.ids.entries || self.next_node != tail.next_node_before {
                return Err(Error::TailInvalidated);
            }
            self.w.bytes(&tail.bytes);
            return Ok(());
        }
        self.w.u32(FACADE);
        Ok(())
    }

    /// Lookback entries block `b` adds to `table` when written.
    fn introduced(table: &[(String, bool)], b: &Block) -> Vec<(String, bool)> {
        let mut new: Vec<(String, bool)> = Vec::new();
        let mut add = |e: (String, bool)| {
            if !table.contains(&e) && !new.contains(&e) {
                new.push(e);
            }
        };
        add((b.name.clone(), false));
        if let Some(s) = &b.skin
            && let Id::Name(a) = &s.author
        {
            add((a.clone(), s.author_plain));
        }
        new
    }

    /// Write order of the blocks. With a raw tail the lookback table after the block list must
    /// equal the one the tail was read with, so blocks that first introduce a string are moved to
    /// introduce them in the original order. Strings no block uses any more cannot be revived (the
    /// game rejects free placeholder entries), nor can new ones be added: both invalidate the tail.
    /// Skinned blocks keep their relative order (shared skin nodes point backwards).
    fn block_order(&self, ch: &Challenge) -> Result<Vec<usize>> {
        let all: Vec<usize> = (0..ch.blocks.len()).collect();
        let Some(tail) = &ch.tail else { return Ok(all) };
        let required = &tail.ids_before.entries;
        if !required.starts_with(&self.ids.entries) {
            return Err(Error::TailInvalidated);
        }
        let mut table = self.ids.entries.clone();
        for b in &ch.blocks {
            let new = Self::introduced(&table, b);
            table.extend(new);
        }
        if &table == required {
            return Ok(all);
        }
        let mut table = self.ids.entries.clone();
        let mut remaining = all;
        let mut order = Vec::with_capacity(remaining.len());
        while table.len() < required.len() {
            let want = &required[table.len()..];
            let fits = |i: usize| {
                let new = Self::introduced(&table, &ch.blocks[i]);
                !new.is_empty() && want.starts_with(&new)
            };
            let Some(r) = remaining.iter().position(|&i| fits(i)) else { return Err(Error::TailInvalidated) };
            let mut picked: Vec<usize> = Vec::new();
            if ch.blocks[remaining[r]].skin.is_some() {
                // Earlier skinned blocks go first; they must not introduce anything themselves.
                for &i in &remaining[..r] {
                    if ch.blocks[i].skin.is_some() {
                        if !Self::introduced(&table, &ch.blocks[i]).is_empty() {
                            return Err(Error::TailInvalidated);
                        }
                        picked.push(i);
                    }
                }
            }
            picked.push(remaining[r]);
            remaining.retain(|i| !picked.contains(i));
            for i in picked {
                let new = Self::introduced(&table, &ch.blocks[i]);
                table.extend(new);
                order.push(i);
            }
        }
        if remaining.iter().any(|&i| !Self::introduced(&table, &ch.blocks[i]).is_empty()) {
            return Err(Error::TailInvalidated);
        }
        order.extend(remaining);
        Ok(order)
    }

    fn parameters(&mut self, p: &Parameters, class: u32) {
        let cid = |id: u32| class | (id & 0xFFF);
        for slot in &p.order {
            let id = match slot {
                Slot::Raw { id, data } => {
                    self.skippable(cid(*id), data);
                    continue;
                }
                Slot::Plain { id, data } => {
                    self.w.u32(cid(*id));
                    self.w.bytes(data);
                    continue;
                }
                Slot::Known(id) => *id,
            };
            if id == 0x0305_B00A {
                let mut w = Writer::new();
                w.u32(0);
                for v in [p.bronze, p.silver, p.gold, p.author_time, p.time_limit, p.author_score] {
                    w.i32(v);
                }
                w.u32(0);
                // 9 values; the first and last were 0 in all measured files.
                self.skippable(cid(id), &w.out[..36.min(w.out.len())]);
                continue;
            }
            self.w.u32(cid(id));
            match id {
                0x0305_B001 => p.tips.iter().for_each(|t| self.w.string(t)),
                0x0305_B004 => {
                    for v in [p.bronze, p.silver, p.gold, p.author_time] {
                        self.w.i32(v);
                    }
                    self.w.u32(p.times_extra);
                }
                0x0305_B008 => {
                    self.w.i32(p.time_limit);
                    self.w.i32(p.author_score);
                }
                0x0305_B00D => self.w.u32(NULL_NODE),
                _ => unreachable!("parameters chunk {id:08x}"),
            }
        }
    }

    fn block(&mut self, b: &Block, version: u32) -> Result<()> {
        self.ids.write(&mut self.w, &Id::Name(b.name.clone()), false);
        self.w.u8(b.dir as u8);
        b.pos.iter().for_each(|&v| self.w.u8(v));
        if version >= 1 {
            self.w.u32(b.flags);
        } else {
            self.w.u16(b.flags as u16);
        }
        if b.is_free() {
            return Ok(());
        }
        if b.flags & flags::SKIN != 0 {
            let s = b.skin.as_ref().ok_or_else(|| Error::Format(format!("block {} has the skin flag but no skin", b.name)))?;
            self.ids.write(&mut self.w, &s.author, s.author_plain);
            if s.class_id == 0 {
                self.w.u32(NULL_NODE);
                return Ok(());
            }
            if let Some(&index) = s.shared.and_then(|k| self.skins.get(&k)) {
                self.w.u32(index);
                return Ok(());
            }
            self.skins.insert(s.shared.unwrap_or(s.ordinal), self.next_node);
            self.w.u32(self.next_node);
            self.next_node += 1;
            self.w.u32(s.class_id);
            let chunk = if s.class_id == CLASS_BLOCK_SKIN { s.chunk } else { 0x2403_A000 | (s.chunk & 0xFFF) };
            self.w.u32(chunk);
            self.w.string(&s.text);
            match s.chunk {
                0x0305_9000 => self.w.string(s.pack_desc.as_ref().map_or("", |f| f.path.as_str())),
                0x0305_9001 => s.pack_desc.clone().unwrap_or_default().write(&mut self.w),
                _ => {
                    s.pack_desc.clone().unwrap_or_default().write(&mut self.w);
                    s.parent_pack_desc.clone().unwrap_or_default().write(&mut self.w);
                }
            }
            self.w.u32(FACADE);
        }
        if b.flags & flags::WAYPOINT_PROPERTY != 0 {
            return Err(Error::Unsupported("waypoint property node".into()));
        }
        Ok(())
    }
}
