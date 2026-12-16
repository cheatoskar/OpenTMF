//! Text helpers: strip TM format codes and a tiny XML attribute reader.

use std::borrow::Cow;

/// Strips TrackMania format codes (`$w`, `$o`, `$fff`, `$l[url]`, `$$` -> `$` ...).
pub fn strip_format_codes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        match it.peek().copied() {
            None => {}
            Some('$') => {
                it.next();
                out.push('$');
            }
            Some(n) if n.is_ascii_hexdigit() => {
                // color: up to three hex digits
                for _ in 0..3 {
                    if it.peek().is_some_and(|d| d.is_ascii_hexdigit()) {
                        it.next();
                    } else {
                        break;
                    }
                }
            }
            Some('l' | 'L' | 'h' | 'H' | 'p' | 'P') => {
                it.next();
                if it.peek() == Some(&'[') {
                    for d in it.by_ref() {
                        if d == ']' {
                            break;
                        }
                    }
                }
            }
            Some(_) => {
                it.next(); // $w $n $o $i $t $s $g $z $< $> ...
            }
        }
    }
    out.trim().to_string()
}

/// URL decoding as in old header XMLs: `+` is a space, `%XX` a byte.
pub fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit() => {
                out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
                i += 2;
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A found XML tag with attributes.
pub struct Tag<'a> {
    attrs: Vec<(&'a str, Cow<'a, str>)>,
}

impl<'a> Tag<'a> {
    pub fn get(&self, key: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_ref())
    }

    pub fn get_u32(&self, key: &str) -> Option<u32> {
        self.get(key)?.trim().parse().ok()
    }
}

/// Finds the first tag with this name (`<ident uid="..." />`) and reads its attributes.
pub fn find_tag<'a>(xml: &'a str, name: &str) -> Option<Tag<'a>> {
    let bytes = xml.as_bytes();
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find('<') {
        let start = pos + rel + 1;
        let rest = &xml[start..];
        let name_end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        if &rest[..name_end] == name {
            return Some(parse_attrs(xml, start + name_end));
        }
        pos = start;
        if pos >= bytes.len() {
            break;
        }
    }
    None
}

fn parse_attrs(xml: &str, mut i: usize) -> Tag<'_> {
    let b = xml.as_bytes();
    let mut attrs = Vec::new();
    loop {
        while i < b.len() && (b[i] as char).is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] == b'>' || b[i] == b'/' || b[i] == b'?' {
            break;
        }
        let ks = i;
        while i < b.len() && b[i] != b'=' && !(b[i] as char).is_ascii_whitespace() && b[i] != b'>' && b[i] != b'/' {
            i += 1;
        }
        let key = &xml[ks..i];
        while i < b.len() && (b[i] as char).is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || b[i] != b'=' {
            continue; // attribute without a value: skip
        }
        i += 1;
        while i < b.len() && (b[i] as char).is_ascii_whitespace() {
            i += 1;
        }
        if i >= b.len() || (b[i] != b'"' && b[i] != b'\'') {
            break;
        }
        let q = b[i];
        i += 1;
        let vs = i;
        while i < b.len() && b[i] != q {
            i += 1;
        }
        if i >= b.len() {
            break; // value not terminated
        }
        attrs.push((key, unescape(&xml[vs..i])));
        i += 1;
    }
    Tag { attrs }
}

/// Resolves `&amp; &lt; &gt; &quot; &apos; &#N; &#xN;`.
pub fn unescape(s: &str) -> Cow<'_, str> {
    if !s.contains('&') {
        return Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        rest = &rest[p..];
        let Some(semi) = rest.find(';').filter(|&e| e <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let ent = &rest[1..semi];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_codes() {
        assert_eq!(strip_format_codes("$w$f9fS$ff0we$f9fe$ff0t"), "Sweet");
        assert_eq!(strip_format_codes("$o$6fflolsport $fffS277"), "lolsport S277");
        assert_eq!(strip_format_codes("Preis: 5$$"), "Preis: 5$");
        assert_eq!(strip_format_codes("$l[http://x.de]Link$l"), "Link");
        assert_eq!(strip_format_codes("$i$s  Kursiv  $z"), "Kursiv");
        assert_eq!(strip_format_codes("Ende$"), "Ende");
        assert_eq!(strip_format_codes("$<$f00Rot$>Normal"), "RotNormal");
        assert_eq!(strip_format_codes("$f"), "");
        assert_eq!(strip_format_codes("Gr\u{fc}n \u{3042}"), "Gr\u{fc}n \u{3042}");
    }

    #[test]
    fn url_decoding() {
        assert_eq!(url_decode("Bonus+A-0"), "Bonus A-0");
        assert_eq!(url_decode("a%20b%C3%A4%24"), "a b\u{e4}$");
        assert_eq!(url_decode("100%"), "100%");
        assert_eq!(url_decode("%zz%4"), "%zz%4");
        assert_eq!(url_decode("x%41"), "xA"); // hex at the end
    }

    #[test]
    fn xml_attrs() {
        let xml = r#"<header type="challenge"><ident uid="AB_c" name="a &quot;b&quot; &amp; &#233;" author='me'/><desc envir="Stadium" nblaps="0" /></header>"#;
        let t = find_tag(xml, "ident").unwrap();
        assert_eq!(t.get("uid"), Some("AB_c"));
        assert_eq!(t.get("name"), Some("a \"b\" & \u{e9}"));
        assert_eq!(t.get("author"), Some("me"));
        let d = find_tag(xml, "desc").unwrap();
        assert_eq!(d.get("envir"), Some("Stadium"));
        assert_eq!(d.get_u32("nblaps"), Some(0));
        assert!(find_tag(xml, "times").is_none());
        // partial name must not match
        assert!(find_tag(xml, "ide").is_none());
    }

    #[test]
    fn xml_name_with_gt_inside_quotes() {
        let xml = r#"<ident name="a>b" uid="X"/>"#;
        let t = find_tag(xml, "ident").unwrap();
        assert_eq!(t.get("name"), Some("a>b"));
        assert_eq!(t.get("uid"), Some("X"));
    }

    #[test]
    fn xml_broken_input_does_not_panic() {
        for s in ["", "<", "<ident", "<ident uid=", "<ident uid=\"abc", "<ident =\"x\"/>", "&&&;", "<a b='1' c>"] {
            let _ = find_tag(s, "ident");
            let _ = unescape(s);
        }
        assert_eq!(unescape("x &bogus; &#xZZ; y").as_ref(), "x &bogus; &#xZZ; y");
    }
}
