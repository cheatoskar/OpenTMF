//! Rules a challenge (track) carries in its GBX header: mode, laps, medal targets.

use crate::medal::MedalTargets;

/// Header XML chunk of `CGameCtnChallenge` (legacy class 0x24003000 maps to the same chunk).
const CHUNK_CHALLENGE_XML: u32 = 0x0304_3005;
const CHUNK_CHALLENGE_THUMBNAIL: u32 = 0x0304_3007;
const LEGACY_CHALLENGE_CLASS: u32 = 0x2400_3000;
const CHALLENGE_CLASS: u32 = 0x0304_3000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GameMode {
    Race,
    Platform,
    Stunts,
    /// Driven like Race; the block inventory belongs to the editor.
    Puzzle,
}

impl GameMode {
    /// `type` attribute of `<desc>` in the challenge header.
    pub fn from_header_name(name: &str) -> Option<GameMode> {
        match name.trim().to_ascii_lowercase().as_str() {
            "race" => Some(GameMode::Race),
            "platform" => Some(GameMode::Platform),
            "stunts" | "stunt" => Some(GameMode::Stunts),
            "puzzle" => Some(GameMode::Puzzle),
            _ => None,
        }
    }

    pub fn header_name(self) -> &'static str {
        match self {
            GameMode::Race => "Race",
            GameMode::Platform => "Platform",
            GameMode::Stunts => "Stunts",
            GameMode::Puzzle => "Puzzle",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RulesError {
    NotGbx,
    NotAChallenge(u32),
    Truncated,
    NoHeaderXml,
    /// `<desc type=...>` missing or not one of the four modes.
    UnknownMode(String),
}

impl std::fmt::Display for RulesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RulesError::NotGbx => f.write_str("not a binary GBX file"),
            RulesError::NotAChallenge(c) => write!(f, "class {c:08x} is not a challenge"),
            RulesError::Truncated => f.write_str("GBX header truncated"),
            RulesError::NoHeaderXml => f.write_str("challenge has no header XML"),
            RulesError::UnknownMode(m) => write!(f, "unknown game mode {m:?}"),
        }
    }
}
impl std::error::Error for RulesError {}

/// Everything the mode rules need from a challenge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChallengeRules {
    pub mode: GameMode,
    /// `nblaps` of the header: 0 on tracks without a start/finish block.
    pub header_laps: u32,
    pub medals: MedalTargets,
    /// Stunts time limit (time limit of the challenge parameters, body only). Filled by
    /// `from_challenge_gbx` for Stunts when the whole file is given; `None` otherwise (header-only bytes,
    /// other modes: Race tracks carry the editor default 60 s there, which means nothing).
    pub time_limit_ms: Option<u32>,
}

impl ChallengeRules {
    /// Laps a run must complete; 1 for tracks without laps.
    pub fn laps(&self) -> u32 {
        self.header_laps.max(1)
    }

    pub fn is_multilap(&self) -> bool {
        self.header_laps > 1
    }

    /// From the header XML (`<header type="challenge">…<desc type nblaps/><times …/>`).
    pub fn from_header_xml(xml: &str) -> Result<ChallengeRules, RulesError> {
        let desc = find_tag(xml, "desc");
        let mode_name = desc.and_then(|t| attr(t, "type")).unwrap_or("");
        let mode = GameMode::from_header_name(mode_name).ok_or_else(|| RulesError::UnknownMode(mode_name.into()))?;
        let header_laps = desc.and_then(|t| attr_u32(t, "nblaps")).unwrap_or(0);
        let times = find_tag(xml, "times");
        let get = |key: &str| times.and_then(|t| attr_u32(t, key));
        let medals = MedalTargets::from_header(
            mode,
            [get("bronze"), get("silver"), get("gold")],
            get("authortime"),
            get("authorscore"),
        );
        Ok(ChallengeRules { mode, header_laps, medals, time_limit_ms: None })
    }

    /// From the bytes of a `.Challenge.Gbx`. The header gives everything but the Stunts time limit, which
    /// needs the whole file (LZO body); with header-only bytes `time_limit_ms` stays `None`.
    pub fn from_challenge_gbx(bytes: &[u8]) -> Result<ChallengeRules, RulesError> {
        let mut rules = Self::from_header_xml(&challenge_header_xml(bytes)?)?;
        if rules.mode == GameMode::Stunts {
            // A parameter block whose author score differs from the header's is not this track's.
            rules.time_limit_ms = tmf_gbx::challenge_parameters(bytes)
                .ok()
                .flatten()
                .filter(|p| Some(p.author_score) == rules.medals.author)
                .map(|p| p.time_limit_ms);
        }
        Ok(rules)
    }
}

/// Challenge UID (`<ident uid=…>`) of the header XML; the key for records.
pub fn header_uid(xml: &str) -> Option<String> {
    find_tag(xml, "ident").and_then(|t| attr(t, "uid")).map(str::to_owned)
}

/// Track name (`<ident name=…>`) of the header XML, with format codes.
pub fn header_name(xml: &str) -> Option<String> {
    find_tag(xml, "ident").and_then(|t| attr(t, "name")).map(unescape)
}

/// Environment (`<desc envir=…>`) as the header names it: "Stadium", "Speed", "Alpine", ...
pub fn header_environment(xml: &str) -> Option<String> {
    find_tag(xml, "desc").and_then(|t| attr(t, "envir")).map(unescape)
}

/// The five names and the numbers of XML, each resolved once; anything else stays as it is.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p + 1..];
        let code = rest.bytes().take(9).position(|b| b == b';').map(|e| &rest[..e]);
        let c = code.and_then(|e| match e {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => {
                let n = e.strip_prefix('#')?;
                n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32)
            }
        });
        out.push(c.unwrap_or('&'));
        rest = c.map_or(rest, |_| &rest[code.map_or(0, str::len) + 1..]);
    }
    out + rest
}

/// Header XML of a binary GBX challenge, version 6.
pub fn challenge_header_xml(bytes: &[u8]) -> Result<String, RulesError> {
    let data = header_chunk(bytes, CHUNK_CHALLENGE_XML)?.ok_or(RulesError::NoHeaderXml)?;
    let mut c = Reader { b: data, pos: 0 };
    let len = c.u32()? as usize;
    Ok(String::from_utf8_lossy(c.take(len)?).into_owned())
}

/// The JPEG picture in the header of a binary GBX challenge. It is stored upside down. Only its first bytes are checked.
pub fn challenge_picture(bytes: &[u8]) -> Option<&[u8]> {
    let mut c = Reader { b: header_chunk(bytes, CHUNK_CHALLENGE_THUMBNAIL).ok()??, pos: 0 };
    if c.u32().ok()? == 0 {
        return None;
    }
    let len = c.u32().ok()? as usize;
    (c.take(15).ok()? == b"<Thumbnail.jpg>").then_some(())?;
    c.take(len).ok().filter(|j| j.starts_with(&[0xFF, 0xD8, 0xFF]))
}

fn header_chunk(bytes: &[u8], wanted: u32) -> Result<Option<&[u8]>, RulesError> {
    let mut r = Reader { b: bytes, pos: 0 };
    if r.take(3)? != b"GBX" {
        return Err(RulesError::NotGbx);
    }
    let version = r.u16()?;
    if version != 6 {
        return Err(RulesError::NotGbx);
    }
    if r.take(4)?[0] != b'B' {
        return Err(RulesError::NotGbx);
    }
    let class = r.u32()?;
    if class != CHALLENGE_CLASS && class != LEGACY_CHALLENGE_CLASS {
        return Err(RulesError::NotAChallenge(class));
    }
    let _user_data_len = r.u32()?;
    let count = r.u32()? as usize;
    if count > 64 {
        return Err(RulesError::Truncated);
    }
    let mut table = Vec::with_capacity(count);
    for _ in 0..count {
        let id = r.u32()?;
        let size = (r.u32()? & 0x7FFF_FFFF) as usize;
        table.push((id, size));
    }
    for (id, size) in table {
        let data = r.take(size)?;
        if normalize_chunk(id) == wanted {
            return Ok(Some(data));
        }
    }
    Ok(None)
}

fn normalize_chunk(id: u32) -> u32 {
    if id & 0xFFFF_F000 == LEGACY_CHALLENGE_CLASS { CHALLENGE_CLASS | (id & 0xFFF) } else { id }
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], RulesError> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.b.len()).ok_or(RulesError::Truncated)?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u16(&mut self) -> Result<u16, RulesError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, RulesError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
}

/// Attribute text of the first `<name …>` element (up to its `>`).
pub(crate) fn find_tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = xml[from..].find('<') {
        let start = from + i + 1;
        let rest = &xml[start..];
        if rest.starts_with(name) && rest[name.len()..].starts_with([' ', '/', '>', '\t', '\n', '\r']) {
            let end = rest.find('>')?;
            return Some(&rest[name.len()..end]);
        }
        from = start;
    }
    None
}

pub(crate) fn attr<'a>(tag: &'a str, key: &str) -> Option<&'a str> {
    let mut rest = tag;
    loop {
        let eq = rest.find('=')?;
        let name = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next().filter(|c| *c == '"' || *c == '\'')?;
        let close = after[1..].find(quote)?;
        if name == key {
            return Some(&after[1..1 + close]);
        }
        rest = &after[close + 2..];
    }
}

/// Numeric attribute; `-1` (unset in templates) and non-numbers give `None`.
pub(crate) fn attr_u32(tag: &str, key: &str) -> Option<u32> {
    attr(tag, key).and_then(|v| v.trim().parse::<u32>().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::medal::Medal;
    use crate::score::Score;

    const STUNTS: &str = r#"<header type="challenge" version="TMc.6" exever="2.11.3"><ident uid="7Owvy" name="StuntA1" author="Nadeo"/><desc envir="Stadium" mood="Sunrise" type="Stunts" nblaps="0" price="1141" /><times bronze="80" silver="140" gold="200" authortime="17160" authorscore="235"/><deps></deps></header>"#;
    const PLATFORM: &str = r#"<header type="challenge"><desc envir="Stadium" type="Platform" nblaps="0" /><times bronze="10" silver="3" gold="0" authortime="23330" authorscore="0"/></header>"#;
    const LAPS: &str = r#"<header type="challenge"><desc envir="Stadium" type="Race" nblaps="3" /><times bronze="106810" silver="84770" gold="74280" authortime="70530" authorscore="12"/></header>"#;

    #[test]
    fn names_are_read_as_they_were_written() {
        let named = |n: &str| header_name(&format!(r#"<header type="challenge"><ident uid="U" name="{n}" author="a"/></header>"#)).unwrap();
        assert_eq!(named("A &amp; B"), "A & B");
        assert_eq!(named("&lt;b&gt; &quot;x&quot; &apos;y&apos; &#233;&#xE9;"), "<b> \"x\" 'y' éé");
        assert_eq!(named("&amp;lt;"), "&lt;", "resolved once");
        assert_eq!(named("a & b; &nope; &#xFFFFFFFF; é&"), "a & b; &nope; &#xFFFFFFFF; é&");
        assert_eq!(header_environment(STUNTS).as_deref(), Some("Stadium"));
    }

    #[test]
    fn parses_modes_and_laps() {
        let s = ChallengeRules::from_header_xml(STUNTS).unwrap();
        assert_eq!((s.mode, s.laps()), (GameMode::Stunts, 1));
        assert_eq!(s.medals.author, Some(235));
        let p = ChallengeRules::from_header_xml(PLATFORM).unwrap();
        assert_eq!(p.mode, GameMode::Platform);
        assert_eq!(p.medals.gold, Some(0));
        let l = ChallengeRules::from_header_xml(LAPS).unwrap();
        assert_eq!((l.mode, l.laps(), l.is_multilap()), (GameMode::Race, 3, true));
        assert_eq!(l.medals.author, Some(70530));
        assert_eq!(
            l.medals.medal(&Score::Time { time_ms: 70530 }),
            Medal::Author,
            "Race uses the author time, not authorscore"
        );
    }

    #[test]
    fn raw_zero_thresholds_follow_the_mode() {
        let raw = |mode, th: [Option<u32>; 3]| MedalTargets::from_header(mode, th, Some(0), Some(0));
        let zeros = [Some(0), Some(0), Some(0)];
        let race = raw(GameMode::Race, zeros);
        assert_eq!((race.bronze, race.silver, race.gold, race.author), (None, None, None, None));
        let platform = raw(GameMode::Platform, [Some(10), Some(3), Some(0)]);
        assert_eq!((platform.gold, platform.author), (Some(0), Some(0)));
        let stunts = raw(GameMode::Stunts, zeros);
        assert_eq!((stunts.bronze, stunts.author), (None, None));
    }

    #[test]
    fn uid_comes_from_the_ident_tag() {
        assert_eq!(header_uid(STUNTS).as_deref(), Some("7Owvy"));
        assert_eq!(header_uid(PLATFORM), None);
    }

    #[test]
    fn unknown_mode_is_an_error() {
        let xml = r#"<header><desc type="Crazy"/></header>"#;
        assert_eq!(ChallengeRules::from_header_xml(xml), Err(RulesError::UnknownMode("Crazy".into())));
    }

    #[test]
    fn tag_lookup_does_not_match_prefixes() {
        let xml = r#"<descx type="Race"/><desc type="Platform"/>"#;
        assert_eq!(find_tag(xml, "desc").and_then(|t| attr(t, "type")), Some("Platform"));
        assert_eq!(attr_u32(r#" a="-1" b='7'"#, "a"), None);
        assert_eq!(attr_u32(r#" a="-1" b='7'"#, "b"), Some(7));
    }

    fn gbx_with_xml(class: u32, chunk: u32, xml: &str) -> Vec<u8> {
        let mut data = (xml.len() as u32).to_le_bytes().to_vec();
        data.extend_from_slice(xml.as_bytes());
        gbx_with(class, chunk, &data)
    }

    fn gbx_with(class: u32, chunk: u32, data: &[u8]) -> Vec<u8> {
        let mut v = b"GBX".to_vec();
        v.extend_from_slice(&6u16.to_le_bytes());
        v.extend_from_slice(b"BUCR");
        v.extend_from_slice(&class.to_le_bytes());
        v.extend_from_slice(&((data.len() + 12) as u32).to_le_bytes());
        v.extend_from_slice(&1u32.to_le_bytes());
        v.extend_from_slice(&chunk.to_le_bytes());
        v.extend_from_slice(&((data.len() as u32) | 0x8000_0000).to_le_bytes());
        v.extend_from_slice(data);
        v
    }

    #[test]
    fn reads_the_picture_of_the_header() {
        let chunk = |version: u32, len: u32, jpeg: &[u8]| [&version.to_le_bytes(), &len.to_le_bytes(), &b"<Thumbnail.jpg>"[..], jpeg, b"</Thumbnail.jpg>"].concat();
        let file = |data: &[u8]| gbx_with(0x0304_3000, 0x0304_3007, data);
        let jpeg = [0xFF, 0xD8, 0xFF, 1, 2];
        assert_eq!(challenge_picture(&file(&chunk(1, 5, &jpeg))), Some(&jpeg[..]));
        for bad in [chunk(0, 5, &jpeg), chunk(1, 5000, &jpeg), chunk(1, 5, b"<html"), vec![1, 0, 0]] {
            assert_eq!(challenge_picture(&file(&bad)), None);
        }
        assert_eq!(challenge_picture(&gbx_with_xml(0x0304_3000, 0x0304_3005, LAPS)), None);
        assert_eq!(challenge_picture(b"GBX"), None);
    }

    #[test]
    fn reads_header_xml_from_gbx() {
        let f = gbx_with_xml(0x0304_3000, 0x0304_3005, PLATFORM);
        assert_eq!(ChallengeRules::from_challenge_gbx(&f).unwrap().mode, GameMode::Platform);
        let legacy = gbx_with_xml(0x2400_3000, 0x2400_3005, LAPS);
        assert_eq!(ChallengeRules::from_challenge_gbx(&legacy).unwrap().header_laps, 3);
        assert_eq!(
            ChallengeRules::from_challenge_gbx(&gbx_with_xml(0x0309_3000, 0x0309_3001, LAPS)),
            Err(RulesError::NotAChallenge(0x0309_3000))
        );
        assert_eq!(ChallengeRules::from_challenge_gbx(&f[..f.len() - 3]), Err(RulesError::Truncated));
    }
}
