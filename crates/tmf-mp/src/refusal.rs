//! What a server refuses arrives as an English text ([`crate::admin::Reply::Error`]). This finds the message in it, so
//! that a program can say it in its own language.

/// Messages with names or numbers in them, as [`crate::game::Obstacle::text`] and the checks write them.
const WITH_PLACES: [&str; 7] = [
    "'%1' is not allowed on this server",
    "'%1' is not possible over the network yet",
    "%1 tracks are not ranked by time and cannot be played over the network yet",
    "%1 tracks are the most",
    "all tracks together may have %1 MB",
    "%1: %2 is not between %3 and %4",
    "name: 1 to %1 bytes of visible characters",
];

/// `tell` gives a message in the program's language, or as it was. Placed names go through it too.
pub fn say(text: &str, tell: &dyn Fn(&str) -> String) -> String {
    let whole = tell(text);
    if whole != text {
        return whole;
    }
    for t in WITH_PLACES {
        let told = tell(t);
        if told != t
            && let Some(places) = places(t, text)
        {
            return fill(&told, &places.iter().map(|p| tell(p)).collect::<Vec<_>>());
        }
    }
    // "<track>: <message>"; the title comes from a stranger and may have colons itself.
    for (i, _) in text.match_indices(": ") {
        let rest = &text[i + 2..];
        let told = say(rest, tell);
        if told != rest {
            return format!("{}: {told}", &text[..i]);
        }
    }
    text.into()
}

/// In one go: a name with `%2` in it is only a name.
fn fill(template: &str, places: &[String]) -> String {
    let mut parts = template.split('%');
    let mut out = parts.next().unwrap_or_default().to_string();
    for p in parts {
        let n = p.chars().next().and_then(|c| c.to_digit(10)).and_then(|d| (d as usize).checked_sub(1));
        match n.and_then(|n| places.get(n)) {
            Some(v) => out.extend([v.as_str(), &p[1..]]),
            None => out.extend(["%", p]),
        }
    }
    out
}

/// What stands at `%1`, `%2` … of the template, if the text is one of its.
fn places<'a>(template: &str, text: &'a str) -> Option<Vec<&'a str>> {
    let mut parts = template.split('%');
    let mut rest = text.strip_prefix(parts.next()?)?;
    let mut out = Vec::new();
    let mut parts = parts.map(|p| &p[1..]).peekable();
    while let Some(between) = parts.next() {
        let end = if parts.peek().is_none() { rest.strip_suffix(between)?.len() } else { rest.find(between)? };
        if end == 0 {
            return None;
        }
        out.push(&rest[..end]);
        rest = &rest[end + between.len()..];
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::Obstacle;

    fn german(m: &str) -> String {
        match m {
            "'%1' is not allowed on this server" => "%1 ist hier nicht erlaubt",
            "%1: %2 is not between %3 and %4" => "%1: %2 liegt nicht zwischen %3 und %4",
            "3D model tracks are not allowed on this server" => "Keine 3D-Strecken",
            "items" => "Kart-Items",
            m => m,
        }
        .into()
    }

    #[test]
    fn names_stay_and_words_change() {
        let say = |t: &str| say(t, &german);
        assert_eq!(say("3D model tracks are not allowed on this server"), "Keine 3D-Strecken");
        assert_eq!(say(&Obstacle::Mode { mode: "items".into() }.text()), "Kart-Items ist hier nicht erlaubt");
        assert_eq!(say(&format!("Ring: %1 of: %2: {}", Obstacle::Model.text())), "Ring: %1 of: %2: Keine 3D-Strecken");
        assert_eq!(say("races: 40 is not between 1 and 32"), "races: 40 liegt nicht zwischen 1 und 32");
        for same in ["", ": ", "something new", "'' is not allowed on this server", "100 % sure"] {
            assert_eq!(say(same), same);
        }
        assert_eq!(super::say("'items' is not allowed on this server", &|m| m.into()), "'items' is not allowed on this server", "English stays as it is");
    }

    #[test]
    fn every_obstacle_is_known() {
        let marked = |m: &str| if m.contains("%1") || !m.contains('\'') { format!("<{m}>") } else { m.into() };
        for o in [Obstacle::Session, Obstacle::Mode { mode: "x".into() }, Obstacle::Model, Obstacle::Unsupported { mode: "x".into() }, Obstacle::NotTogether, Obstacle::NotForPoints] {
            assert!(say(&o.text(), &marked).starts_with('<'), "{o:?}");
        }
    }
}
