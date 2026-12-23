//! German texts of the workshop. Those it shares with the track editor are in `tmf_editor_app::panel` and `tmf_place::text`.
//! Reasons that come from reading a file (a broken model, a full disk) stay English.

pub fn texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    if lang == "de" { GERMAN } else { &[] }
}

const GERMAN: &[(&str, &str)] = &[
    ("Import a model or a shared track", "Modell oder geteilte Strecke importieren"),
    ("Or drop a .glb or .otm3d file on this window.", "Oder eine Datei .glb oder .otm3d in dieses Fenster ziehen."),
    ("|Track3d|Edit", "Ändern"),
    ("|Track3d|Delete", "Löschen"),
    ("|Track3d|Race", "Rennen"),
    ("|Track3d|Share", "Teilen"),
    ("|Track3d|Back", "Zurück"),
    ("|Track3d|Cancel", "Abbrechen"),
    ("|Track3d|Save", "Speichern"),
    ("|Track3d|Do not save", "Verwerfen"),
    ("|Track3d|Close", "Schließen"),
    ("Choose a file", "Datei wählen"),
    ("|Track3d|New track", "Neue Strecke"),
    ("|Track3d|Name", "Name"),
    ("|Track3d|Title of the model", "Titel des Modells"),
    ("|Track3d|Author", "Autor"),
    ("|Track3d|Licence", "Lizenz"),
    ("|Track3d|Link", "Link"),
    ("|Track3d|Import", "Importieren"),
    (
        "Author and licence are shown when the track is loaded and stay with it when you share it. Share only what its licence allows.",
        "Autor und Lizenz erscheinen beim Laden der Strecke und bleiben beim Teilen dabei. Teile nur, was die Lizenz erlaubt.",
    ),
    ("This track has unsaved changes", "Diese Strecke hat ungespeicherte Änderungen"),
    ("Delete %1?", "%1 löschen?"),
    (
        "Model, surfaces and everything placed on the track are gone from this computer for good. Files you shared stay.",
        "Modell, Oberflächen und alles, was auf der Strecke steht, verschwinden endgültig von diesem Computer. Geteilte Dateien bleiben.",
    ),
    ("The test drive starts in the middle of the view.", "Die Testfahrt beginnt in der Mitte der Ansicht."),
    ("|Track3d|Model", "Modell"),
    ("|Track3d|Scale", "Maßstab"),
    (
        "Road in the middle of the view: %1 m wide. A car is 2 m wide.",
        "Straße in der Mitte der Ansicht: %1 m breit. Ein Auto ist 2 m breit.",
    ),
    ("|Track3d|Turn 15", "15° drehen"),
    ("|Track3d|Turn 90", "90° drehen"),
    ("|Track3d|Tip over", "Kippen"),
    ("Tip over works only before anything is placed.", "Kippen geht nur, solange noch nichts platziert ist."),
    ("|Track3d|Tools", "Werkzeuge"),
    (
        "Camera: the right mouse button turns, Alt and the left one drag the track, the wheel zooms. Esc goes back.",
        "Kamera: Rechte Maustaste dreht, Alt + linke Maustaste zieht die Strecke, Mausrad zoomt. Esc führt zurück.",
    ),
    ("|Track3d|Surface", "Oberfläche"),
    ("Click a face to give it the chosen surface.", "Eine Fläche anklicken, um ihr die gewählte Oberfläche zu geben."),
    ("|Track3d|Whole material", "Ganzes Material"),
    ("|Track3d|Only this object", "Nur dieses Objekt"),
    ("|Track3d|Laps", "Runden"),
    ("|Surface|Road", "Straße"),
    ("|Surface|Concrete", "Beton"),
    ("|Surface|Dirt", "Erde"),
    ("|Surface|Grass", "Gras"),
    ("|Surface|Sand", "Sand"),
    ("|Surface|Snow", "Schnee"),
    ("|Surface|Ice", "Eis"),
    ("|Surface|Turbo", "Turbo"),
    ("|Surface|Wall", "Wand"),
    ("|Surface|Scenery", "Kulisse"),
    ("|Surface|other", "andere"),
    ("Reading the shared track", "Geteilte Strecke wird gelesen"),
    ("Reading the model", "Modell wird gelesen"),
    ("Making the track", "Strecke wird angelegt"),
    ("Opening the track", "Strecke wird geöffnet"),
    ("Writing the file", "Datei wird geschrieben"),
    ("Preparing the drive", "Fahrt wird vorbereitet"),
    ("The model shows nothing.", "Das Modell zeigt nichts."),
    ("No ground in the middle of the view to put the car on.", "In der Mitte der Ansicht ist kein Boden für das Auto."),
    ("This file could not be read.", "Diese Datei ließ sich nicht lesen."),
    ("Saved for sharing: %1", "Zum Teilen gespeichert: %1"),
    ("Only .glb and .otm3d files can be imported.", "Nur Dateien .glb und .otm3d lassen sich importieren."),
    ("Saved.", "Gespeichert."),
    (
        "Saved. The track cannot be raced yet, see below.",
        "Gespeichert. Die Strecke lässt sich noch nicht fahren, siehe unten.",
    ),
    (
        "The track A01-Race of the game is missing, which gives sky and car.",
        "Die Strecke A01-Race des Spiels fehlt, von der Himmel und Auto kommen.",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every text the workshop shows, taken from the calls that show one.
    #[test]
    fn nothing_is_left_in_english() {
        let mut c = tmf_editor_app::panel::catalog(None, "de");
        c.add_missing(texts("de"));
        let calls = ["title(ui, \"", "hint(ui, \"", "button(ui, \"", "kit.t(\"", "Text::new(\"", "say(\"", "start_job(\"", "ok_or(\""];
        for source in [include_str!("workshop.rs"), include_str!("workshop_ui.rs"), include_str!("workshop_run.rs")] {
            let code = source.split("#[cfg(test)]").next().unwrap_or("");
            let shown = calls.iter().flat_map(|call| code.split(call).skip(1)).filter_map(|s| s.split('"').next());
            let words = code.split('"').filter(|s| s.starts_with("|Track3d|") || s.starts_with("|Place|"));
            for id in shown.chain(words).filter(|id| *id != "..") {
                assert!(c.knows(id), "{id}");
            }
        }
        assert!(tmf_track3d::author::KINDS.iter().all(|k| c.knows(&format!("|Surface|{}", k.0))));
        assert!(GERMAN.iter().all(|(k, v)| !v.is_empty() && k.matches("%1").count() == v.matches("%1").count()));
        assert_eq!(tmf_track3d::library::EXTENSION, "otm3d", "named in two texts");
    }
}
