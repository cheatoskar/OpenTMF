//! Build a [`Record`] from the GBX header of a file.

use crate::gbx::{self, Cursor, HeaderLayout, Lookback, ParseError};
use crate::model::*;
use crate::text::{find_tag, strip_format_codes, url_decode};
use std::fs::File;
use std::io::Read;
use std::path::Path;

/// Initial read size. The header chunks (without thumbnail) are usually under 1 KB;
/// if the window is not enough, more is read.
const INITIAL_READ: usize = 4096;

/// Reads the file header and builds the record. Errors end up as `Record::Failed`.
pub fn read_record(meta: FileMeta) -> Record {
    match read_window(&meta) {
        Ok(buf) => record_from_window(meta, &buf),
        Err((kind, detail)) => Record::Failed(FailedEntry { file: meta, kind, detail }),
    }
}

fn read_fully(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

fn io_err(e: std::io::Error) -> (ErrorKind, String) {
    (ErrorKind::Io, e.to_string())
}

fn parse_err(e: ParseError) -> (ErrorKind, String) {
    match e {
        ParseError::NotGbx => (ErrorKind::NotGbx, String::new()),
        ParseError::TextFormat => (ErrorKind::TextFormat, String::new()),
        ParseError::UnsupportedVersion(v) => (ErrorKind::UnsupportedVersion, format!("Version {v}")),
        ParseError::BadChunkTable(m) => (ErrorKind::BadChunkTable, m.to_string()),
        ParseError::NeedMore(n) => (ErrorKind::Truncated, format!("needs {n} bytes")),
    }
}

/// Reads from the start of the file exactly as much as the header needs.
pub(crate) fn read_window(meta: &FileMeta) -> Result<Vec<u8>, (ErrorKind, String)> {
    let mut f = File::open(meta.path()).map_err(io_err)?;
    let mut buf = vec![0u8; INITIAL_READ];
    let n = read_fully(&mut f, &mut buf).map_err(io_err)?;
    buf.truncate(n);
    if n == 0 {
        return Err((ErrorKind::Empty, String::new()));
    }
    loop {
        let need = match gbx::parse_layout(&buf) {
            Ok(l) if l.required_len <= buf.len() => return Ok(buf),
            Ok(l) => l.required_len,
            Err(ParseError::NeedMore(n)) => n,
            Err(e) => return Err(parse_err(e)),
        };
        let have = buf.len();
        buf.resize(need, 0);
        let got = read_fully(&mut f, &mut buf[have..]).map_err(io_err)?;
        if got < need - have {
            buf.truncate(have + got);
            return Err((ErrorKind::Truncated, format!("file has {} bytes, header needs {need}", buf.len())));
        }
    }
}

/// Pure function: turn a window (from the start of the file) into a record.
pub fn record_from_window(meta: FileMeta, buf: &[u8]) -> Record {
    let layout = match gbx::parse_layout(buf) {
        Ok(l) => l,
        Err(e) => {
            let (kind, detail) = parse_err(e);
            return Record::Failed(FailedEntry { file: meta, kind, detail });
        }
    };
    let result = match layout.class_id {
        gbx::CLASS_MAP => extract_map(meta.clone(), &layout, buf).map(Record::Map),
        gbx::CLASS_REPLAY => extract_replay(meta.clone(), &layout, buf).map(Record::Replay),
        other => return Record::Other(OtherEntry { file: meta, class_id: other }),
    };
    match result {
        Ok(r) => r,
        Err(detail) => Record::Failed(FailedEntry { file: meta, kind: ErrorKind::MissingData, detail }),
    }
}

/// Content of a string chunk (u32 length + text), e.g. the XML.
fn xml_chunk<'a>(layout: &HeaderLayout, buf: &'a [u8], id: u32) -> Option<std::borrow::Cow<'a, str>> {
    let data = layout.chunk_data(buf, id)?;
    let len = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
    Some(String::from_utf8_lossy(data.get(4..4 + len)?))
}

fn collection_env(lb: &Lookback) -> Option<Environment> {
    match lb {
        Lookback::Str(s) => Some(Environment::from_name(s)),
        _ => None,
    }
}

struct MapBinary {
    uid: String,
    env: Option<Environment>,
    author: String,
    name: String,
}

/// Chunk 0x03043003: u8 version, Ident (uid, collection, author), Name.
fn map_binary(layout: &HeaderLayout, buf: &[u8]) -> Option<MapBinary> {
    let data = layout.chunk_data(buf, gbx::CHUNK_MAP_INFO)?;
    let mut c = Cursor::new(data);
    let _version = c.u8()?;
    let uid = c.lookback()?.as_str()?.to_string();
    let env = collection_env(&c.lookback()?);
    let author = c.lookback()?.as_str().unwrap_or("").to_string();
    let name = c.string()?;
    Some(MapBinary { uid, env, author, name })
}

/// The name of a challenge as its binary header has it. The XML name is URL-encoded in files of older games; the
/// XML version doesn't tell (TMc.6 of game version 0.2.0.8 still is).
pub fn challenge_name(bytes: &[u8]) -> Option<String> {
    let layout = gbx::parse_layout(bytes).ok()?;
    (layout.class_id == gbx::CLASS_MAP).then(|| map_binary(&layout, bytes))?.map(|b| b.name).filter(|n| !n.is_empty())
}

fn extract_map(file: FileMeta, layout: &HeaderLayout, buf: &[u8]) -> Result<MapEntry, String> {
    let xml = xml_chunk(layout, buf, gbx::CHUNK_MAP_XML);
    let bin = map_binary(layout, buf);

    let ident = xml.as_deref().and_then(|x| find_tag(x, "ident"));
    let desc = xml.as_deref().and_then(|x| find_tag(x, "desc"));
    let times = xml.as_deref().and_then(|x| find_tag(x, "times"));

    let uid = ident
        .as_ref()
        .and_then(|t| t.get("uid"))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| bin.as_ref().map(|b| b.uid.clone()).filter(|s| !s.is_empty()))
        .ok_or_else(|| "no map UID in the header".to_string())?;

    // The name from the binary chunk is more reliable: the XML names of old files (TMc.5 and
    // older, e.g. the Nadeo campaign) are URL-encoded ("Bonus+A-0").
    let name_raw = bin
        .as_ref()
        .map(|b| b.name.clone())
        .or_else(|| ident.as_ref().and_then(|t| t.get("name")).map(|n| xml_name(xml.as_deref(), n)))
        .unwrap_or_default();
    let author = ident
        .as_ref()
        .and_then(|t| t.get("author"))
        .map(str::to_string)
        .or_else(|| bin.as_ref().map(|b| b.author.clone()))
        .unwrap_or_default();
    let environment = desc
        .as_ref()
        .and_then(|t| t.get("envir"))
        .map(Environment::from_name)
        .or_else(|| bin.as_ref().and_then(|b| b.env))
        .unwrap_or(Environment::Unknown);
    let map_type = desc.as_ref().and_then(|t| t.get("type")).map(MapType::from_name).unwrap_or(MapType::Other);
    let laps = desc.as_ref().and_then(|t| t.get_u32("nblaps")).unwrap_or(0);
    let get = |key: &str| times.as_ref().and_then(|t| t.get_u32(key)).filter(|&v| v != u32::MAX);
    // Only the author time is a plain "0 = none" time; the thresholds keep their 0 (Platform gold = 0 respawns).
    let time = |key: &str| get(key).filter(|&v| v != 0);

    let name_clean = {
        let c = strip_format_codes(&name_raw);
        if c.is_empty() { file_stem(file.file_name()).to_string() } else { c }
    };

    Ok(MapEntry {
        thumbnail: thumbnail(layout, buf),
        uid,
        name_raw,
        name_clean,
        environment,
        author,
        map_type,
        laps,
        bronze_ms: get("bronze"),
        silver_ms: get("silver"),
        gold_ms: get("gold"),
        author_ms: time("authortime"),
        author_score: get("authorscore"),
        own_blocks: xml.as_deref().and_then(|x| find_tag(x, "opentmf")).is_some_and(|t| t.get("blocks") == Some("own")),
        file,
    })
}

/// `price` (copper cost) and `mood` from `<desc>` of a map header window.
pub(crate) fn map_price_mood(buf: &[u8]) -> (Option<u32>, String) {
    let Ok(layout) = gbx::parse_layout(buf) else { return (None, String::new()) };
    let xml = xml_chunk(&layout, buf, gbx::CHUNK_MAP_XML);
    let desc = xml.as_deref().and_then(|x| find_tag(x, "desc"));
    let price = desc.as_ref().and_then(|t| t.get_u32("price"));
    let mood = desc.as_ref().and_then(|t| t.get("mood")).unwrap_or("").to_string();
    (price, mood)
}

/// XML name; for old header versions (`TMc.1`..`TMc.5`) URL-decode first.
fn xml_name(xml: Option<&str>, name: &str) -> String {
    let old = xml
        .and_then(|x| find_tag(x, "header"))
        .and_then(|t| t.get("version").and_then(|v| v.strip_prefix("TMc.")).and_then(|v| v.parse::<u32>().ok()))
        .is_some_and(|v| v < 6);
    if old { url_decode(name) } else { name.to_string() }
}

fn thumbnail(layout: &HeaderLayout, buf: &[u8]) -> Option<Thumbnail> {
    let c = layout.chunk(gbx::CHUNK_MAP_THUMB)?;
    let start = c.offset as usize;
    let head = buf.get(start..start + gbx::THUMB_PREFIX_LEN)?;
    let version = u32::from_le_bytes(head[0..4].try_into().ok()?);
    let len = u32::from_le_bytes(head[4..8].try_into().ok()?);
    if version == 0 || &head[8..] != gbx::THUMB_TAG || len == 0 {
        return None;
    }
    if gbx::THUMB_PREFIX_LEN as u64 + len as u64 > c.size as u64 {
        return None;
    }
    Some(Thumbnail { offset: c.offset + gbx::THUMB_PREFIX_LEN as u64, len })
}

struct ReplayBinary {
    uid: String,
    env: Option<Environment>,
    author: String,
    time: Option<u32>,
    /// The chunk says that there is no finish; `best` of the XML is then how long the run went.
    unfinished: bool,
    nickname: String,
    login: String,
}

/// Chunk 0x03093000: u32 version, ident (uid, collection, author), u32 time, nickname, login from v6.
fn replay_binary(layout: &HeaderLayout, buf: &[u8]) -> Option<ReplayBinary> {
    let data = layout.chunk_data(buf, gbx::CHUNK_REPLAY_INFO)?;
    let mut c = Cursor::new(data);
    let version = c.u32()?;
    if version < 2 {
        return None;
    }
    let uid = c.lookback()?.as_str()?.to_string();
    let env = collection_env(&c.lookback()?);
    let author = c.lookback()?.as_str().unwrap_or("").to_string();
    let raw_time = c.u32();
    let time = raw_time.filter(|&t| t != 0 && t != u32::MAX);
    let nickname = c.string().unwrap_or_default();
    let login = if version >= 6 { c.string().unwrap_or_default() } else { String::new() };
    Some(ReplayBinary { uid, env, author, time, unfinished: raw_time == Some(u32::MAX), nickname, login })
}

fn extract_replay(file: FileMeta, layout: &HeaderLayout, buf: &[u8]) -> Result<ReplayEntry, String> {
    let xml = xml_chunk(layout, buf, gbx::CHUNK_REPLAY_XML);
    let bin = replay_binary(layout, buf);

    // Depending on the version the map is `<challenge ...>` or `<map ...>` in the XML.
    let map_tag = xml
        .as_deref()
        .and_then(|x| find_tag(x, "challenge").or_else(|| find_tag(x, "map")));
    let times = xml.as_deref().and_then(|x| find_tag(x, "times"));
    let desc = xml.as_deref().and_then(|x| find_tag(x, "desc"));

    let map_uid = bin
        .as_ref()
        .map(|b| b.uid.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| map_tag.as_ref().and_then(|t| t.get("uid")).filter(|s| !s.is_empty()).map(str::to_string))
        .ok_or_else(|| "no map UID in the replay header".to_string())?;

    let mods = xml.as_deref().and_then(|x| find_tag(x, "opentmf")).map(|t| ModRun {
        modes: t.get("mods").unwrap_or_default().chars().take(MAX_MODES_TEXT).collect(),
        time_ms: t.get_u32("time").filter(|&v| v != 0 && v != u32::MAX),
    });
    let time_ms = bin
        .as_ref()
        .and_then(|b| b.time)
        .or_else(|| times.as_ref().and_then(|t| t.get_u32("best")).filter(|&v| v != 0 && v != u32::MAX))
        .filter(|_| mods.is_none() && !bin.as_ref().is_some_and(|b| b.unfinished));
    let environment = bin
        .as_ref()
        .and_then(|b| b.env)
        .or_else(|| desc.as_ref().and_then(|t| t.get("envir")).map(Environment::from_name))
        .or_else(|| map_tag.as_ref().and_then(|t| t.get("envir")).map(Environment::from_name))
        .unwrap_or(Environment::Unknown);
    let map_author = bin
        .as_ref()
        .map(|b| b.author.clone())
        .or_else(|| map_tag.as_ref().and_then(|t| t.get("author")).map(str::to_string))
        .unwrap_or_default();
    let (player_raw, login) = bin.map(|b| (b.nickname, b.login)).unwrap_or_default();
    let player_clean = strip_format_codes(&player_raw);
    let autosave = is_autosave(&file.path);

    Ok(ReplayEntry { map_uid, time_ms, player_raw, player_clean, login, environment, map_author, autosave, mods, file })
}

const MAX_MODES_TEXT: usize = 128;

/// One of the many attempts kept beside a track's autosave (`tmf_replay::tries`)?
pub fn is_try(path: &Path) -> bool {
    let named = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| crate::autosaves::attempt(n).is_some());
    named && is_autosave(&path.to_string_lossy())
}

/// Is the file in a folder named `Autosaves` (case-insensitive)?
pub fn is_autosave(path: &str) -> bool {
    let mut parts = path.rsplit(['\\', '/']);
    parts.next(); // file name
    parts.any(|p| p.eq_ignore_ascii_case("Autosaves"))
}

/// File name without the extension `.Challenge.Gbx` / `.Replay.Gbx` / `.Gbx`.
pub fn file_stem(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for suf in [".challenge.gbx", ".map.gbx", ".replay.gbx", ".gbx"] {
        if lower.ends_with(suf) {
            return &name[..name.len() - suf.len()];
        }
    }
    name
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::gbx::testutil::*;

    /// A replay that says which track it belongs to.
    pub(crate) fn sample_replay(uid: &str) -> Vec<u8> {
        build_gbx(0x0309_3000, &[(gbx::CHUNK_REPLAY_INFO, false, replay_info_chunk(uid, "Stadium", "a", 48_690, "n", "l"))])
    }

    fn meta(path: &str) -> FileMeta {
        FileMeta { path: path.into(), size: 0, mtime_ns: 0 }
    }

    fn xml_chunk_bytes(xml: &str) -> Vec<u8> {
        tm_string(xml)
    }

    fn map_info_chunk(uid: &str, coll: &str, author: &str, name: &str) -> Vec<u8> {
        let mut v = vec![5u8];
        let mut w = LbWriter::new();
        w.new_str(0x8000_0000, uid);
        w.new_str(0x4000_0000, coll);
        w.new_str(0x8000_0000, author);
        v.extend_from_slice(&w.out);
        v.extend_from_slice(&tm_string(name));
        v
    }

    fn thumb_chunk(jpeg: &[u8]) -> Vec<u8> {
        let mut v = 1u32.to_le_bytes().to_vec();
        v.extend_from_slice(&(jpeg.len() as u32).to_le_bytes());
        v.extend_from_slice(gbx::THUMB_TAG);
        v.extend_from_slice(jpeg);
        v.extend_from_slice(b"</Thumbnail.jpg><Comments></Comments>");
        v
    }

    const MAP_XML: &str = r#"<header type="challenge" version="TMc.6" exever="2.11.16"><ident uid="RFQePbUh323PYWMwJireBEJRD08" name="$w$f9fS$ff0we$f9fe$ff0t" author="_jmf_nadeo"/><desc envir="Stadium" mood="Day" type="Race" nblaps="0" price="518" /><times bronze="41000" silver="33000" gold="29000" authortime="27030" authorscore="27030"/><deps></deps></header>"#;

    fn sample_map() -> Vec<u8> {
        build_gbx(
            0x0304_3000,
            &[
                (gbx::CHUNK_MAP_INFO, false, map_info_chunk("UIDBIN", "Stadium", "binauthor", "$w$f9fS$ff0we$f9fe$ff0t")),
                (gbx::CHUNK_MAP_XML, true, xml_chunk_bytes(MAP_XML)),
                (gbx::CHUNK_MAP_THUMB, true, thumb_chunk(&[0xFF, 0xD8, 1, 2, 3, 0xFF, 0xD9])),
            ],
        )
    }

    #[test]
    fn map_from_xml() {
        let f = sample_map();
        let Record::Map(m) = record_from_window(meta("C:/x/Sweet.Challenge.Gbx"), &f) else { panic!("not a map") };
        assert_eq!(m.uid, "RFQePbUh323PYWMwJireBEJRD08");
        assert_eq!(m.name_raw, "$w$f9fS$ff0we$f9fe$ff0t");
        assert_eq!(m.name_clean, "Sweet");
        assert_eq!(m.author, "_jmf_nadeo");
        assert_eq!(m.environment, Environment::Stadium);
        assert_eq!(m.map_type, MapType::Race);
        assert_eq!((m.bronze_ms, m.silver_ms, m.gold_ms, m.author_ms), (Some(41000), Some(33000), Some(29000), Some(27030)));
        assert_eq!(m.author_score, Some(27030));
        let t = m.thumbnail.unwrap();
        assert_eq!(t.len, 7);
        assert_eq!(&f[t.offset as usize..][..2], &[0xFF, 0xD8]);
        assert_eq!(&f[t.offset as usize + 5..][..2], &[0xFF, 0xD9]);
    }

    #[test]
    fn own_blocks_are_told_by_the_header() {
        let own = |tag: &str| {
            let xml = MAP_XML.replace("<deps>", &format!("{tag}<deps>"));
            let f = build_gbx(0x0304_3000, &[(gbx::CHUNK_MAP_XML, true, xml_chunk_bytes(&xml))]);
            let Record::Map(m) = record_from_window(meta("C:/x/S.Challenge.Gbx"), &f) else { panic!() };
            m.own_blocks
        };
        assert!(own(r#"<opentmf blocks="own"/>"#) && own(r#"<opentmf ground="open" size="64x64" blocks="own"/>"#));
        assert!(!own("") && !own(r#"<opentmf ground="open" size="64x64"/>"#));
    }

    #[test]
    fn platform_zero_thresholds_are_kept() {
        let xml = r#"<header type="challenge" version="TMc.6"><ident uid="P1" name="p" author="a"/><desc envir="Stadium" type="Platform" nblaps="0"/><times bronze="10" silver="3" gold="0" authortime="81460" authorscore="0"/></header>"#;
        let f = build_gbx(0x0304_3000, &[(gbx::CHUNK_MAP_XML, true, xml_chunk_bytes(xml))]);
        let Record::Map(m) = record_from_window(meta("C:/x/P.Challenge.Gbx"), &f) else { panic!() };
        assert_eq!(m.map_type, MapType::Platform);
        assert_eq!((m.bronze_ms, m.silver_ms, m.gold_ms), (Some(10), Some(3), Some(0)));
        assert_eq!((m.author_ms, m.author_score), (Some(81460), Some(0)));
    }

    #[test]
    fn missing_times_stay_absent() {
        let xml = r#"<header type="challenge"><ident uid="U" name="n" author="a"/><desc envir="Stadium" type="Stunts"/></header>"#;
        let f = build_gbx(0x0304_3000, &[(gbx::CHUNK_MAP_XML, true, xml_chunk_bytes(xml))]);
        let Record::Map(m) = record_from_window(meta("C:/x/S.Challenge.Gbx"), &f) else { panic!() };
        assert_eq!((m.bronze_ms, m.gold_ms, m.author_ms, m.author_score), (None, None, None, None));
    }

    #[test]
    fn map_falls_back_to_binary_chunk_without_xml() {
        let f = build_gbx(
            0x0304_3000,
            &[(gbx::CHUNK_MAP_INFO, false, map_info_chunk("UIDBIN", "Snow", "binauthor", "$oBinName"))],
        );
        let Record::Map(m) = record_from_window(meta("C:/x/a.Challenge.Gbx"), &f) else { panic!() };
        assert_eq!(m.uid, "UIDBIN");
        assert_eq!(m.name_clean, "BinName");
        assert_eq!(m.author, "binauthor");
        assert_eq!(m.environment, Environment::Snow);
        assert_eq!(m.author_ms, None);
        assert!(m.thumbnail.is_none());
    }

    #[test]
    fn old_xml_names_are_url_decoded_but_binary_name_wins() {
        let xml = r#"<header type="challenge" version="TMc.5"><ident uid="U" name="Bonus+A-0%21" author="Nadeo"/></header>"#;
        let f = build_gbx(0x2400_3000, &[(0x2400_3005, false, xml_chunk_bytes(xml))]);
        let Record::Map(m) = record_from_window(meta("C:/x/a.Challenge.Gbx"), &f) else { panic!() };
        assert_eq!(m.name_raw, "Bonus A-0!");
        let f = build_gbx(
            0x2400_3000,
            &[
                (0x2400_3003, false, map_info_chunk("U", "Stadium", "Nadeo", "Bonus A-0")),
                (0x2400_3005, false, xml_chunk_bytes(xml)),
            ],
        );
        let Record::Map(m) = record_from_window(meta("C:/x/a.Challenge.Gbx"), &f) else { panic!() };
        assert_eq!(m.name_raw, "Bonus A-0");
    }

    #[test]
    fn challenge_name_ignores_the_encoded_xml_name_of_tmc6() {
        let xml = r#"<header type="challenge" version="TMc.6" exever="0.2.0.8"><ident uid="U" name="Speed%21" author="a"/></header>"#;
        let xml = || (0x2400_3005, false, xml_chunk_bytes(xml));
        let f = build_gbx(0x2400_3000, &[(0x2400_3003, false, map_info_chunk("U", "Island", "a", "Speed!")), xml()]);
        assert_eq!(challenge_name(&f).as_deref(), Some("Speed!"));
        assert_eq!(challenge_name(&build_gbx(0x2400_3000, &[xml()])), None);
        assert_eq!(challenge_name(b"no gbx"), None);
    }

    #[test]
    fn map_without_any_uid_fails_with_missing_data() {
        let f = build_gbx(0x0304_3000, &[(0x0304_3004, false, vec![6, 0, 0, 0])]);
        let Record::Failed(e) = record_from_window(meta("x"), &f) else { panic!() };
        assert_eq!(e.kind, ErrorKind::MissingData);
    }

    #[test]
    fn empty_name_uses_file_stem() {
        let xml = r#"<header><ident uid="U" name="$z" author="a"/><desc envir="Rally" type="Platform"/></header>"#;
        let f = build_gbx(0x0304_3000, &[(gbx::CHUNK_MAP_XML, true, xml_chunk_bytes(xml))]);
        let Record::Map(m) = record_from_window(meta("C:/x/Mein Track.Challenge.Gbx"), &f) else { panic!() };
        assert_eq!(m.name_clean, "Mein Track");
        assert_eq!(m.environment, Environment::Rally);
        assert_eq!(m.map_type, MapType::Platform);
    }

    fn replay_info_chunk(uid: &str, coll: &str, author: &str, time: u32, nick: &str, login: &str) -> Vec<u8> {
        let mut v = 7u32.to_le_bytes().to_vec();
        let mut w = LbWriter::new();
        w.new_str(0x8000_0000, uid);
        w.new_str(0x4000_0000, coll);
        w.new_str(0x8000_0000, author);
        v.extend_from_slice(&w.out);
        v.extend_from_slice(&time.to_le_bytes());
        v.extend_from_slice(&tm_string(nick));
        v.extend_from_slice(&tm_string(login));
        v
    }

    #[test]
    fn replay_with_old_class_id() {
        let xml = r#"<header type="replay" version="TMr.7"><challenge uid="XML_UID"/><times best="15730" respawns="0" stuntscore="2" validable="1"/></header>"#;
        let f = build_gbx(
            0x2407_E000,
            &[
                (gbx::CHUNK_REPLAY_INFO, false, replay_info_chunk("MAPUID", "Stadium", "deadsun_", 15730, "[TAS]$oheld", "login1")),
                (gbx::CHUNK_REPLAY_XML, true, xml_chunk_bytes(xml)),
            ],
        );
        let Record::Replay(r) = record_from_window(meta("C:/T/Replays/Autosaves/x.Replay.Gbx"), &f) else { panic!() };
        assert_eq!(r.map_uid, "MAPUID");
        assert_eq!(r.time_ms, Some(15730));
        assert_eq!(r.player_raw, "[TAS]$oheld");
        assert_eq!(r.player_clean, "[TAS]held");
        assert_eq!(r.login, "login1");
        assert_eq!(r.environment, Environment::Stadium);
        assert_eq!(r.map_author, "deadsun_");
        assert!(r.autosave);
    }

    #[test]
    fn replay_without_finish_has_no_time_and_falls_back_to_xml_uid() {
        let xml = r#"<header type="replay"><challenge uid="XML_UID"/><times best="4294967295"/></header>"#;
        let f = build_gbx(0x0309_3000, &[(gbx::CHUNK_REPLAY_XML, true, xml_chunk_bytes(xml))]);
        let Record::Replay(r) = record_from_window(meta("C:/T/Replays/x.Replay.Gbx"), &f) else { panic!() };
        assert_eq!(r.map_uid, "XML_UID");
        assert_eq!(r.time_ms, None);
        assert!(!r.autosave);
    }

    #[test]
    fn a_run_with_game_modes_never_has_a_time_that_counts() {
        let xml = r#"<header type="replay" version="TMr.7" exever="2.11.26"><challenge uid="U1"/><times best="20000" respawns="0" stuntscore="0" validable="0"/><opentmf version="0.4.0" mods="portal items" time="12340"/></header>"#;
        for time in [u32::MAX, 20_000] {
            let f = build_gbx(0x0309_3000, &[(gbx::CHUNK_REPLAY_INFO, false, replay_info_chunk("U1", "Stadium", "a", time, "n", "l")), (gbx::CHUNK_REPLAY_XML, true, xml_chunk_bytes(xml))]);
            let Record::Replay(r) = record_from_window(meta("C:/x/r.Replay.Gbx"), &f) else { panic!("not a replay") };
            assert_eq!(r.time_ms, None);
            assert_eq!(r.mods, Some(ModRun { modes: "portal items".into(), time_ms: Some(12_340) }));
        }
    }

    #[test]
    fn replay_dnf_time_sentinel() {
        let f = build_gbx(
            0x0309_3000,
            &[
                (gbx::CHUNK_REPLAY_INFO, false, replay_info_chunk("U", "Stadium", "a", u32::MAX, "n", "l")),
                (gbx::CHUNK_REPLAY_XML, true, xml_chunk_bytes(r#"<header type="replay"><challenge uid="U"/><times best="5000"/></header>"#)),
            ],
        );
        let Record::Replay(r) = record_from_window(meta("x"), &f) else { panic!() };
        assert_eq!(r.time_ms, None);
    }

    #[test]
    fn other_class_is_not_an_error() {
        let f = build_gbx(0x0309_2000, &[(0x0309_2000, false, vec![1, 2, 3, 4])]);
        let Record::Other(o) = record_from_window(meta("x"), &f) else { panic!() };
        assert_eq!(o.class_id, 0x0309_2000);
    }

    #[test]
    fn garbage_inputs_are_classified() {
        let Record::Failed(e) = record_from_window(meta("x"), b"MZ\x90\x00 not gbx at all") else { panic!() };
        assert_eq!(e.kind, ErrorKind::NotGbx);
        let mut f = sample_map();
        f[3] = 5;
        let Record::Failed(e) = record_from_window(meta("x"), &f) else { panic!() };
        assert_eq!(e.kind, ErrorKind::UnsupportedVersion);
        // truncated window in the middle of the chunk table
        let Record::Failed(e) = record_from_window(meta("x"), &sample_map()[..30]) else { panic!() };
        assert_eq!(e.kind, ErrorKind::Truncated);
    }

    #[test]
    fn autosave_detection() {
        assert!(is_autosave("C:\\T\\Replays\\Autosaves\\a.Replay.Gbx"));
        assert!(is_autosave("C:/T/Replays/autosaves/before Upload/a.Replay.Gbx"));
        assert!(!is_autosave("C:/T/Replays/a.Replay.Gbx"));
        let sorted = |f: &str| is_try(Path::new(&format!("T/Autosaves/A01_x/Tries/{f}.Replay.Gbx")));
        assert_eq!((sorted("00001 open 0-05-00 cp0"), sorted("a"), is_try(Path::new("Tries/00001 open 0-05-00.Replay.Gbx"))), (true, false, false));
        assert!(is_try(Path::new("T/Autosaves/A01_x 00001 finish 0-48-69.Replay.Gbx")), "and side by side");
        assert!(!is_autosave("C:/T/Autosaves.Replay.Gbx"));
    }

    #[test]
    fn stems() {
        assert_eq!(file_stem("A B.Challenge.Gbx"), "A B");
        assert_eq!(file_stem("x.replay.gbx"), "x");
        assert_eq!(file_stem("y.Map.Gbx"), "y");
        assert_eq!(file_stem("noext"), "noext");
    }

    #[test]
    fn short_files_read_from_disk_are_classified() {
        let dir = std::env::temp_dir().join(format!("tmf-library-test-{}-short", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("empty.Challenge.Gbx");
        std::fs::write(&p, b"").unwrap();
        let Record::Failed(e) = read_record(FileMeta { path: p.to_str().unwrap().into(), size: 0, mtime_ns: 0 }) else { panic!() };
        assert_eq!(e.kind, ErrorKind::Empty);
        let p2 = dir.join("cut.Challenge.Gbx");
        std::fs::write(&p2, &sample_map()[..40]).unwrap();
        let Record::Failed(e) = read_record(FileMeta { path: p2.to_str().unwrap().into(), size: 40, mtime_ns: 0 }) else { panic!() };
        assert_eq!(e.kind, ErrorKind::Truncated);
        let p3 = dir.join("ok.Challenge.Gbx");
        std::fs::write(&p3, sample_map()).unwrap();
        assert!(matches!(read_record(FileMeta { path: p3.to_str().unwrap().into(), size: 0, mtime_ns: 0 }), Record::Map(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Tests against the real game data (Documents\TrackMania\Tracks). Read-only and only on
/// explicit request: `cargo test -p tmf-library -- --ignored`.
/// With `TMF_TRACKS=<folder>` another folder can be checked.
#[cfg(test)]
mod real_data {
    use super::*;
    use crate::scan;

    fn files() -> Vec<FileMeta> {
        let roots = match std::env::var_os("TMF_TRACKS") {
            Some(p) => vec![std::path::PathBuf::from(p)],
            None => crate::default_roots(),
        };
        scan::walk(&roots).files.into_iter().map(|f| f.meta).collect()
    }

    /// `name(00'15''73).Replay.Gbx` -> 1573 (hundredths).
    fn time_from_name(name: &str) -> Option<u32> {
        let end = name.rfind("''")?;
        let digits = name.get(end + 2..end + 4)?;
        let start = name[..end].rfind('(')?;
        let (m, rest) = name[start + 1..end].split_once('\'')?;
        let cs: u32 = digits.parse().ok()?;
        Some(m.parse::<u32>().ok()? * 6000 + rest.parse::<u32>().ok()? * 100 + cs)
    }

    #[test]
    #[ignore = "needs real game data"]
    fn replay_times_match_file_names() {
        let (mut checked, mut bad) = (0, Vec::new());
        for f in files() {
            let Some(want) = time_from_name(f.file_name()) else { continue };
            let Record::Replay(r) = read_record(f.clone()) else { continue };
            checked += 1;
            if r.time_ms.map(|t| t / 10) != Some(want) {
                bad.push(format!("{}: header {:?} ms, name {want} cs", f.path, r.time_ms));
            }
        }
        assert!(checked > 100, "too few replays with a time in the name: {checked}");
        assert!(bad.len() * 100 <= checked, "{} of {checked} differ, e.g. {:?}", bad.len(), &bad[..bad.len().min(5)]);
    }

    /// XML names are URL-encoded in old files and some tool-made files.
    fn name_matches(xml: &str, bin: &str) -> bool {
        xml == bin || url_decode(xml) == bin
    }

    #[test]
    #[ignore = "needs real game data"]
    fn binary_chunks_agree_with_xml() {
        let (mut maps, mut replays, mut name_diff, mut bad) = (0, 0, 0, Vec::new());
        for f in files() {
            let Ok(buf) = read_window(&f) else { continue };
            let Ok(l) = gbx::parse_layout(&buf) else { continue };
            match l.class_id {
                gbx::CLASS_MAP => {
                    let (Some(b), Some(x)) = (map_binary(&l, &buf), xml_chunk(&l, &buf, gbx::CHUNK_MAP_XML)) else { continue };
                    let ident = find_tag(&x, "ident").unwrap();
                    maps += 1;
                    if ident.get("uid") != Some(&b.uid) {
                        bad.push(f.path.clone());
                    }
                    // Tool-made files (randomizer, generator) sometimes have a different
                    // XML than the body name; the binary name wins, such cases are rare.
                    // (Same for the author: in rare files it holds the formatted nickname instead of the login;
                    // so the XML wins for the author.)
                    if !name_matches(ident.get("name").unwrap_or(""), &b.name) || ident.get("author") != Some(&b.author) {
                        name_diff += 1;
                    }
                }
                gbx::CLASS_REPLAY => {
                    let (Some(b), Some(x)) = (replay_binary(&l, &buf), xml_chunk(&l, &buf, gbx::CHUNK_REPLAY_XML)) else { continue };
                    let Some(t) = find_tag(&x, "challenge").or_else(|| find_tag(&x, "map")) else { continue };
                    replays += 1;
                    if t.get("uid") != Some(&b.uid) {
                        bad.push(f.path.clone());
                    }
                }
                _ => {}
            }
        }
        assert!(maps > 100 && replays > 100, "too few compared: {maps} maps, {replays} replays");
        assert!(name_diff * 100 <= maps, "{name_diff} of {maps} names differ between XML and binary chunk");
        assert!(bad.is_empty(), "{} differences, e.g. {:?}", bad.len(), &bad[..bad.len().min(5)]);
    }

    /// Campaign Platform/Stunts headers: Platform gold = 0 respawns survives, Stunts carry the author score.
    #[test]
    #[ignore = "needs real game data"]
    fn campaign_platform_and_stunts_thresholds() {
        let dir = tmf_paths::campaigns_dir().expect("campaigns folder: set TMF_CAMPAIGNS_DIR or TMF_PACKS").join("United");
        let (mut platform, mut stunts) = (0, 0);
        for f in scan::walk(&[std::path::PathBuf::from(dir)]).files.into_iter().map(|f| f.meta) {
            let name = f.file_name().to_string();
            let Record::Map(m) = read_record(f) else { continue };
            eprintln!(
                "{:8} {name:26} bronze={:?} silver={:?} gold={:?} author_ms={:?} author_score={:?}",
                m.map_type.name(), m.bronze_ms, m.silver_ms, m.gold_ms, m.author_ms, m.author_score
            );
            match m.map_type {
                MapType::Platform => {
                    platform += 1;
                    assert_eq!((m.bronze_ms, m.silver_ms, m.gold_ms, m.author_score), (Some(10), Some(3), Some(0), Some(0)), "{name}");
                }
                MapType::Stunts => {
                    stunts += 1;
                    let (b, s, g, a) = (m.bronze_ms.unwrap(), m.silver_ms.unwrap(), m.gold_ms.unwrap(), m.author_score.unwrap());
                    assert!(b < s && s < g && g < a, "{name}");
                }
                _ => {}
            }
        }
        assert_eq!((platform, stunts), (21, 21));
    }

    #[test]
    #[ignore = "needs real game data"]
    fn thumbnails_are_jpegs_and_most_files_read() {
        let lib = crate::Library::open_with(
            &crate::default_roots(),
            &std::env::temp_dir().join(format!("tmf-library-test-{}-real.bin", std::process::id())),
            &crate::OpenOptions { threads: None, no_save: true },
        );
        let total = lib.maps().len() + lib.replays().len() + lib.others().len() + lib.failures().len();
        assert!(total > 1000);
        assert!(lib.failures().len() * 100 <= total, "more than 1 % errors: {}", lib.failures().len());
        for m in lib.maps().iter().filter(|m| m.thumbnail.is_some()).take(200) {
            let jpg = lib.thumbnail(m).unwrap().unwrap();
            assert_eq!(&jpg[jpg.len() - 2..], &[0xFF, 0xD9], "{}", m.file.path);
        }
    }
}
