//! Format codes in player names (`$09fBlue$o bold$z`, `$$`) for entries the menu draws from runtime text.
//!
//! The same rules as `tmf_ui::colorcode` (tmf-menu does not depend on tmf-ui): `$rgb` takes up to three hex
//! digits (missing ones are zero), `$g` returns to the style's colour, `$z` to the style's everything, `$o`
//! (bold), `$i` (italic) and `$s` (shadow) toggle, `$<` / `$>` bracket a group, `$$` is a literal `$`,
//! `$l`/`$h`/`$p` skip a following `[...]` target, any other `$x` (`$w`, `$n`, `$m`, `$t`) is dropped: the menu
//! keeps the style's letter width and case.

/// Look of one character of a coded text; the default is the style's own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mark {
    pub color: Option<[u8; 3]>,
    pub bold: bool,
    pub italic: bool,
    pub shadow: bool,
}

/// `text` without codes and the mark of each remaining character.
pub fn parse(input: &str) -> (String, Vec<Mark>) {
    let chars: Vec<char> = input.chars().filter(|c| *c != '\u{feff}').collect();
    let (mut text, mut marks) = (String::new(), Vec::new());
    let (mut cur, mut stack) = (Mark::default(), Vec::<Mark>::new());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        if c != '$' {
            text.push(c);
            marks.push(cur);
            continue;
        }
        let Some(&code) = chars.get(i) else { break };
        i += 1;
        // A code ends with its line: whoever writes one line of several cannot reach the next.
        if code == '\n' {
            i -= 1;
        } else if code == '$' {
            text.push('$');
            marks.push(cur);
        } else if let Some(first) = code.to_digit(16) {
            let mut d = [first as u8, 0, 0];
            let mut n = 1;
            while n < 3 {
                match chars.get(i).and_then(|c| c.to_digit(16)) {
                    Some(v) => {
                        d[n] = v as u8;
                        n += 1;
                        i += 1;
                    }
                    None => break,
                }
            }
            cur.color = Some([d[0] * 17, d[1] * 17, d[2] * 17]);
        } else {
            match code.to_ascii_lowercase() {
                'g' => cur.color = None,
                'z' => cur = Mark::default(),
                'o' => cur.bold = !cur.bold,
                'i' => cur.italic = !cur.italic,
                's' => cur.shadow = !cur.shadow,
                '<' => stack.push(cur),
                '>' => {
                    if let Some(m) = stack.pop() {
                        cur = m;
                    }
                }
                'l' | 'h' | 'p' if chars.get(i) == Some(&'[') => match chars[i..].iter().position(|&c| c == ']' || c == '\n') {
                    Some(p) => i += p + usize::from(chars[i + p] == ']'),
                    None => i = chars.len(),
                },
                _ => {}
            }
        }
    }
    (text, marks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color(m: &[Mark]) -> Vec<Option<[u8; 3]>> {
        m.iter().map(|m| m.color).collect()
    }

    #[test]
    fn colours_follow_the_codes() {
        let (t, m) = parse("$09fK$fff7$z0");
        assert_eq!(t, "K70");
        assert_eq!(color(&m), vec![Some([0, 153, 255]), Some([255, 255, 255]), None]);
    }

    #[test]
    fn codes_end_with_their_line() {
        assert_eq!(parse("a$\nb").0, "a\nb");
        assert_eq!(parse("a$l[x\nb]").0, "a\nb]");
    }

    #[test]
    fn dollar_pairs_and_groups() {
        assert_eq!(parse("5$$").0, "5$");
        let (t, m) = parse("a$f00b$<$0f0c$>d$gx");
        assert_eq!(t, "abcdx");
        assert_eq!(color(&m), vec![None, Some([255, 0, 0]), Some([0, 255, 0]), Some([255, 0, 0]), None]);
    }

    #[test]
    fn format_codes_toggle_and_reset() {
        let (t, m) = parse("$o$iA$zB$sC$s$wD");
        assert_eq!(t, "ABCD");
        assert_eq!((m[0].bold, m[0].italic, m[1].bold, m[2].shadow, m[3].shadow), (true, true, false, true, false));
    }

    #[test]
    fn links_byte_order_marks_and_unknown_codes_leave_only_text() {
        assert_eq!(parse("$l[http://x]Link$l").0, "Link");
        assert_eq!(parse("\u{feff}Name").0, "Name");
        assert_eq!(parse("a$qb$").0, "ab");
        assert_eq!(parse("ohne").1, vec![Mark::default(); 4]);
    }
}
