//! Sentences for the player: English in the code, translated when they are shown. The host brings the catalogue, this
//! file the German texts of everything the crate says.

use std::borrow::Cow;

/// An English text and what goes in for `%1` to `%9`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    id: Cow<'static, str>,
    with: Vec<Word>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Word {
    /// Numbers and names, never translated.
    Plain(String),
    Text(Text),
}

impl Text {
    pub fn new(id: &'static str) -> Text {
        Text { id: id.into(), with: Vec::new() }
    }

    #[must_use]
    pub fn with(mut self, value: impl std::fmt::Display) -> Text {
        self.with.push(Word::Plain(value.to_string()));
        self
    }

    #[must_use]
    pub fn and(mut self, text: Text) -> Text {
        self.with.push(Word::Text(text));
        self
    }

    /// The English text as the catalogue knows it.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// `tr`: the translation of an English text, or that text again.
    pub fn show(&self, tr: &dyn Fn(&str) -> String) -> String {
        // The empty text is the header of a catalogue.
        if self.id.is_empty() {
            return String::new();
        }
        let text = tr(&self.id);
        let mut parts = without_context(&text).split('%');
        let mut out = parts.next().unwrap_or("").to_string();
        for part in parts {
            let number = part.bytes().next().filter(|b| (b'1'..=b'9').contains(b)).map(|b| usize::from(b - b'1'));
            match number.and_then(|n| self.with.get(n)) {
                Some(w) => {
                    out += &match w {
                        Word::Plain(p) => p.clone(),
                        Word::Text(t) => t.show(tr),
                    };
                    out += &part[1..];
                }
                None => {
                    out.push('%');
                    out += part;
                }
            }
        }
        out
    }
}

/// `|Place|Gate` is shown as `Gate`: short words get a context, so that they do not take the game's translation of a
/// word that means something else there.
fn without_context(t: &str) -> &str {
    t.strip_prefix('|').and_then(|r| r.split_once('|')).map_or(t, |(_, text)| text)
}

/// In English.
impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.show(&str::to_string))
    }
}

impl From<&'static str> for Text {
    fn from(id: &'static str) -> Text {
        Text::new(id)
    }
}

/// Reasons from other crates; they stay English unless the catalogue has just this text.
impl From<String> for Text {
    fn from(text: String) -> Text {
        Text { id: text.into(), with: Vec::new() }
    }
}

/// Pairs of the English text and its translation; empty for English and for languages without any.
pub fn texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    if lang == "de" { GERMAN } else { &[] }
}

const GERMAN: &[(&str, &str)] = &[
    // What is placed.
    ("|Place|Start", "Start"),
    ("|Place|Finish line", "Ziellinie"),
    ("|Place|Checkpoint %1", "Checkpoint %1"),
    ("|Place|Start place %1", "Startplatz %1"),
    ("|Place|Item box", "Itembox"),
    ("|Place|Plate, channel %1", "Platte, Kanal %1"),
    ("|Place|Gate, channel %1", "Tor, Kanal %1"),
    ("|Place|Meeting point, channel %1", "Treffpunkt, Kanal %1"),
    ("|Place|Portal %1", "Portal %1"),
    ("|Place|Ch %1", "K %1"),
    ("|Place|Switch, channel %1", "Schalter, Kanal %1"),
    ("|Place|Platform, channel %1", "Plattform, Kanal %1"),
    // Tools.
    ("|Place|Select", "Auswählen"),
    ("|Place|Finish", "Ziel"),
    ("|Place|Checkpoint", "Checkpoint"),
    ("|Place|Start place", "Startplatz"),
    ("|Place|Row of boxes", "Boxenreihe"),
    ("|Place|Plate", "Platte"),
    ("|Place|Gate", "Tor"),
    ("|Place|Meeting point", "Treffpunkt"),
    ("|Place|Portal", "Portal"),
    ("|Place|Portal surface", "Portalfläche"),
    ("|Place|Pitch", "Spielfeld"),
    ("|Place|Small", "Klein"),
    ("|Place|Large", "Groß"),
    ("|Place|Switch", "Schalter"),
    ("|Place|Platform", "Plattform"),
    ("|Place|Jump plate", "Sprungplatte"),
    ("|Place|Cube", "Würfel"),
    ("|Place|Tower", "Wachturm"),
    ("|Place|Gravity", "Schwerkraft"),
    (
        "Click level ground, or drag the field the cube slides on. Cars push it, and on a plate it counts as a car.",
        "Auf ebenen Boden klicken oder das Feld aufziehen, auf dem der Würfel rutscht. Autos schieben ihn, und auf einer Platte zählt er wie ein Auto.",
    ),
    (
        "Click the ground, or drag in the direction it looks. It warns a car it sees and then pushes or slows it.",
        "Auf den Boden klicken oder in seine Blickrichtung ziehen. Er warnt ein Auto, das er sieht, und stößt oder bremst es dann.",
    ),
    (
        "Click the ground, or drag a rectangle. In this zone things fall as you say here.",
        "Auf den Boden klicken oder ein Rechteck aufziehen. In diesem Bereich fällt alles so, wie du es hier einstellst.",
    ),
    ("Click the ground, or drag a rectangle. Whoever drives over it is thrown.", "Auf den Boden klicken oder ein Rechteck aufziehen. Wer darüberfährt, wird geworfen."),
    (
        "Click the ground, or drag the area whose cars count. The switch turns its channel on when its conditions hold.",
        "Auf den Boden klicken oder die Fläche aufziehen, deren Autos zählen. Der Schalter schaltet seinen Kanal ein, wenn seine Bedingungen erfüllt sind.",
    ),
    (
        "Click the ground, or drag a rectangle. The pale platform shows the other end of its way.",
        "Auf den Boden klicken oder ein Rechteck aufziehen. Die blasse Plattform zeigt das andere Ende ihres Weges.",
    ),
    (
        "Click level ground for a small (3 against 3) or large pitch, or drag a rectangle. There is one pitch on a track; it reaches from goal to goal in the direction you look.",
        "Auf ebenen Boden klicken, für ein kleines Spielfeld (3 gegen 3) oder ein großes, oder ein Rechteck aufziehen. Es gibt ein Spielfeld je Strecke, die Tore stehen in Blickrichtung.",
    ),
    (
        "Click a thing and drag it. Q and E turn, + and - change the width, Del deletes, Page up and down change the order.",
        "Ein Objekt anklicken und ziehen. Q und E drehen, + und - ändern die Breite, Entf löscht, Bild auf und Bild ab ändern die Reihenfolge.",
    ),
    ("Click the ground, or drag in driving direction.", "Auf den Boden klicken oder in Fahrtrichtung ziehen."),
    (
        "Click the road for its whole width, or drag from one side to the other.",
        "Auf die Straße klicken für ihre ganze Breite, oder von einer Seite zur anderen ziehen.",
    ),
    (
        "Click the ground, or drag in driving direction. The order is the start order.",
        "Auf den Boden klicken oder in Fahrtrichtung ziehen. Die Reihenfolge ist die Startreihenfolge.",
    ),
    ("Click the ground.", "Auf den Boden klicken."),
    (
        "Click the road for a row over its whole width, or drag from one side to the other.",
        "Auf die Straße klicken für eine Reihe über die ganze Breite, oder von einer Seite zur anderen ziehen.",
    ),
    ("Click the ground, or drag a rectangle.", "Auf den Boden klicken oder ein Rechteck aufziehen."),
    (
        "Click any surface. Every second portal is the way out of the one before.",
        "Auf eine beliebige Fläche klicken. Jedes zweite Portal ist der Ausgang des vorigen.",
    ),
    (
        "Click a wall, a ceiling or the ground, or drag over it. Drivers can place their portals there, and with one on the track only there.",
        "Auf eine Wand, eine Decke oder den Boden klicken oder darüberziehen. Dort können Fahrer ihre Portale setzen, und sobald es eine Portalfläche gibt, nur noch dort.",
    ),
    // Why something was not placed.
    ("This needs level ground.", "Das braucht ebenen Boden."),
    ("There is no room for a portal here.", "Hier ist kein Platz für ein Portal."),
    ("Place the start first.", "Zuerst den Start setzen."),
    ("No more portals fit on one track.", "Mehr Portale passen nicht auf eine Strecke."),
    ("No more of these fit on one track.", "Mehr davon passen nicht auf eine Strecke."),
    ("The start is not on the ground.", "Der Start steht nicht auf dem Boden."),
    ("Behind the start there is room for %1 cars only.", "Hinter dem Start ist nur für %1 Autos Platz."),
    // Checks.
    ("There is no start. Place one with the Start tool.", "Es gibt keinen Start. Mit dem Werkzeug „Start“ einen setzen."),
    ("There is no finish line.", "Es gibt keine Ziellinie."),
    (
        "A race of several laps needs at least one checkpoint, or crossing the line twice would count as a lap.",
        "Ein Rennen über mehrere Runden braucht mindestens einen Checkpoint, sonst zählt schon zweimaliges Überfahren der Linie als Runde.",
    ),
    ("There is no checkpoint: any way to the finish counts.", "Es gibt keinen Checkpoint: Jeder Weg ins Ziel zählt."),
    ("%1: needs exactly one partner.", "%1: braucht genau ein Gegenstück."),
    ("%1: not on the ground.", "%1: steht nicht auf dem Boden."),
    ("%1: not on a surface.", "%1: liegt an keiner Fläche."),
    ("%1: hangs over an edge.", "%1: ragt über eine Kante."),
    (
        "%1: never opens, no plate, switch or meeting point has this channel.",
        "%1: geht nie auf, keine Platte, kein Schalter und kein Treffpunkt hat diesen Kanal.",
    ),
    (
        "%1: never moves, no plate, switch or meeting point has this channel.",
        "%1: bewegt sich nie, keine Platte, kein Schalter und kein Treffpunkt hat diesen Kanal.",
    ),
    (
        "A gate in an opening never opens: no plate, switch or meeting point has channel %1.",
        "Eine Tür in einer Öffnung geht nie auf: Keine Platte, kein Schalter und kein Treffpunkt hat Kanal %1.",
    ),
    ("A gate in an opening asks for channel %1, which nothing turns on.", "Eine Tür in einer Öffnung fragt nach Kanal %1, den nichts einschaltet."),
    ("Not every gate fits on the track: %1 are the most.", "Nicht jedes Tor passt auf die Strecke: Mehr als %1 gehen nicht."),
    ("%1: asks for channel %2, which nothing turns on.", "%1: fragt nach Kanal %2, den nichts einschaltet."),
    (
        "%1 start places for %2 cars: with more cars the game looks for places behind the start by itself.",
        "%1 Startplätze für %2 Autos: Bei mehr Autos sucht das Spiel selbst Plätze hinter dem Start.",
    ),
    ("%1: inside another one.", "%1: steht in einem anderen."),
    ("%1: lies on the way from %2 to %3. Is the order right?", "%1: liegt auf dem Weg von %2 nach %3. Stimmt die Reihenfolge?"),
    (
        "No way over the ground from %1 to %2. That is fine if the cars jump there.",
        "Kein Weg über den Boden von %1 nach %2. Das ist in Ordnung, wenn die Autos dort springen.",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn german(id: &str) -> String {
        texts("de").iter().find(|(k, _)| *k == id).map_or(id, |(_, v)| v).to_string()
    }

    #[test]
    fn numbers_and_names_go_in() {
        let t = Text::new("%1: needs exactly one partner.").and(Text::new("|Place|Portal %1").with(3));
        assert_eq!(t.to_string(), "Portal 3: needs exactly one partner.");
        assert_eq!(t.show(&german), "Portal 3: braucht genau ein Gegenstück.");
        assert_eq!(Text::from("100 % of %1 and %9".to_string()).with("a %1").to_string(), "100 % of a %1 and %9");
        assert_eq!(Text::from("50%".to_string()).to_string(), "50%");
    }

    #[test]
    fn translations_are_complete_sentences_with_the_same_places() {
        let all = texts("de");
        assert!(texts("en").is_empty());
        for (i, (k, v)) in all.iter().enumerate() {
            assert!(!v.is_empty() && !all[..i].iter().any(|(o, _)| o == k), "{k}");
            for n in 1..=9 {
                let mark = format!("%{n}");
                assert_eq!(k.matches(&mark).count(), v.matches(&mark).count(), "{k}");
            }
        }
    }

    /// Every text in the code of this crate has its translation.
    #[test]
    fn nothing_is_left_in_english() {
        for source in [include_str!("check.rs"), include_str!("tool.rs"), include_str!("road.rs"), include_str!("items.rs")] {
            let code = source.split("#[cfg(test)]").next().unwrap_or("");
            for id in code.split("Text::new(\"").skip(1).filter_map(|s| s.split('"').next()) {
                assert!(texts("de").iter().any(|(k, _)| *k == id), "{id}");
            }
        }
    }
}
