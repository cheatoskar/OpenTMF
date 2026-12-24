//! Names come from strangers and end up in logs and on screen.

pub const MAX_NAME_CHARS: usize = 24;
/// On the wire.
pub const MAX_NAME_BYTES: usize = 96;

/// Letters and digits of any script, spaces and ASCII punctuation: no control, direction or invisible characters.
fn allowed(c: char) -> bool {
    // Letters by the book, but nothing to be seen: with them two names look the same.
    let blank = matches!(c, '\u{34f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{3164}' | '\u{ffa0}');
    (c.is_alphanumeric() && !blank) || c == ' ' || c.is_ascii_punctuation()
}

/// The same for running text: also the usual signs, dashes, quotation marks and currencies.
pub(crate) fn is_visible(c: char) -> bool {
    allowed(c) || matches!(c, '\u{a1}'..='\u{ac}' | '\u{ae}'..='\u{bf}' | '\u{2010}'..='\u{2027}' | '\u{20a0}'..='\u{20bf}')
}

/// `None` when nothing readable is left.
pub fn clean(raw: &str) -> Option<String> {
    let kept: String = raw.chars().filter(|c| allowed(*c)).collect();
    let words = kept.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    let cut: String = words.chars().take(MAX_NAME_CHARS).collect();
    let cut = cut.trim_end().to_string();
    cut.chars().any(char::is_alphanumeric).then_some(cut)
}

/// A track title from a stranger, for one line on screen; may be empty.
pub fn clean_title(raw: &str) -> String {
    let kept: String = raw.chars().filter(|c| allowed(*c)).collect();
    kept.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").chars().take(48).collect()
}

/// `raw` cleaned and different from every name in `taken`.
pub fn unique<'a>(raw: &str, taken: impl Iterator<Item = &'a str> + Clone) -> String {
    let base = clean(raw).unwrap_or_else(|| "Player".into());
    if !taken.clone().any(|t| t == base) {
        return base;
    }
    (2..)
        .map(|n| {
            let tail = format!(" ({n})");
            let head: String = base.chars().take(MAX_NAME_CHARS - tail.len()).collect();
            format!("{}{tail}", head.trim_end())
        })
        .find(|c| !taken.clone().any(|t| t == c))
        .unwrap_or(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean("  Jörg \u{202e} [x]\n").as_deref(), Some("Jörg [x]"));
        assert_eq!(clean("\u{200b}\t"), None);
        assert_eq!(clean("Ada\u{3164}\u{115f}").as_deref(), Some("Ada"));
        assert_eq!(clean("..."), None);
        assert_eq!(clean(&"a".repeat(99)).unwrap().chars().count(), MAX_NAME_CHARS);
        assert!(clean(&"語".repeat(99)).unwrap().len() <= MAX_NAME_BYTES);
    }

    #[test]
    fn a_taken_name_gets_a_number() {
        let taken = ["Player".to_string(), "Player (2)".to_string()];
        assert_eq!(unique("", taken.iter().map(String::as_str)), "Player (3)");
        let long = "a".repeat(24);
        let second = unique(&long, [long.as_str()].into_iter());
        assert!(second.ends_with(" (2)") && second.chars().count() == MAX_NAME_CHARS);
    }
}
