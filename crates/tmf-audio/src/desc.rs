//! Parsers for the game's sound descriptions (GBX): `CPlugSoundEngine`, `CPlugSoundSurface`
//! and the sample reference of `CPlugSound`.
//!
//! The formats are undocumented. Layout derived from the unencrypted Highland files under
//! `GameData\Vehicles\Media\Audio\Sound` and cross-checked against the pak copies:
//!
//! * Base chunks `0x09001001`, `0x0901A000/2/B/C/D`: 3D parameters, skipped.
//! * `0x0908E000` engine: count, then inline nodes `0x0908F000` (components).
//! * `0x0908E002`: max rpm, then 8 embedded `CFuncKeysReal` curves (no count) (`0x05002001` x, `0x05002003` id,
//!   `0x0501A001` y + mode, terminated by `0xFACADE01`).
//! * `0x0905E000` surface: range, then 31 slots indexed by `EPlugSurfaceMaterialId`, each four
//!   node refs `[impact small, impact big, texture loop, skid loop]`.
//! * Component `0x0908F000`: `{sample ref, flags, volume, fade[4], pitch[2], pitch_range[2]}`.
//!   `fade` is a trapezoid over the input variable (engine: rpm, texture: km/h, skid: share of the sliding wheels, 0..1).

use std::collections::{HashMap, HashSet};

use tmf_gbx::gbx::{Gbx, read_header_and_refs};
use tmf_pak::{Located, PackSet, PayloadStream};

pub const FACADE: u32 = 0xFACA_DE01;
pub const CLASS_SOUND: u32 = 0x0901_a000;
pub const CLASS_SOUND_ENGINE: u32 = 0x0908_e000;
pub const CLASS_SOUND_SURFACE: u32 = 0x0905_e000;
/// `CPlugSoundMulti`: a list of samples (gear changes, checkpoint variants) with one volume.
pub const CLASS_SOUND_MULTI: u32 = 0x0906_4000;
const CLASS_COMPONENT: u32 = 0x0908_f000;
pub const SURFACE_SLOTS: usize = 31;

/// Feedback words reported per inline node. Pak GBX use a feedback scheme
/// (`PayloadStream::feedback_u32`): without the right words the first block of each 256-byte
/// page decrypts wrong. ForeverValidator does not cover sound classes. The surface rule was
/// verified byte-for-byte against the loose Highland file. Measured on the packs: the root
/// reports CPlugSound, a component only CPlug, and each of the 8 engine curves CFuncKeys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeedbackRule {
    pub component: u32,
    pub component2: u32,
}

const CPLUG: u32 = 0x0902_b000;
const CFUNC_KEYS: u32 = 0x0500_2000;
const ENGINE_CURVES: usize = 8;

pub const SURFACE_RULE: FeedbackRule = FeedbackRule {
    component: CPLUG,
    component2: 0,
};
pub const ENGINE_RULE: FeedbackRule = FeedbackRule {
    component: CPLUG,
    component2: 0,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    /// Path relative to the description's folder, e.g. `WavData\SportCarEngineIdle.wav`.
    pub sample: Option<String>,
    pub flags: u32,
    pub volume: f32,
    pub fade: [f32; 4],
    pub pitch: [f32; 2],
    pub pitch_range: [f32; 2],
}

impl Component {
    /// Rejects values a misdecrypted block produces.
    pub fn is_plausible(&self) -> bool {
        // Shipped data is not monotonic everywhere (Rally "Fast" fade up to 150000, Coast "Rev2").
        let finite = self
            .fade
            .iter()
            .chain(&self.pitch)
            .chain(&self.pitch_range)
            .all(|v| v.is_finite() && v.abs() < 1.0e6);
        finite
            && (0.05..=2.0).contains(&self.volume)
            && self.pitch.iter().all(|p| (0.05..=4.0).contains(p))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    pub mode: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EngineDesc {
    pub components: Vec<Component>,
    pub declared_components: u32,
    /// 0 when the pak copy could not be read that far.
    pub max_rpm: f32,
    pub curves: Vec<Curve>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    None,
    Wav(String),
    Component(Component),
}

impl Entry {
    pub fn is_some(&self) -> bool {
        !matches!(self, Entry::None)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceSlot {
    pub impact_small: Entry,
    pub impact_big: Entry,
    pub texture: Entry,
    pub skid: Entry,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SurfaceDesc {
    pub slots: Vec<SurfaceSlot>,
}

type R<T> = Result<T, String>;

fn e<E: std::fmt::Display>(x: E) -> String {
    x.to_string()
}

enum NodeRef {
    Null,
    External(String),
    Seen,
    Component(Component),
}

struct Parser<'a, 's> {
    s: &'s mut PayloadStream<'a>,
    ext: HashMap<u32, String>,
    seen: HashSet<u32>,
    rule: FeedbackRule,
    partial: bool,
}

impl Parser<'_, '_> {
    fn u32(&mut self) -> R<u32> {
        self.s.read_u32().map_err(e)
    }

    fn f32(&mut self) -> R<f32> {
        let v = f32::from_bits(self.u32()?);
        if !v.is_finite() || v.abs() > 1.0e7 {
            return Err(format!("implausible value {v} at offset {}", self.s.offset()));
        }
        Ok(v)
    }

    fn skip_words(&mut self, n: usize) -> R<()> {
        (0..n).try_for_each(|_| self.u32().map(drop))
    }

    fn feedback(&mut self, class: u32) {
        if class != 0 {
            self.s.feedback_u32(class);
        }
    }

    fn node_ref(&mut self) -> R<NodeRef> {
        let idx = self.u32()?;
        if idx == u32::MAX {
            return Ok(NodeRef::Null);
        }
        if let Some(p) = self.ext.get(&idx) {
            return Ok(NodeRef::External(p.clone()));
        }
        if !self.seen.insert(idx) {
            return Ok(NodeRef::Seen);
        }
        match self.u32()? {
            CLASS_COMPONENT => {
                self.feedback(self.rule.component);
                self.feedback(self.rule.component2);
                Ok(NodeRef::Component(self.component()?))
            }
            other => Err(format!("unknown inline class {other:08x}")),
        }
    }

    fn component(&mut self) -> R<Component> {
        let mut out = None;
        loop {
            match self.u32()? {
                FACADE => break,
                CLASS_COMPONENT => {
                    let sample = match self.node_ref()? {
                        NodeRef::External(p) => Some(p),
                        _ => None,
                    };
                    let flags = self.u32()?;
                    let volume = self.f32()?;
                    let mut fade = [0.0; 4];
                    for v in &mut fade {
                        *v = self.f32()?;
                    }
                    let pitch = [self.f32()?, self.f32()?];
                    let pitch_range = [self.f32()?, self.f32()?];
                    out = Some(Component {
                        sample,
                        flags,
                        volume,
                        fade,
                        pitch,
                        pitch_range,
                    });
                }
                other => return Err(format!("component chunk {other:08x}")),
            }
        }
        out.ok_or_else(|| "component without data".to_string())
    }

    fn float_buffer(&mut self) -> R<Vec<f32>> {
        let n = self.u32()?;
        if n > 4096 {
            return Err(format!("float buffer of {n}"));
        }
        (0..n).map(|_| self.f32()).collect()
    }

    fn curve(&mut self) -> R<Curve> {
        let (mut x, mut y, mut mode) = (Vec::new(), Vec::new(), 0);
        loop {
            match self.u32()? {
                FACADE => break,
                0x0500_2001 => x = self.float_buffer()?,
                0x0500_2003 => {
                    if self.u32()? != u32::MAX {
                        return Err("named curve id".into());
                    }
                }
                0x0501_a001 => {
                    y = self.float_buffer()?;
                    mode = self.u32()?;
                }
                other => return Err(format!("curve chunk {other:08x}")),
            }
        }
        Ok(Curve { x, y, mode })
    }

    /// `Ok(false)` when `id` is not a base chunk.
    fn base_chunk(&mut self, id: u32) -> R<bool> {
        match id {
            0x0900_1001 => {
                self.u32()?;
                self.node_ref()?;
            }
            0x0901_a000 | 0x0901_a002 => {
                self.node_ref()?;
            }
            0x0901_a00b | 0x0901_a00d => self.skip_words(5)?,
            0x0901_a00c => self.skip_words(11)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn engine(&mut self) -> R<EngineDesc> {
        let mut d = EngineDesc::default();
        match self.engine_chunks(&mut d) {
            Ok(()) => Ok(d),
            Err(err) if !d.components.is_empty() => {
                d.warnings.push(format!(
                    "stopped after {} of {} components: {err}",
                    d.components.len(),
                    d.declared_components
                ));
                self.partial = true;
                Ok(d)
            }
            Err(err) => Err(err),
        }
    }

    fn engine_chunks(&mut self, d: &mut EngineDesc) -> R<()> {
        loop {
            let id = self.u32()?;
            if id == FACADE {
                return Ok(());
            }
            if self.base_chunk(id)? {
                continue;
            }
            match id {
                CLASS_SOUND_ENGINE => {
                    let n = self.u32()?;
                    if n > 64 {
                        return Err(format!("{n} engine components"));
                    }
                    d.declared_components = n;
                    for _ in 0..n {
                        match self.node_ref()? {
                            NodeRef::Component(c) => d.components.push(c),
                            _ => return Err("component expected".into()),
                        }
                    }
                }
                0x0908_e002 => {
                    d.max_rpm = self.f32()?;
                    for _ in 0..ENGINE_CURVES {
                        self.feedback(CFUNC_KEYS);
                        match self.curve() {
                            Ok(c) => d.curves.push(c),
                            Err(err) => {
                                // Curves are not needed for mixing; their feedback is unknown.
                                d.warnings
                                    .push(format!("curve {}: {err}", d.curves.len() + 1));
                                self.partial = true;
                                return Ok(());
                            }
                        }
                    }
                }
                other => return Err(format!("engine chunk {other:08x}")),
            }
        }
    }

    fn entry(&mut self) -> R<Entry> {
        Ok(match self.node_ref()? {
            NodeRef::Null | NodeRef::Seen => Entry::None,
            NodeRef::External(p) => Entry::Wav(p),
            NodeRef::Component(c) => Entry::Component(c),
        })
    }

    fn surface(&mut self) -> R<SurfaceDesc> {
        let mut slots = Vec::new();
        loop {
            let id = self.u32()?;
            if id == FACADE {
                break;
            }
            if self.base_chunk(id)? {
                continue;
            }
            match id {
                CLASS_SOUND_SURFACE => {
                    self.f32()?;
                    if self.u32()? as usize != SURFACE_SLOTS {
                        return Err("unexpected slot count".into());
                    }
                    for _ in 0..SURFACE_SLOTS {
                        slots.push(SurfaceSlot {
                            impact_small: self.entry()?,
                            impact_big: self.entry()?,
                            texture: self.entry()?,
                            skid: self.entry()?,
                        });
                    }
                }
                0x0905_e001 => self.skip_words(2)?,
                other => return Err(format!("surface chunk {other:08x}")),
            }
        }
        Ok(SurfaceDesc { slots })
    }
}

fn open<T>(
    set: &PackSet,
    path: &str,
    rule: FeedbackRule,
    want_class: u32,
    f: impl FnOnce(&mut Parser<'_, '_>) -> R<T>,
) -> R<T> {
    let loc = set
        .locate(path)
        .ok_or_else(|| format!("{path}: not found"))?;
    let raw = set.read_located(&loc).map_err(e)?;
    let (mut stream, refs, class) = match &loc {
        Located::Loose(_) => {
            let g = Gbx::parse(&raw).map_err(e)?;
            (PayloadStream::decoded(g.body), g.refs, g.header.class_id)
        }
        Located::Pak(r) => {
            let (h, refs, off) = read_header_and_refs(&raw).map_err(e)?;
            if h.body_compressed() {
                return Err(format!("{path}: compressed pak body unsupported"));
            }
            let mut st = set.pack_of(*r).open_stream_index(r.index).map_err(e)?;
            st.skip(off).map_err(e)?;
            (st, refs, h.class_id)
        }
    };
    if class != want_class {
        return Err(format!("{path}: class {class:08x}, expected {want_class:08x}"));
    }
    let ext = refs
        .refs
        .iter()
        .filter_map(|r| refs.declared_path(r).map(|p| (r.node_index, p)))
        .collect();
    let mut p = Parser {
        s: &mut stream,
        ext,
        seen: HashSet::new(),
        rule,
        partial: false,
    };
    p.feedback(CLASS_SOUND);
    let out = f(&mut p)?;
    if !p.partial && p.s.offset() != p.s.len() {
        return Err(format!("{path}: {} trailing bytes", p.s.len() - p.s.offset()));
    }
    Ok(out)
}

pub fn read_engine(set: &PackSet, path: &str, rule: FeedbackRule) -> R<EngineDesc> {
    open(set, path, rule, CLASS_SOUND_ENGINE, |p| p.engine())
}

pub fn read_surface(set: &PackSet, path: &str, rule: FeedbackRule) -> R<SurfaceDesc> {
    open(set, path, rule, CLASS_SOUND_SURFACE, |p| p.surface())
}

/// Playback volume of a `CPlugSound` body: chunk `0x0901A00D` is `{mode u32, volume f32, ..}` and
/// follows chunk `0x0901A00C` (3D distances, fixed size) directly. Found by chunk id in the
/// uncompressed body; `None` if the chunk is missing or the value is not in 0..=2.
pub fn volume_of(raw: &[u8]) -> Option<f32> {
    const C: [u8; 4] = [0x0c, 0xa0, 0x01, 0x09];
    const D: [u8; 4] = [0x0d, 0xa0, 0x01, 0x09];
    let c = raw.windows(4).position(|w| w == C)?;
    let d = c + raw[c..].windows(4).position(|w| w == D)?;
    let v = f32::from_le_bytes(raw.get(d + 8..d + 12)?.try_into().ok()?);
    (0.0..=2.0).contains(&v).then_some(v)
}

/// Playback mode word of chunk `0x0901A00D` (first field, before the volume).
pub fn mode_of(raw: &[u8]) -> Option<u32> {
    const C: [u8; 4] = [0x0c, 0xa0, 0x01, 0x09];
    const D: [u8; 4] = [0x0d, 0xa0, 0x01, 0x09];
    let c = raw.windows(4).position(|w| w == C)?;
    let d = c + raw[c..].windows(4).position(|w| w == D)?;
    Some(u32::from_le_bytes(raw.get(d + 4..d + 8)?.try_into().ok()?))
}

/// Volume of every `CPlugSound` file of `pack` by lower-case file name of its sample (e.g.
/// `"menuvalid.wav"`). The original multiplies this with the sound-volume setting.
pub fn sound_volumes(set: &PackSet, pack: &str) -> HashMap<String, f32> {
    let mut out = HashMap::new();
    for f in set.list() {
        if f.class_id != CLASS_SOUND || !f.pack.eq_ignore_ascii_case(pack) {
            continue;
        }
        let path = format!("{}:{}", f.pack, f.path);
        let Ok((_, refs)) = header_refs(set, &path) else { continue };
        let Some(name) = refs.first().and_then(|r| r.rsplit(['\\', '/']).next()) else { continue };
        if let Some(v) = set.read(&path).ok().as_deref().and_then(volume_of) {
            out.insert(name.to_ascii_lowercase(), v);
        }
    }
    out
}

/// Where the interface description names the sounds of the game (`CGameInterface`, United).
pub const INTERFACE_DESC: &str = "Interface\\TrackManiaInterface\\InterfaceUnited.TMInterface.Gbx";

/// The event table of the interface description: every event name (`RaceCheckPoint`, `RaceCountdown3`,
/// `IntroTrackManiaLogo`, `RaceVictoryGold` ...) with the sound file it plays (`None` = no sound).
/// The table sits behind the node list as `{u32 0x40000000, string name, u32 node}` entries; the node
/// numbers are those of the external reference table.
pub fn interface_events(set: &PackSet) -> R<Vec<(String, Option<String>)>> {
    let loc = set.locate(INTERFACE_DESC).ok_or("interface description not found")?;
    let Located::Pak(r) = &loc else { return Err("interface description is not in a pak".into()) };
    let mut stream = set.pack_of(*r).open_stream_index(r.index).map_err(e)?;
    let mut buf = vec![0u8; stream.len()];
    stream.read(&mut buf).map_err(e)?;
    let (_, refs, _) = read_header_and_refs(&buf).map_err(e)?;
    let ext: HashMap<u32, String> =
        refs.refs.iter().filter_map(|x| refs.declared_path(x).map(|p| (x.node_index, p))).collect();
    let anchor = b"\x00\x00\x00\x40\x07\x00\x00\x00Ambient";
    let start = buf.windows(anchor.len()).position(|w| w == anchor).ok_or("event table not found")?;
    let word = |at: usize| buf.get(at..at + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()));
    let (mut pos, mut out) = (start, Vec::new());
    while word(pos) == Some(0x4000_0000) {
        let Some(n) = word(pos + 4).map(|n| n as usize).filter(|&n| (1..64).contains(&n)) else { break };
        let Some(name) = buf.get(pos + 8..pos + 8 + n).filter(|b| b.iter().all(u8::is_ascii_alphanumeric)) else { break };
        let Some(node) = word(pos + 8 + n) else { break };
        out.push((String::from_utf8_lossy(name).into_owned(), ext.get(&node).cloned()));
        pos += 12 + n;
    }
    if out.is_empty() { Err("event table empty".into()) } else { Ok(out) }
}

/// Class and external references of any GBX. The header lies before every feedback point,
/// so this is exact for pak files too.
pub fn header_refs(set: &PackSet, path: &str) -> R<(u32, Vec<String>)> {
    let raw = set.read(path).map_err(e)?;
    let (h, refs, _) = read_header_and_refs(&raw).map_err(e)?;
    let names = refs
        .refs
        .iter()
        .filter_map(|r| refs.declared_path(r))
        .collect();
    Ok((h.class_id, names))
}

#[cfg(test)]
mod table_tests {
    use super::*;

    #[test]
    #[ignore]
    fn interface_event_table_in_the_packs() {
        let set = PackSet::open(tmf_paths::find_packs(None).expect("Packs folder")).expect("packs");
        let t: HashMap<String, Option<String>> = interface_events(&set).unwrap().into_iter().collect();
        let file = |k: &str| t[k].as_deref().unwrap_or("").rsplit('\\').next().unwrap_or("").to_string();
        assert_eq!(file("RaceCheckPoint"), "RaceCheckPoint.Sound.gbx");
        assert_eq!(file("RaceCountdown3"), "Race3.Sound.gbx");
        assert_eq!(file("RaceCountdown1"), "Race1.Sound.gbx");
        assert_eq!(file("RaceGo"), "RaceGo.Sound.gbx");
        assert_eq!(file("IntroTrackManiaLogo"), "SonIntro1.Sound.gbx");
        assert_eq!(file("IntroTrackManiaZoom"), "SonIntro2.Sound.gbx");
        assert_eq!(file("RaceVictoryNewRecord"), "RaceNewRecord.Sound.gbx");
        assert_eq!(file("RaceVictoryFinish"), "RaceFinish.Sound.gbx");
        assert_eq!(file("RaceVictoryGold"), "RaceGold.Sound.gbx");
        assert_eq!(file("RaceDefeat"), "RaceRaceDefeat.Sound.gbx");
        assert_eq!(file("ListenerWind"), "RaceListenerWind.Sound.gbx");
        assert!(t["Ambient"].is_none());
    }
}

#[cfg(test)]
mod volume_tests {
    use super::volume_of;

    #[test]
    fn volume_follows_the_distance_chunk() {
        // Tail of the pak copy of MenuValid.Sound.gbx: chunk 0c (3D distances), chunk 0d (mode, volume).
        let tail = [
            0x0c, 0xa0, 0x01, 0x09, 0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0xc8, 0x42, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x3f,
            0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x80, 0x3f,
            0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x80, 0x3f, 0x0d, 0xa0, 0x01, 0x09, 0x00, 0x00, 0x00, 0x00, 0x23, 0xdb, 0xf9, 0x3e,
        ];
        assert!((volume_of(&tail).unwrap() - 0.488).abs() < 1e-3);
        assert_eq!(volume_of(&tail[..40]), None);
        assert_eq!(volume_of(&[]), None);
    }
}
