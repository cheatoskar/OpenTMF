//! Parser for TrackMania format codes in names (`$f00Red$z`, `$o`, `$i`, `$w`, `$n`, `$s`, `$$` ...).
//!
//! Assumptions (not checked against the game, but documented):
//! - `$rgb` with three hex digits; with one or two digits before a non-hex character the missing digits are padded with 0.
//! - `$o`, `$i`, `$s`, `$t` toggle; `$w`, `$n` set wide/narrow, `$m` normal; `$g` resets only the colour, `$z` everything.
//! - `$<` ... `$>` forms a group: the format before it is restored afterwards.
//! - `$l[url]`, `$h[...]`, `$p[...]` (links): the part in square brackets is dropped, the text stays.
//! - An unknown `$x` is dropped together with its character, as is a lone `$` at the end; `$$` yields `$`.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    /// `None` = default colour.
    pub color: Option<[u8; 3]>,
    pub bold: bool,
    pub italic: bool,
    pub shadow: bool,
    pub wide: bool,
    pub narrow: bool,
    pub upper: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Style {
    color: Option<[u8; 3]>,
    bold: bool,
    italic: bool,
    shadow: bool,
    wide: bool,
    narrow: bool,
    upper: bool,
}

fn hex(c: char) -> Option<u8> {
    c.to_digit(16).map(|d| d as u8)
}

pub fn parse(input: &str) -> Vec<Span> {
    let chars: Vec<char> = input.chars().collect();
    let mut spans: Vec<Span> = Vec::new();
    let mut style = Style::default();
    let mut stack: Vec<Style> = Vec::new();
    let mut buf = String::new();
    let flush = |buf: &mut String, style: &Style, spans: &mut Vec<Span>| {
        if buf.is_empty() {
            return;
        }
        let text = if style.upper { buf.to_uppercase() } else { std::mem::take(buf) };
        buf.clear();
        // Merge identical formats.
        if let Some(last) = spans.last_mut()
            && last.color == style.color
                && last.bold == style.bold
                && last.italic == style.italic
                && last.shadow == style.shadow
                && last.wide == style.wide
                && last.narrow == style.narrow
                && last.upper == style.upper
            {
                last.text.push_str(&text);
                return;
            }
        spans.push(Span {
            text,
            color: style.color,
            bold: style.bold,
            italic: style.italic,
            shadow: style.shadow,
            wide: style.wide,
            narrow: style.narrow,
            upper: style.upper,
        });
    };

    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c != '$' {
            buf.push(c);
            i += 1;
            continue;
        }
        i += 1;
        let Some(&code) = chars.get(i) else { break };
        if code == '$' {
            buf.push('$');
            i += 1;
            continue;
        }
        // The format changes from here: close the text so far with the old format.
        flush(&mut buf, &style, &mut spans);
        if let Some(first) = hex(code) {
            let mut d = [first, 0, 0];
            let mut n = 1;
            while n < 3 {
                match chars.get(i + n).copied().and_then(hex) {
                    Some(v) => {
                        d[n] = v;
                        n += 1;
                    }
                    None => break,
                }
            }
            style.color = Some([d[0] * 17, d[1] * 17, d[2] * 17]);
            i += n;
            continue;
        }
        i += 1;
        match code.to_ascii_lowercase() {
            'o' => style.bold = !style.bold,
            'i' => style.italic = !style.italic,
            's' => style.shadow = !style.shadow,
            't' => style.upper = !style.upper,
            'w' => {
                style.wide = true;
                style.narrow = false;
            }
            'n' => {
                style.narrow = true;
                style.wide = false;
            }
            'm' => {
                style.wide = false;
                style.narrow = false;
            }
            'g' => style.color = None,
            'z' => style = Style::default(),
            '<' => stack.push(style),
            '>' => {
                if let Some(s) = stack.pop() {
                    style = s;
                }
            }
            'l' | 'h' | 'p'
                if chars.get(i) == Some(&'[') => {
                    // Skip the link target.
                    match chars[i..].iter().position(|&c| c == ']') {
                        Some(p) => i += p + 1,
                        None => i = chars.len(),
                    }
                }
            _ => {}
        }
    }
    flush(&mut buf, &style, &mut spans);
    spans
}

/// Text without format codes (for search, sorting, titles).
pub fn strip(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for s in parse_plain(input) {
        out.push_str(&s);
    }
    out
}

/// Like `parse`, but text only (the `$t` case change is not applied).
fn parse_plain(input: &str) -> Vec<String> {
    parse(input).into_iter().map(|s| s.text).collect()
}

/// Brightens dark colour codes for dark surfaces (`$000` would otherwise be unreadable).
pub fn readable(c: [u8; 3]) -> [u8; 3] {
    let lum = 0.2126 * f32::from(c[0]) + 0.7152 * f32::from(c[1]) + 0.0722 * f32::from(c[2]);
    if lum >= 50.0 {
        return c;
    }
    let t = ((50.0 - lum) / 50.0).clamp(0.0, 1.0) * 0.75 + 0.15;
    let m = |v: u8| (f32::from(v) + (255.0 - f32::from(v)) * t).round() as u8;
    [m(c[0]), m(c[1]), m(c[2])]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(text: &str, color: Option<[u8; 3]>) -> Span {
        Span { text: text.into(), color, bold: false, italic: false, shadow: false, wide: false, narrow: false, upper: false }
    }

    #[test]
    fn strips_plain_codes() {
        assert_eq!(strip("$f00Rot$z und $0f0Gruen"), "Rot und Gruen");
        assert_eq!(strip("$o$iFett$zNormal"), "FettNormal");
        assert_eq!(strip("$w$nA$s$zB"), "AB");
        assert_eq!(strip("Kosten: 5$$"), "Kosten: 5$");
        assert_eq!(strip("$$f00"), "$f00");
        assert_eq!(strip("ohne Code"), "ohne Code");
        assert_eq!(strip(""), "");
    }

    #[test]
    fn colors_are_expanded() {
        let s = parse("$f00Rot$z!");
        assert_eq!(s, vec![span("Rot", Some([255, 0, 0])), span("!", None)]);
        let s = parse("$09fX");
        assert_eq!(s[0].color, Some([0, 153, 255]));
    }

    #[test]
    fn partial_color_pads_with_zero_and_g_resets_color() {
        // Two digits before a non-hex character
        assert_eq!(parse("$f0xText")[0].color, Some([255, 0, 0]));
        let s = parse("$f00A$gB");
        assert_eq!(s, vec![span("A", Some([255, 0, 0])), span("B", None)]);
    }

    #[test]
    fn toggles_and_reset() {
        let s = parse("$oA$oB$iC$zD");
        assert!(s[0].bold && !s[0].italic);
        assert!(!s[1].bold);
        assert!(s[2].italic);
        assert_eq!(s[3], span("D", None));
        let s = parse("$wA$nB$mC");
        assert!(s[0].wide && s[1].narrow && !s[2].wide && !s[2].narrow);
    }

    #[test]
    fn groups_restore_format() {
        let s = parse("$f00A$<$0f0B$>C");
        assert_eq!(s[0].color, Some([255, 0, 0]));
        assert_eq!(s[1].color, Some([0, 255, 0]));
        assert_eq!(s[2].color, Some([255, 0, 0]));
    }

    #[test]
    fn links_drop_their_target() {
        assert_eq!(strip("$l[http://x.y]Klick$l hier"), "Klick hier");
        assert_eq!(strip("$hText"), "Text");
    }

    #[test]
    fn unknown_and_trailing_dollar_are_dropped() {
        assert_eq!(strip("A$xB"), "AB");
        assert_eq!(strip("Ende$"), "Ende");
    }

    #[test]
    fn uppercase_toggle() {
        assert_eq!(strip("$tabc$tdef"), "ABCdef");
    }

    #[test]
    fn readable_lightens_dark_colors_only() {
        assert_eq!(readable([255, 255, 255]), [255, 255, 255]);
        let d = readable([0, 0, 0]);
        assert!(d[0] > 100);
        assert_eq!(readable([255, 0, 0]), [255, 0, 0]);
        let b = readable([0, 0, 255]);
        assert!(b[0] > 40 && b[2] == 255);
    }
}
