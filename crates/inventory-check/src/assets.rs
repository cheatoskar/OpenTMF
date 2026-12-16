//! Asset inventory: all pack files plus loose `GameData` files, by type and environment.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::Result;
use tmf_gbx::PathCatalog;
use tmf_pak::{FileRef, PackSet};

/// Environments as folder names (Desert = Speed, Snow = Alpine); Highlands exists only loose in `GameData`
/// and is not supported by the physics.
pub const ENVS: [&str; 8] = ["Stadium", "Island", "Bay", "Coast", "Speed", "Alpine", "Rally", "Highlands"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Image,
    Texture,
    Material,
    Mesh,
    Sound,
    Music,
    Video,
    Font,
    Menu,
    Block,
    Decoration,
    Vehicle,
    Effect,
    Shader,
    Track,
    Skin,
    Text,
    Other,
}

impl Kind {
    pub const ALL: [Kind; 18] = [
        Kind::Image,
        Kind::Texture,
        Kind::Material,
        Kind::Mesh,
        Kind::Sound,
        Kind::Music,
        Kind::Video,
        Kind::Font,
        Kind::Menu,
        Kind::Block,
        Kind::Decoration,
        Kind::Vehicle,
        Kind::Effect,
        Kind::Shader,
        Kind::Track,
        Kind::Skin,
        Kind::Text,
        Kind::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Kind::Image => "Image files (DDS/TGA/JPG)",
            Kind::Texture => "Texture definitions (.Texture.Gbx)",
            Kind::Material => "Materials",
            Kind::Mesh => "Meshes/solids/models",
            Kind::Sound => "Sounds",
            Kind::Music => "Music",
            Kind::Video => "Videos",
            Kind::Font => "Fonts",
            Kind::Menu => "Menu/interface (frames, scenes)",
            Kind::Block => "Block definitions",
            Kind::Decoration => "Decoration/environment definitions",
            Kind::Vehicle => "Vehicles",
            Kind::Effect => "Effects/particles",
            Kind::Shader => "Shader sources",
            Kind::Track => "Tracks/campaigns/replays",
            Kind::Skin => "Skins and skin archives (.zip)",
            Kind::Text => "Translations/help texts",
            Kind::Other => "Other",
        }
    }
}

/// Type of a GBX class, by class name (see `tmf_pak::classes`) or raw id.
pub fn kind_of_class(id: u32) -> Kind {
    let name = tmf_pak::classes::class_name(id).unwrap_or("");
    let n = name;
    if n.starts_with("CPlugBitmap") {
        Kind::Texture
    } else if n.starts_with("CPlugMaterial") || n.starts_with("CPlugShader") || n == "CPlugVertexStream" {
        Kind::Material
    } else if n.starts_with("CPlugSolid") || n.starts_with("CPlugModel") || n.starts_with("CPlugPrefab") || n.starts_with("CPlugVisual") || n.starts_with("CPlugTree") || n.starts_with("CPlugSurface") || n.starts_with("CPlugCrystal") {
        Kind::Mesh
    } else if n.starts_with("CPlugSound") || n.starts_with("CPlugFileWav") || n.starts_with("CPlugFileOgg") || n.starts_with("CPlugAudio") {
        Kind::Sound
    } else if n.starts_with("CPlugFont") {
        Kind::Font
    } else if n.starts_with("CGameCtnBlockInfo") || n.starts_with("CGameCtnBlockUnitInfo") {
        Kind::Block
    } else if n.starts_with("CGameCtnDecoration") || n.starts_with("CGameCtnCollection") || n.starts_with("CGameCtnCollector") && !n.contains("Vehicle") || n.starts_with("CGameCtnZone") {
        Kind::Decoration
    } else if n.contains("Vehicle") {
        Kind::Vehicle
    } else if n.starts_with("CGameMenu") || n.starts_with("CGameManialink") || n.starts_with("CGameUi") || n.starts_with("CScene2d") || n.starts_with("CControl") || n.starts_with("CGameCtnMenu") || n.starts_with("CSceneMobil") || n.starts_with("CGameFrame") {
        Kind::Menu
    } else if n.starts_with("CPlugParticle") || n.starts_with("CPlugFx") || n.starts_with("CPlugEffect") || n.starts_with("CPlugSceneFx") || n.starts_with("CSceneFx") || n.starts_with("CPlugFogMatter") || n.starts_with("CHmsPoc") {
        Kind::Effect
    } else if n.starts_with("CGameCtnChallenge") || n.starts_with("CGameCtnCampaign") || n.starts_with("CGameCtnReplay") || n.starts_with("CGameCtnGhost") {
        Kind::Track
    } else {
        Kind::Other
    }
}

/// Type from the plain path (tag before `.Gbx`, or extension), class id as fallback.
pub fn kind_of(plain: &str, class: Option<u32>) -> Kind {
    let lower = plain.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map(|(_, x)| x).unwrap_or("");
    let top = lower.split(['\\', '/']).next().unwrap_or("");
    let ui_root = matches!(top, "menu" | "menuforever" | "interface");
    if ext == "gbx" {
        let stem = &lower[..lower.len() - 4];
        let tag = stem.rsplit_once('.').map(|(_, t)| t).unwrap_or("");
        let by_tag = match tag {
            "solid" => Some(Kind::Mesh),
            "texture" => Some(Kind::Texture),
            "material" | "shader" | "funcshader" => Some(Kind::Material),
            "mobil" => Some(if ui_root { Kind::Menu } else { Kind::Block }),
            "scene3d" => Some(if ui_root { Kind::Menu } else { Kind::Decoration }),
            "controlstyle" | "frame" | "ctnctlcardmng" | "scene2d" | "funcenum" | "menu" | "controleffectmaster" | "stylesheet" | "tminterface"
            | "uielement" | "toy" | "script" | "painter" | "paintersetting" | "gameadvertisement" => Some(Kind::Menu),
            "sound" | "soundengine" | "soundsurface" | "audioenvironment" => Some(Kind::Sound),
            "font" => Some(Kind::Font),
            "light" | "particlemodel" | "scenefx" | "scenefxnod" | "ambientocc" | "scenelight" | "packlightmapmood" | "packlightmap" => Some(Kind::Effect),
            "tmvehicle" | "trackmaniavehicle" | "vehiclestruct" | "vehicletunings" | "decosolid" | "refbuffer" => Some(Kind::Vehicle),
            "decorationaudio" | "functree" | "pointsinsphere" | "tmdecoration" | "tmdecorationmood" | "tmdecorationsize" | "tmterrainmodifier" | "tmcollection" | "tmdecorationaudio"
            | "motionmanagerweathers" | "funcclouds" | "gameskin" => Some(Kind::Decoration),
            "challenge" | "replay" | "campaign" | "gamectncampaign" | "constructioncampaign" => Some(Kind::Track),
            t if t.starts_with("tmed") || t.starts_with("edrect") => Some(Kind::Block),
            t if t.starts_with("tmzone") => Some(Kind::Decoration),
            t if t.starts_with("ctrlcam") => Some(Kind::Vehicle),
            _ => None,
        };
        if let Some(k) = by_tag {
            return k;
        }
        return class.map(kind_of_class).unwrap_or(Kind::Other);
    }
    match ext {
        "dds" | "tga" | "jpg" | "jpeg" | "png" | "bmp" => Kind::Image,
        "wav" | "mp3" | "ogg" if lower.contains("music") => Kind::Music,
        "ogg" | "wav" | "mp3" => Kind::Sound,
        "bik" => Kind::Video,
        "ttf" | "otf" => Kind::Font,
        "txt" => Kind::Shader,
        "zip" => Kind::Skin,
        "html" | "mo" => Kind::Text,
        _ => Kind::Other,
    }
}

/// Environment of a plain game path: first folder, or the second one below `Skins`/`Sounds`.
pub fn env_of_path(path: &str) -> &'static str {
    let mut it = path.split(['\\', '/']).filter(|s| !s.is_empty());
    let first = it.next().unwrap_or("");
    let pick = |s: &str| ENVS.iter().find(|e| e.eq_ignore_ascii_case(s)).copied();
    if let Some(e) = pick(first) {
        return e;
    }
    if (first.eq_ignore_ascii_case("skins") || first.eq_ignore_ascii_case("sounds"))
        && let Some(e) = it.next().and_then(pick)
    {
        return e;
    }
    "Common"
}

pub struct Item {
    pub source: String,
    pub plain: String,
    pub kind: Kind,
    pub env: &'static str,
    pub size: u64,
    pub used: bool,
    /// Reachable through reference tables from a file that was read or a block that was drawn.
    pub reached: bool,
    pub file_ref: Option<FileRef>,
}

fn gbx_class_of(bytes: &[u8]) -> Option<u32> {
    if bytes.get(..3)? != b"GBX" {
        return None;
    }
    let ver = u16::from_le_bytes(bytes.get(3..5)?.try_into().ok()?);
    let off = if ver >= 4 { 9 } else { 8 };
    Some(u32::from_le_bytes(bytes.get(off..off + 4)?.try_into().ok()?))
}

fn is_cache(rel: &str) -> bool {
    let l = rel.to_ascii_lowercase();
    l.starts_with("lightmapscache") || l.ends_with(".fidcache.gbx") || l.ends_with("gfxdeviceperfs.txt")
}

fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf, u64)>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, root, out);
        } else if let Ok(rel) = p.strip_prefix(root) {
            let rel = rel.to_string_lossy().replace('/', "\\");
            if !is_cache(&rel) {
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                out.push((rel, p, size));
            }
        }
    }
}

pub fn collect(set: &PackSet) -> Vec<Item> {
    let catalog = PathCatalog::build(set);
    let mut items = Vec::new();
    for e in set.list() {
        let plain = catalog.plain_path(e.file_ref).unwrap_or(e.path).to_string();
        let hashed = tmf_gbx::catalog::is_hashed_name(&plain);
        let kind = kind_of(&plain, Some(e.class_id));
        let mut env = env_of_path(&plain);
        if env == "Common" && hashed {
            env = ENVS.iter().find(|x| x.eq_ignore_ascii_case(e.pack)).copied().unwrap_or("Common");
        }
        items.push(Item { source: format!("P\t{}\t{}", e.pack, e.path), plain, kind, env, size: u64::from(e.size), used: false, reached: false, file_ref: Some(e.file_ref) });
    }
    if let Some(gd) = set.game_data() {
        let mut files = Vec::new();
        walk(gd, gd, &mut files);
        files.sort();
        for (rel, p, size) in files {
            let is_gbx = rel.to_ascii_lowercase().ends_with(".gbx");
            let gbx_class = is_gbx.then(|| std::fs::read(&p).ok().and_then(|b| gbx_class_of(&b))).flatten();
            let kind = kind_of(&rel, gbx_class);
            items.push(Item { source: format!("L\t{rel}"), env: env_of_path(&rel), plain: rel, kind, size, used: false, reached: false, file_ref: None });
        }
    }
    items
}

/// Marks the items opened according to the trace files.
fn apply_traces(set: &PackSet, items: &mut [Item], traces: &[PathBuf]) -> (usize, usize) {
    let mut by_source: HashMap<String, usize> = HashMap::new();
    let mut by_loose: HashMap<String, usize> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        by_source.insert(it.source.clone(), i);
        if let Some(rel) = it.source.strip_prefix("L\t") {
            by_loose.insert(rel.to_ascii_lowercase(), i);
        }
    }
    let gd = set.game_data().map(|p| p.to_string_lossy().replace('/', "\\").to_ascii_lowercase());
    let (mut header_only, mut unmatched) = (0, 0);
    for t in traces {
        let Ok(text) = std::fs::read_to_string(t) else {
            eprintln!("Trace {} not readable", t.display());
            continue;
        };
        for line in text.lines() {
            let f: Vec<&str> = line.split('\t').collect();
            let idx = match f.as_slice() {
                ["P", pack, path] => by_source.get(&format!("P\t{pack}\t{path}")).copied(),
                ["S", pack, path, consumed, len] => {
                    let (c, l): (u64, u64) = (consumed.parse().unwrap_or(0), len.parse().unwrap_or(0));
                    if c < l {
                        header_only += 1;
                        continue;
                    }
                    by_source.get(&format!("P\t{pack}\t{path}")).copied()
                }
                ["L", path] => {
                    let p = path.replace('/', "\\").to_ascii_lowercase();
                    let rel = gd.as_deref().and_then(|g| p.strip_prefix(g)).map(|r| r.trim_start_matches('\\').to_string());
                    rel.and_then(|r| by_loose.get(&r).copied())
                }
                _ => None,
            };
            match idx {
                Some(i) => items[i].used = true,
                None => unmatched += 1,
            }
        }
    }
    (header_only, unmatched)
}

/// Follows the reference tables (header prefix of every file) from the files that were read and from
/// the block definitions named in `block_names`; marks everything reached. This is how files count
/// that the physics DLL opens itself (solids, most materials of the track blocks).
fn closure(set: &PackSet, items: &mut [Item], block_names: &BTreeSet<String>) {
    let mut by_ref: HashMap<FileRef, usize> = HashMap::new();
    let mut by_loose: HashMap<String, usize> = HashMap::new();
    for (i, it) in items.iter().enumerate() {
        if let Some(r) = it.file_ref {
            by_ref.insert(r, i);
        } else {
            by_loose.insert(it.plain.to_ascii_lowercase(), i);
        }
    }
    let mut queue: VecDeque<usize> = VecDeque::new();
    for (i, it) in items.iter_mut().enumerate() {
        let named = it.kind == Kind::Block && block_names.contains(&crate::blocks::stem(&it.plain));
        if (it.used || named) && it.file_ref.is_some() {
            it.reached = true;
            queue.push_back(i);
        } else if it.used {
            it.reached = true;
        }
    }
    while let Some(i) = queue.pop_front() {
        let (r, source) = (items[i].file_ref.unwrap(), items[i].plain.clone());
        let Ok(stream) = set.open_stream_ref(r) else { continue };
        let Ok(prefix) = tmf_gbx::feedback::decode_prefix(stream) else { continue };
        let Ok((_, refs, _)) = tmf_gbx::gbx::read_header_and_refs(&prefix) else { continue };
        for ext in &refs.refs {
            let Some(target) = refs.resolve(&source, ext) else { continue };
            let found = set.packs()[r.pack].find(&target).map(|index| FileRef { pack: r.pack, index }).or_else(|| set.resolve(&target));
            let idx = found.and_then(|t| by_ref.get(&t).copied()).or_else(|| by_loose.get(&target.replace('/', "\\").to_ascii_lowercase()).copied());
            if let Some(j) = idx
                && !items[j].reached
            {
                items[j].reached = true;
                if items[j].file_ref.is_some() {
                    queue.push_back(j);
                }
            }
        }
    }
}

pub fn run(set: &PackSet, traces: &[PathBuf], csvs: &[PathBuf], out: Option<&Path>) -> Result<()> {
    let mut items = collect(set);
    let (header_only, unmatched) = apply_traces(set, &mut items, traces);
    let block_names = crate::blocks::drawn_names(csvs)?;
    closure(set, &mut items, &block_names);
    let have_trace = !traces.is_empty();

    // (total, read directly, reached = read directly or through references, bytes)
    let mut per_kind: BTreeMap<Kind, (usize, usize, usize, u64)> = BTreeMap::new();
    let mut per_env: BTreeMap<(&str, Kind), (usize, usize, usize)> = BTreeMap::new();
    for it in &items {
        let k = per_kind.entry(it.kind).or_default();
        k.0 += 1;
        k.1 += usize::from(it.used);
        k.2 += usize::from(it.reached);
        k.3 += it.size;
        let e = per_env.entry((it.env, it.kind)).or_default();
        e.0 += 1;
        e.1 += usize::from(it.used);
        e.2 += usize::from(it.reached);
    }
    let pct = |a: usize, b: usize| if b == 0 { 0.0 } else { 100.0 * a as f64 / b as f64 };

    println!("## Files by type (paks + loose GameData without caches)
");
    println!("| Type | Original | read directly | Share | only indirectly reachable | read or reachable | Share | Size MB |
|---|---:|---:|---:|---:|---:|---:|---:|");
    let (mut ta, mut tb, mut tc) = (0, 0, 0);
    for k in Kind::ALL {
        let (n, u, r, s) = per_kind.get(&k).copied().unwrap_or_default();
        println!("| {} | {n} | {u} | {:.1} % | {} | {r} | {:.1} % | {} |", k.label(), pct(u, n), r - u, pct(r, n), s / 1_000_000);
        if k != Kind::Track {
            ta += n;
            tb += u;
            tc += r;
        }
    }
    println!("| **Sum without track row** | **{ta}** | **{tb}** | **{:.1} %** | {} | **{tc}** | **{:.1} %** | |", pct(tb, ta), tc - tb, pct(tc, ta));

    let mut envs: Vec<&str> = ENVS.to_vec();
    envs.push("Common");
    for (title, which) in [("read directly", 1usize), ("read or reachable", 2usize)] {
        println!("
## Per environment ({title}/total)
");
        print!("| Type |");
        for e in &envs {
            print!(" {e} |");
        }
        println!("
|---|{}", "---:|".repeat(envs.len()));
        let pick = |v: (usize, usize, usize)| if which == 1 { v.1 } else { v.2 };
        for k in Kind::ALL {
            print!("| {} |", k.label());
            for e in &envs {
                let v = per_env.get(&(*e, k)).copied().unwrap_or_default();
                if v.0 == 0 {
                    print!(" - |");
                } else {
                    print!(" {}/{} |", pick(v), v.0);
                }
            }
            println!();
        }
        print!("| **Sum without tracks** |");
        for e in &envs {
            let (n, u) = Kind::ALL.iter().filter(|k| **k != Kind::Track).fold((0, 0), |a, k| {
                let v = per_env.get(&(*e, *k)).copied().unwrap_or_default();
                (a.0 + v.0, a.1 + pick(v))
            });
            print!(" **{u}/{n}** |");
        }
        println!();
    }
    if have_trace {
        println!("\nTrace files: {}; stream accesses with only the header area or a partial piece (not counted): {header_only}; lines without a match: {unmatched}", traces.len());
    } else {
        println!("\n(without --trace: used = 0)");
    }

    if let Some(out) = out {
        std::fs::create_dir_all(out)?;
        let mut s = String::from("used\tkind\tenv\tsize\tsource\tplain\n");
        for it in &items {
            let _ = writeln!(s, "{}\t{:?}\t{}\t{}\t{}\t{}", u8::from(it.used), it.kind, it.env, it.size, it.source.replace('\t', "|"), it.plain);
        }
        std::fs::write(out.join("assets.tsv"), s)?;
        eprintln!("Raw list: {}", out.join("assets.tsv").display());
    }
    Ok(())
}

pub fn audio_probe(set: &PackSet) -> Result<()> {
    let (mut ok, mut failed) = (0, 0);
    for env in &ENVS[..7] {
        match tmf_audio::SoundBank::load(set, env) {
            Ok(_) => ok += 1,
            Err(e) => {
                failed += 1;
                eprintln!("SoundBank {env}: {e}");
            }
        }
        let tracks = tmf_audio::music::race_music(set, env);
        eprintln!("{env}: {} race music files", tracks.len());
        for t in &tracks {
            if let Err(e) = tmf_audio::MusicTrack::load(set, t) {
                eprintln!("Music {}: {e}", t.name());
            }
        }
    }
    if let Some(m) = tmf_audio::music::menu_music(set) {
        let _ = tmf_audio::MusicTrack::load(set, &m);
    }
    let ui = tmf_audio::ui::load(set);
    println!("SoundBank loaded: {ok}, errors: {failed}; menu sounds loaded: {}/{}", ui.iter().filter(|s| s.is_some()).count(), ui.len());
    Ok(())
}
