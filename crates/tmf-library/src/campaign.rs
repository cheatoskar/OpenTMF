//! Solo campaigns as the original builds them: `CGameCtnCampaign` files (`*.ConstructionCampaign.Gbx`,
//! `*.GameCtnCampaign.Gbx`, `*.Campaign.Gbx`) list `CGameCtnChallengeGroup`s, each an ordered list of
//! map idents (uid, collection, author). The maps are resolved by uid among the challenges below the
//! campaign file's folder; names, environment, medal times and copper price come from their headers.
//!
//! In TMUF everything lives unencrypted in the install's `GameData\Tracks\Campaigns`, not in the packs.

use crate::extract::{map_price_mood, read_window, record_from_window};
use crate::gbx::{Cursor, Lookback};
use crate::model::*;
use crate::scan;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

const CLASS_CAMPAIGN: u32 = 0x0309_0000;
const CLASS_CHALLENGE_GROUP: u32 = 0x0308_F000;
const CHUNK_CAMPAIGN_GROUPS: u32 = 0x0309_0000;
const CHUNK_CAMPAIGN_NAME: u32 = 0x0309_0004;
const CHUNK_CAMPAIGN_ID: u32 = 0x0309_0006;
const CHUNK_CAMPAIGN_0D: u32 = 0x0309_000D;
const CHUNK_GROUP_NAME: u32 = 0x0308_F002;
const CHUNK_GROUP_MAPS: u32 = 0x0308_F006;
const FACADE: u32 = 0xFACA_DE01;
const SKIP_MARKER: u32 = u32::from_le_bytes(*b"PIKS");

const CACHE_MAGIC: &[u8; 4] = b"TMCP";
/// Bump on any change to the cached types.
const CACHE_VERSION: u32 = 1;

/// The five series of a five-group campaign, in file order (United calls them Start/Easy/Normal/Hard/Extreme).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Series {
    White,
    Green,
    Blue,
    Red,
    Black,
}

impl Series {
    pub const ALL: [Series; 5] = [Series::White, Series::Green, Series::Blue, Series::Red, Series::Black];

    pub fn from_index(i: usize) -> Option<Series> {
        Series::ALL.get(i).copied()
    }
}

/// One campaign map with everything the solo menu and the progress rules need.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackRef {
    pub uid: String,
    pub path: String,
    pub name_raw: String,
    pub name_clean: String,
    pub author: String,
    pub environment: Environment,
    pub map_type: MapType,
    pub laps: u32,
    pub mood: String,
    /// Copper cost (`<desc price>`), `None` when absent.
    pub price: Option<u32>,
    /// Same units as [`MapEntry`]: ms (Race, Puzzle), respawns (Platform), points (Stunts).
    pub bronze_ms: Option<u32>,
    pub silver_ms: Option<u32>,
    pub gold_ms: Option<u32>,
    pub author_ms: Option<u32>,
    pub author_score: Option<u32>,
    pub thumbnail: Option<Thumbnail>,
}

impl TrackRef {
    fn from_map(m: MapEntry, price: Option<u32>, mood: String) -> TrackRef {
        TrackRef {
            uid: m.uid,
            path: m.file.path,
            name_raw: m.name_raw,
            name_clean: m.name_clean,
            author: m.author,
            environment: m.environment,
            map_type: m.map_type,
            laps: m.laps,
            mood,
            price,
            bronze_ms: m.bronze_ms,
            silver_ms: m.silver_ms,
            gold_ms: m.gold_ms,
            author_ms: m.author_ms,
            author_score: m.author_score,
            thumbnail: m.thumbnail,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// Name as stored ("White" in Nations, "Start" in United).
    pub name: String,
    /// In play order; maps whose file is missing are left out (see [`Campaign::missing`]).
    pub tracks: Vec<TrackRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Campaign {
    /// Campaign id (chunk 0x03090006): "Nations", "UnitedRace", "UnitedPuzzle", "ManiaStar", "Base" ...
    pub id: String,
    /// Display name (chunk 0x03090004): "Nations", "United", "Star Track" ...; file stem if absent.
    pub name: String,
    /// Set when all maps share one environment, or when this is one environment of a split campaign.
    pub env: Option<Environment>,
    pub file: PathBuf,
    pub groups: Vec<Group>,
    /// Listed uids without a map file below the campaign folder.
    pub missing: Vec<String>,
}

impl Campaign {
    pub fn tracks(&self) -> impl Iterator<Item = &TrackRef> {
        self.groups.iter().flat_map(|g| g.tracks.iter())
    }

    pub fn track_count(&self) -> usize {
        self.groups.iter().map(|g| g.tracks.len()).sum()
    }
}

#[derive(Debug, Clone, Default)]
pub struct CampaignScan {
    pub campaigns: Vec<Campaign>,
    /// Campaign files that could not be parsed (path, reason).
    pub failed: Vec<(String, String)>,
    /// Files taken from the cache vs. read from disk.
    pub cached: usize,
    pub read: usize,
    pub elapsed_ms: f64,
}

/// Parsed campaign file (cached).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CampaignFile {
    pub id: String,
    pub name: String,
    pub groups: Vec<GroupIdents>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupIdents {
    pub name: String,
    /// (uid, collection) in order.
    pub maps: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
enum Item {
    Track(TrackRef),
    Campaign(CampaignFile),
    Failed(String),
    Other,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Entry {
    file: FileMeta,
    item: Item,
}

/// `GameData/Tracks/Campaigns` of the install that owns `packs`.
pub fn official_campaigns_dir(packs: &Path) -> Option<PathBuf> {
    tmf_paths::resolve_ci(&tmf_paths::game_dir_of(packs), "GameData/Tracks/Campaigns")
}

/// Next to the library cache: `<cache>/campaigns.bin`.
pub fn default_campaign_cache_path() -> PathBuf {
    crate::cache::default_cache_path().with_file_name("campaigns.bin")
}

/// The install's campaigns (Nations, United Race per environment, Puzzle, Platform, Stunts, Star Track,
/// editor bases ...), using the default cache. Empty if the install has no campaign folder.
pub fn campaigns(packs: &Path) -> Vec<Campaign> {
    match official_campaigns_dir(packs) {
        Some(dir) => campaigns_in(&[dir], Some(&default_campaign_cache_path())).campaigns,
        None => Vec::new(),
    }
}

/// Campaigns below any of `roots` (e.g. also the user's `Tracks\Campaigns`, read-only). `cache`: incremental
/// index keyed by path, size and mtime; `None` reads every header.
pub fn campaigns_in(roots: &[PathBuf], cache: Option<&Path>) -> CampaignScan {
    scan_campaigns(roots, cache, true)
}

/// [`campaigns_in`] with every file as one campaign in file order, as the original's solo grid lists it: United
/// Race and Star Track put their environments one after another in each group (Stadium, Island, Desert first).
pub fn campaigns_whole_in(roots: &[PathBuf], cache: Option<&Path>) -> CampaignScan {
    scan_campaigns(roots, cache, false)
}

fn scan_campaigns(roots: &[PathBuf], cache: Option<&Path>, split: bool) -> CampaignScan {
    let start = Instant::now();
    let old: HashMap<String, Entry> = cache
        .map(load_cache)
        .unwrap_or_default()
        .into_iter()
        .map(|e| (e.file.path.clone(), e))
        .collect();
    let walked = scan::walk(roots);
    let mut scan_out = CampaignScan::default();
    let mut to_read = Vec::new();
    let mut entries: Vec<Option<Entry>> = Vec::with_capacity(walked.files.len());
    for f in walked.files {
        if is_replay(f.meta.file_name()) {
            continue;
        }
        match old.get(&f.meta.path) {
            Some(e) if e.file == f.meta => {
                entries.push(Some(e.clone()));
                scan_out.cached += 1;
            }
            _ => {
                to_read.push((entries.len(), f.meta));
                entries.push(None);
            }
        }
    }
    scan_out.read = to_read.len();
    let fresh: Vec<(usize, Entry)> = to_read.into_par_iter().map(|(i, meta)| (i, read_entry(meta))).collect();
    for (i, e) in fresh {
        entries[i] = Some(e);
    }
    let entries: Vec<Entry> = entries.into_iter().flatten().collect();
    if let Some(path) = cache
        && (scan_out.read > 0 || entries.len() != old.len())
    {
        let _ = save_cache(path, &entries);
    }

    let tracks: Vec<&TrackRef> =
        entries.iter().filter_map(|e| if let Item::Track(t) = &e.item { Some(t) } else { None }).collect();
    for e in &entries {
        match &e.item {
            Item::Campaign(c) => scan_out.campaigns.extend(resolve(Path::new(&e.file.path), c, &tracks, split)),
            Item::Failed(why) => scan_out.failed.push((e.file.path.clone(), why.clone())),
            _ => {}
        }
    }
    scan_out.elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    scan_out
}

fn is_replay(name: &str) -> bool {
    name.to_ascii_lowercase().contains(".replay.")
}

fn read_entry(meta: FileMeta) -> Entry {
    let item = match read_window(&meta) {
        Err((_, why)) => Item::Failed(why),
        Ok(buf) => match record_from_window(meta.clone(), &buf) {
            Record::Map(m) => {
                let (price, mood) = map_price_mood(&buf);
                Item::Track(TrackRef::from_map(m, price, mood))
            }
            Record::Other(o) if o.class_id == CLASS_CAMPAIGN => match std::fs::read(meta.path()) {
                Ok(bytes) => match parse_campaign(&bytes) {
                    Ok(c) => Item::Campaign(c),
                    Err(e) => Item::Failed(e),
                },
                Err(e) => Item::Failed(e.to_string()),
            },
            _ => Item::Other,
        },
    };
    Entry { file: meta, item }
}

fn load_cache(path: &Path) -> Vec<Entry> {
    let Ok(bytes) = std::fs::read(path) else { return Vec::new() };
    if bytes.len() < 8 || &bytes[..4] != CACHE_MAGIC || bytes[4..8] != CACHE_VERSION.to_le_bytes() {
        return Vec::new();
    }
    postcard::from_bytes(&bytes[8..]).unwrap_or_default()
}

fn save_cache(path: &Path, entries: &[Entry]) -> std::io::Result<()> {
    let body = postcard::to_stdvec(entries).map_err(std::io::Error::other)?;
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(CACHE_MAGIC);
    out.extend_from_slice(&CACHE_VERSION.to_le_bytes());
    out.extend_from_slice(&body);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, out)?;
    std::fs::rename(tmp, path)
}

/// Resolves the uids below the campaign's folder and splits per environment where the original does.
fn resolve(file: &Path, c: &CampaignFile, tracks: &[&TrackRef], split: bool) -> Vec<Campaign> {
    let dir = file.parent().unwrap_or(Path::new(""));
    let mut by_uid: HashMap<&str, &TrackRef> = HashMap::new();
    for t in tracks.iter().filter(|t| Path::new(&t.path).starts_with(dir)) {
        by_uid.entry(t.uid.as_str()).or_insert(t);
    }
    let mut missing = Vec::new();
    let groups: Vec<Group> = c
        .groups
        .iter()
        .map(|g| Group {
            name: g.name.clone(),
            tracks: g
                .maps
                .iter()
                .filter_map(|(uid, _)| {
                    let t = by_uid.get(uid.as_str()).map(|t| (*t).clone());
                    if t.is_none() {
                        missing.push(uid.clone());
                    }
                    t
                })
                .collect(),
        })
        .collect();
    let name = if c.name.is_empty() { file_stem_of(file) } else { c.name.clone() };
    let base = Campaign { id: c.id.clone(), name, env: None, file: file.to_path_buf(), groups, missing };
    if split { split_by_environment(base) } else { vec![base] }
}

fn file_stem_of(p: &Path) -> String {
    let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    n.split('.').next().unwrap_or(n).to_string()
}

/// United Race and Star Track hold all environments in one file, each group as equal blocks per
/// environment (5 x 7); the menu picks the environment first. Mixed campaigns (Puzzle, Platform,
/// Stunts) have uneven environments per group and stay whole.
fn split_by_environment(mut c: Campaign) -> Vec<Campaign> {
    let mut envs: Vec<Environment> = Vec::new();
    for t in c.tracks() {
        if !envs.contains(&t.environment) {
            envs.push(t.environment);
        }
    }
    if envs.len() == 1 {
        c.env = Some(envs[0]);
        return vec![c];
    }
    let even = !envs.is_empty()
        && c.groups.iter().all(|g| {
            let counts: Vec<usize> =
                envs.iter().map(|e| g.tracks.iter().filter(|t| t.environment == *e).count()).collect();
            counts[0] > 0 && counts.iter().all(|&n| n == counts[0])
        })
        // One map per environment (the editor bases) is a mixed list, not a campaign per environment.
        && c.groups.iter().any(|g| g.tracks.len() >= 2 * envs.len());
    if !even {
        return vec![c];
    }
    envs.iter()
        .map(|&env| Campaign {
            id: c.id.clone(),
            name: c.name.clone(),
            env: Some(env),
            file: c.file.clone(),
            groups: c
                .groups
                .iter()
                .map(|g| Group {
                    name: g.name.clone(),
                    tracks: g.tracks.iter().filter(|t| t.environment == env).cloned().collect(),
                })
                .collect(),
            missing: c.missing.clone(),
        })
        .collect()
}

/// Parses a whole `CGameCtnCampaign` file (binary GBX v6, body LZO or plain, no external refs).
pub fn parse_campaign(bytes: &[u8]) -> Result<CampaignFile, String> {
    let u32_at = |o: usize| -> Result<u32, String> {
        bytes.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| "truncated".to_string())
    };
    if bytes.len() < 17 || &bytes[..3] != b"GBX" || bytes[3..5] != [6, 0] || bytes[5] != b'B' {
        return Err("not a binary GBX v6".into());
    }
    let compressed = bytes[7] == b'C';
    if u32_at(9)? != CLASS_CAMPAIGN {
        return Err(format!("class {:08X}, not CGameCtnCampaign", u32_at(9)?));
    }
    let mut o = 17 + u32_at(13)? as usize;
    o += 4; // node count
    if u32_at(o)? != 0 {
        return Err("external references not supported".into());
    }
    o += 4;
    let body = if compressed {
        let unpacked = u32_at(o)? as usize;
        let packed = u32_at(o + 4)? as usize;
        let data = bytes.get(o + 8..o + 8 + packed).ok_or("truncated body")?;
        lzokay_native::decompress_all_bounded(data, unpacked.min(MAX_BODY)).map_err(|e| format!("LZO: {e:?}"))?
    } else {
        bytes[o..].to_vec()
    };
    parse_body(&body).ok_or_else(|| "unexpected campaign body".into())
}

/// Largest unpacked body; a prepared file could otherwise fill the memory.
const MAX_BODY: usize = 256 << 20;

fn parse_body(body: &[u8]) -> Option<CampaignFile> {
    let mut c = Cursor::new(body);
    let mut out = CampaignFile { id: String::new(), name: String::new(), groups: Vec::new() };
    if c.u32()? != CHUNK_CAMPAIGN_GROUPS {
        return None;
    }
    let _version = c.u32()?;
    let n = c.u32()?;
    for _ in 0..n {
        let index = c.u32()?;
        if index == u32::MAX {
            continue;
        }
        if c.u32()? != CLASS_CHALLENGE_GROUP {
            return None;
        }
        out.groups.push(parse_group(&mut c)?);
    }
    // The remaining chunks only carry names; a surprise there must not lose the groups.
    parse_tail(&mut c, &mut out);
    Some(out)
}

fn parse_group(c: &mut Cursor<'_>) -> Option<GroupIdents> {
    let mut g = GroupIdents { name: String::new(), maps: Vec::new() };
    loop {
        match c.u32()? {
            FACADE => return Some(g),
            CHUNK_GROUP_NAME => g.name = c.string()?,
            CHUNK_GROUP_MAPS => {
                let _version = c.u32()?;
                let n = c.u32()?;
                for _ in 0..n {
                    let uid = lookback_string(c.lookback()?);
                    let collection = lookback_string(c.lookback()?);
                    let _author = c.lookback()?;
                    g.maps.push((uid, collection));
                }
                // Player-built campaigns: an empty list still carries the lookback marker.
                if n == 0 && c.peek_u32() == Some(0x8000_0000) {
                    c.u32()?;
                }
            }
            _ => skip_chunk(c)?,
        }
    }
}

fn parse_tail(c: &mut Cursor<'_>, out: &mut CampaignFile) -> Option<()> {
    loop {
        match c.u32()? {
            FACADE => return Some(()),
            CHUNK_CAMPAIGN_NAME => {
                out.name = c.string()?;
                // Two u32 and 8 bytes of uninitialised memory in every known file.
                c.skip(16)?;
            }
            CHUNK_CAMPAIGN_ID => out.id = lookback_string(c.lookback()?),
            CHUNK_CAMPAIGN_0D => {
                c.u32()?;
            }
            _ => skip_chunk(c)?,
        }
    }
}

/// Skippable chunk after its id: "PIKS", u32 size, data.
fn skip_chunk(c: &mut Cursor<'_>) -> Option<()> {
    if c.u32()? != SKIP_MARKER {
        return None;
    }
    let size = c.u32()? as usize;
    c.skip(size)
}

fn lookback_string(l: Lookback) -> String {
    match l {
        Lookback::Str(s) => s,
        Lookback::Id(n) => n.to_string(),
        Lookback::Empty => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(out: &mut Vec<u8>, v: &str) {
        out.extend((v.len() as u32).to_le_bytes());
        out.extend(v.as_bytes());
    }
    fn u(out: &mut Vec<u8>, v: u32) {
        out.extend(v.to_le_bytes());
    }

    /// Plain-body campaign: one group "White" with uids A and B, then name/id chunks.
    fn sample_file() -> Vec<u8> {
        let mut b = Vec::new();
        u(&mut b, CHUNK_CAMPAIGN_GROUPS);
        u(&mut b, 10);
        u(&mut b, 1);
        u(&mut b, 1);
        u(&mut b, CLASS_CHALLENGE_GROUP);
        u(&mut b, CHUNK_GROUP_NAME);
        s(&mut b, "White");
        u(&mut b, CHUNK_GROUP_MAPS);
        u(&mut b, 0);
        u(&mut b, 2);
        u(&mut b, 3); // lookback version
        u(&mut b, 0x8000_0000);
        s(&mut b, "UID_A");
        u(&mut b, 0x4000_0000);
        s(&mut b, "Stadium");
        u(&mut b, 0x4000_0000);
        s(&mut b, "Nadeo");
        u(&mut b, 0x8000_0000);
        s(&mut b, "UID_B");
        u(&mut b, 0x4000_0002);
        u(&mut b, 0x4000_0003);
        u(&mut b, 0x0308_F00B); // unknown skippable chunk
        u(&mut b, SKIP_MARKER);
        u(&mut b, 4);
        u(&mut b, 7);
        u(&mut b, FACADE);
        u(&mut b, CHUNK_CAMPAIGN_NAME);
        s(&mut b, "Nations");
        b.extend([0u8; 16]);
        u(&mut b, CHUNK_CAMPAIGN_ID);
        u(&mut b, 0x4000_0000);
        s(&mut b, "Nations");
        u(&mut b, CHUNK_CAMPAIGN_0D);
        u(&mut b, 0);
        u(&mut b, FACADE);

        let mut f = b"GBX".to_vec();
        f.extend([6, 0, b'B', b'U', b'U', b'R']);
        u(&mut f, CLASS_CAMPAIGN);
        u(&mut f, 0); // user data size
        u(&mut f, 3); // nodes
        u(&mut f, 0); // external refs
        f.extend(b);
        f
    }

    #[test]
    fn parses_groups_and_names() {
        let c = parse_campaign(&sample_file()).unwrap();
        assert_eq!(c.id, "Nations");
        assert_eq!(c.name, "Nations");
        assert_eq!(c.groups.len(), 1);
        assert_eq!(c.groups[0].name, "White");
        let uids: Vec<&str> = c.groups[0].maps.iter().map(|(u, _)| u.as_str()).collect();
        assert_eq!(uids, ["UID_A", "UID_B"]);
        assert_eq!(c.groups[0].maps[1].1, "Stadium");
    }

    #[test]
    fn empty_group_with_trailing_marker_parses() {
        let mut b = Vec::new();
        u(&mut b, CHUNK_CAMPAIGN_GROUPS);
        u(&mut b, 10);
        u(&mut b, 2);
        for (name, n) in [("Empty", 0u32), ("Full", 1)] {
            u(&mut b, 1);
            u(&mut b, CLASS_CHALLENGE_GROUP);
            u(&mut b, CHUNK_GROUP_NAME);
            s(&mut b, name);
            u(&mut b, CHUNK_GROUP_MAPS);
            u(&mut b, 0);
            u(&mut b, n);
            if n == 0 {
                u(&mut b, 0x8000_0000);
            } else {
                u(&mut b, 3);
                u(&mut b, 0x8000_0000);
                s(&mut b, "UID_A");
                u(&mut b, 0x4000_0000);
                s(&mut b, "Stadium");
                u(&mut b, 0x4000_0000);
                s(&mut b, "me");
            }
            u(&mut b, FACADE);
        }
        u(&mut b, FACADE);
        let mut f = b"GBX".to_vec();
        f.extend([6, 0, b'B', b'U', b'U', b'R']);
        u(&mut f, CLASS_CAMPAIGN);
        u(&mut f, 0);
        u(&mut f, 3);
        u(&mut f, 0);
        f.extend(b);
        let c = parse_campaign(&f).unwrap();
        assert_eq!(c.groups.len(), 2);
        assert!(c.groups[0].maps.is_empty());
        assert_eq!(c.groups[1].maps[0].0, "UID_A");
    }

    #[test]
    fn rejects_other_classes() {
        let mut f = sample_file();
        f[9..13].copy_from_slice(&0x0304_3000u32.to_le_bytes());
        assert!(parse_campaign(&f).is_err());
    }

    fn track(uid: &str, env: Environment) -> TrackRef {
        TrackRef {
            uid: uid.into(),
            path: String::new(),
            name_raw: uid.into(),
            name_clean: uid.into(),
            author: String::new(),
            environment: env,
            map_type: MapType::Race,
            laps: 0,
            mood: String::new(),
            price: None,
            bronze_ms: None,
            silver_ms: None,
            gold_ms: None,
            author_ms: None,
            author_score: None,
            thumbnail: None,
        }
    }

    fn campaign(groups: Vec<Vec<TrackRef>>) -> Campaign {
        Campaign {
            id: "X".into(),
            name: "X".into(),
            env: None,
            file: PathBuf::new(),
            groups: groups.into_iter().map(|tracks| Group { name: "g".into(), tracks }).collect(),
            missing: Vec::new(),
        }
    }

    #[test]
    fn splits_even_blocks_per_environment() {
        use Environment::*;
        let c = campaign(vec![
            vec![track("s1", Stadium), track("s2", Stadium), track("b1", Bay), track("b2", Bay)],
            vec![track("s3", Stadium), track("b3", Bay)],
        ]);
        let split = split_by_environment(c);
        assert_eq!(split.len(), 2);
        assert_eq!(split[0].env, Some(Stadium));
        assert_eq!(split[0].groups[0].tracks.len(), 2);
        assert_eq!(split[1].groups[1].tracks[0].uid, "b3");
    }

    #[test]
    fn keeps_mixed_campaigns_whole() {
        use Environment::*;
        let c = campaign(vec![vec![track("s1", Stadium), track("s2", Stadium), track("b1", Bay)]]);
        let split = split_by_environment(c);
        assert_eq!(split.len(), 1);
        assert_eq!(split[0].env, None);
        let single = split_by_environment(campaign(vec![vec![track("s1", Stadium)]]));
        assert_eq!(single[0].env, Some(Stadium));
    }

    fn real_campaigns() -> CampaignScan {
        let packs = tmf_paths::find_packs(None).expect("TMUF install (Packs)");
        let dir = official_campaigns_dir(&packs).expect("GameData/Tracks/Campaigns");
        campaigns_in(&[dir], None)
    }

    #[test]
    #[ignore = "needs the TMUF install"]
    fn real_nations_campaign_has_65_tracks_in_order() {
        let scan = real_campaigns();
        assert!(scan.failed.is_empty(), "{:?}", scan.failed);
        let nations: Vec<&Campaign> = scan.campaigns.iter().filter(|c| c.id == "Nations").collect();
        assert_eq!(nations.len(), 1);
        let n = nations[0];
        assert_eq!(n.env, Some(Environment::Stadium));
        let names: Vec<&str> = n.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(names, ["White", "Green", "Blue", "Red", "Black"]);
        let sizes: Vec<usize> = n.groups.iter().map(|g| g.tracks.len()).collect();
        assert_eq!(sizes, [15, 15, 15, 15, 5]);
        assert_eq!(n.track_count(), 65);
        for (g, letter) in n.groups.iter().zip(['A', 'B', 'C', 'D', 'E']) {
            for (i, t) in g.tracks.iter().enumerate() {
                let prefix = format!("{letter}{:02}", i + 1);
                assert!(t.name_clean.starts_with(&prefix), "{} at {prefix}", t.name_clean);
                assert!(t.price.is_some(), "{} without price", t.name_clean);
                assert!(t.author_ms.is_some() && t.gold_ms.is_some(), "{} without medal times", t.name_clean);
            }
        }
        assert_eq!(n.groups[0].tracks[0].name_clean, "A01-Race");
        assert_eq!(n.groups[4].tracks[4].name_clean, "E05-Endurance");
    }

    #[test]
    #[ignore = "needs the TMUF install"]
    fn real_united_race_is_split_per_environment() {
        let scan = real_campaigns();
        let race: Vec<&Campaign> = scan.campaigns.iter().filter(|c| c.id == "UnitedRace").collect();
        let base: Vec<&Campaign> = scan.campaigns.iter().filter(|c| c.id == "Base").collect();
        assert_eq!(base.len(), 1);
        assert_eq!(race.len(), 7);
        for c in &race {
            let sizes: Vec<usize> = c.groups.iter().map(|g| g.tracks.len()).collect();
            assert_eq!(sizes, [5, 5, 5, 5, 1], "{:?}", c.env);
            assert!(c.missing.is_empty());
        }
        for id in ["UnitedPuzzle", "UnitedPlatform", "UnitedStunts"] {
            let c: Vec<&Campaign> = scan.campaigns.iter().filter(|c| c.id == id).collect();
            assert_eq!(c.len(), 1, "{id}");
            assert_eq!(c[0].env, None, "{id}");
            assert!(c[0].track_count() > 0, "{id}");
        }
    }

    /// Reference `abgleich/paare/05` and `64`: page 1 of United Race White is StadiumA1-5, IslandA1-5, DesertA1-5,
    /// Star Track's the same environments.
    #[test]
    #[ignore = "needs the TMUF install"]
    fn real_whole_campaigns_keep_the_file_order() {
        let packs = tmf_paths::find_packs(None).expect("TMUF install (Packs)");
        let dir = official_campaigns_dir(&packs).expect("GameData/Tracks/Campaigns");
        let scan = campaigns_whole_in(&[dir], None);
        let by_id = |id: &str| scan.campaigns.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("{id}"));
        let white = |id: &str| by_id(id).groups[0].tracks.iter().map(|t| t.name_clean.clone()).collect::<Vec<_>>();
        let race = white("UnitedRace");
        assert_eq!(race.len(), 35);
        let expect: Vec<String> =
            ["Stadium", "Island", "Desert"].iter().flat_map(|e| (1..=5).map(move |i| format!("{e}A{i}"))).collect();
        assert_eq!(race[..15], expect[..]);
        let star = white("ManiaStar");
        assert!(star[0].starts_with("StarStadium") && star[5].starts_with("StarIsland") && star[10].starts_with("StarDesert"), "{star:?}");
        assert_eq!(by_id("Nations").groups[0].tracks[0].name_clean, "A01-Race");
    }

    #[test]
    #[ignore = "needs the TMUF install; prints the structure"]
    fn real_dump() {
        let packs = tmf_paths::find_packs(None).unwrap();
        let dir = official_campaigns_dir(&packs).unwrap();
        let cache = std::env::temp_dir().join("tmf-library-campaigns-test.bin");
        let _ = std::fs::remove_file(&cache);
        let cold = campaigns_in(std::slice::from_ref(&dir), Some(&cache));
        let scan = campaigns_in(&[dir], Some(&cache));
        let _ = std::fs::remove_file(&cache);
        println!("cold {:.1} ms, warm {:.1} ms", cold.elapsed_ms, scan.elapsed_ms);
        assert_eq!(cold.campaigns, scan.campaigns);
        for c in &scan.campaigns {
            let sizes: Vec<usize> = c.groups.iter().map(|g| g.tracks.len()).collect();
            println!("{} / {} {:?}: {:?} missing {:?}", c.id, c.name, c.env, sizes, c.missing);
        }
        println!("read {} cached {} in {:.1} ms", scan.read, scan.cached, scan.elapsed_ms);
    }
}
