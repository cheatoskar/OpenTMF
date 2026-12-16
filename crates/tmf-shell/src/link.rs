//! `tmtp://` links as the original understands them.
//!
//! After the scheme, one leading `/` is dropped. Then: `:` -> the rest is a manialink address (the TMX
//! "Play" button gives `tmtp:///:tmx:download:tmnf?token=...`); `#` -> a command; anything else gets `http://`
//! in front and is a ManiaCode file (`tmtp://host/path.xml`).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinRole {
    Player,
    Spectator,
    Referee,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TmtpLink {
    /// `#join=<login>[:<password>]`, `#spectate=`, `#joinasreferee=`: online, not part of this client.
    Join { login: String, password: Option<String>, role: JoinRole },
    AddFavourite(String),
    AddBuddy(String),
    InviteBuddy(String),
    /// `#score=<a>:<b>:<c>:...` (the original's direct score start).
    Score(String),
    Quit,
    /// `tmtp:///:<address>`; `address` is what follows the colon, e.g. `tmx:download:tmnf?token=...`.
    ManiaLink(String),
    /// `tmtp://host/path` -> `http://host/path`, a ManiaCode XML.
    ManiaCodeUrl(String),
}

const SCHEME: &str = "tmtp://";

pub fn is_tmtp(s: &str) -> bool {
    s.get(..SCHEME.len()).is_some_and(|p| p.eq_ignore_ascii_case(SCHEME))
}

/// The addresses (`http://`, `https://`, `tmtp://`) in a text as shared by a browser ("Title\nhttps://...") or copied
/// from a page, in order; quotes, angle brackets and trailing punctuation around them are cut off.
pub fn urls(text: &str) -> Vec<&str> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '<' | '>' | '(' | ')' | '[' | ']'))
        .map(|t| t.trim_end_matches(['.', ',', ';', '!']))
        .filter(|t| {
            let lower = |p: &str| t.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p));
            lower("https://") || lower("http://") || is_tmtp(t)
        })
        .collect()
}

/// Parses a `tmtp://` link. `None` for anything that is not one, or an empty remainder.
pub fn parse(link: &str) -> Option<TmtpLink> {
    let link = link.trim().trim_matches('"');
    if !is_tmtp(link) {
        return None;
    }
    let mut rest = &link[SCHEME.len()..];
    rest = rest.strip_prefix('/').unwrap_or(rest);
    let first = rest.chars().next()?;
    match first {
        ':' => Some(rest[1..].to_string()).filter(|a| !a.is_empty()).map(TmtpLink::ManiaLink),
        '#' => parse_command(rest),
        _ => Some(TmtpLink::ManiaCodeUrl(format!("http://{rest}"))),
    }
}

fn parse_command(rest: &str) -> Option<TmtpLink> {
    let lower = rest.to_ascii_lowercase();
    if lower == "#quit" {
        return Some(TmtpLink::Quit);
    }
    let (name, value) = rest.split_once('=')?;
    let value = value.to_string();
    let join = |role| {
        let (login, password) = match value.split_once(':') {
            Some((l, p)) => (l.to_string(), Some(p.to_string())),
            None => (value.clone(), None),
        };
        Some(TmtpLink::Join { login, password, role })
    };
    match name.to_ascii_lowercase().as_str() {
        "#join" => join(JoinRole::Player),
        "#spectate" => join(JoinRole::Spectator),
        "#joinasreferee" => join(JoinRole::Referee),
        "#addfavourite" => Some(TmtpLink::AddFavourite(value)),
        "#addbuddy" => Some(TmtpLink::AddBuddy(value)),
        "#invitebuddy" => Some(TmtpLink::InviteBuddy(value)),
        "#score" => Some(TmtpLink::Score(value)),
        _ => None,
    }
}

impl TmtpLink {
    /// Whether this client can act on the link without Nadeo's online services.
    pub fn is_online_only(&self) -> bool {
        matches!(
            self,
            TmtpLink::Join { .. } | TmtpLink::AddFavourite(_) | TmtpLink::AddBuddy(_) | TmtpLink::InviteBuddy(_) | TmtpLink::Score(_)
        )
    }
}

/// A TMX "Play" link: `tmx:download:<site>?token=<token>`. `site` is `tmnf`, `tmuf`, ...; the token is opaque
/// (percent-decoded here).
pub fn tmx_token(address: &str) -> Option<(String, String)> {
    let rest = address.strip_prefix("tmx:download:")?;
    let (site, query) = rest.split_once('?')?;
    let token = query.split('&').find_map(|kv| kv.strip_prefix("token="))?;
    Some((site.to_string(), percent_decode(token)))
}

pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = ((b[i + 1] as char).to_digit(16), (b[i + 2] as char).to_digit(16)) {
                out.push((h * 16 + l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        assert_eq!(
            parse("tmtp://#join=myserver:pw"),
            Some(TmtpLink::Join { login: "myserver".into(), password: Some("pw".into()), role: JoinRole::Player })
        );
        assert_eq!(
            parse("TMTP://#spectate=srv"),
            Some(TmtpLink::Join { login: "srv".into(), password: None, role: JoinRole::Spectator })
        );
        assert!(matches!(parse("tmtp://#joinasreferee=a:b"), Some(TmtpLink::Join { role: JoinRole::Referee, .. })));
        assert_eq!(parse("tmtp://#addfavourite=srv"), Some(TmtpLink::AddFavourite("srv".into())));
        assert_eq!(parse("tmtp://#quit"), Some(TmtpLink::Quit));
        assert_eq!(parse("tmtp://#bogus=1"), None);
        assert!(parse("tmtp://#join=x").unwrap().is_online_only());
    }

    #[test]
    fn address_forms() {
        let l = parse("tmtp:///:tmx:download:tmnf?token=73qR%2bWX%3d%3d").unwrap();
        let TmtpLink::ManiaLink(a) = l else { panic!() };
        assert_eq!(a, "tmx:download:tmnf?token=73qR%2bWX%3d%3d");
        assert_eq!(tmx_token(&a), Some(("tmnf".into(), "73qR+WX==".into())));
        assert_eq!(parse("tmtp://example.org/a/code.xml"), Some(TmtpLink::ManiaCodeUrl("http://example.org/a/code.xml".into())));
        assert_eq!(parse("tmtp:///"), None);
        assert_eq!(parse("tmtp:///:"), None);
        assert_eq!(parse("http://x"), None);
        assert_eq!(parse("\"tmtp://#quit\""), Some(TmtpLink::Quit));
    }

    #[test]
    fn urls_in_shared_text() {
        assert_eq!(urls("https://tmnf.exchange/trackshow/5"), ["https://tmnf.exchange/trackshow/5"]);
        assert_eq!(
            urls("Karj Short 160 | TMNF\nhttps://tmnf.exchange/trackshow/13809065\n"),
            ["https://tmnf.exchange/trackshow/13809065"]
        );
        assert_eq!(urls("see (HTTP://a.b/c?x=1&y=2), and <tmtp:///:tmx:download:tmnf?token=a%2B>."), ["HTTP://a.b/c?x=1&y=2", "tmtp:///:tmx:download:tmnf?token=a%2B"]);
        assert!(urls("13809065 ftp://x file:///y").is_empty());
    }

    #[test]
    fn percent_decoding_edges() {
        assert_eq!(percent_decode("a%2Fb%zz%"), "a/b%zz%");
        assert_eq!(percent_decode("x+y"), "x y");
    }
}
