//! Who made a model, as its file says (glTF `asset`; Sketchfab fills `extras`), and as one line for display.

use serde_json::Value;

use crate::glb;
use crate::settings::value_text;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Credit {
    pub title: String,
    pub author: String,
    pub licence: String,
    pub link: String,
}

impl Credit {
    /// What a GLB file says; empty where it says nothing.
    pub fn of(glb: &[u8]) -> Credit {
        let root: Value = glb::chunks(glb).ok().and_then(|(json, _)| serde_json::from_slice(json).ok()).unwrap_or_default();
        let (asset, extras) = (&root["asset"], &root["asset"]["extras"]);
        let text = |v: &Value| value_text(v.as_str().unwrap_or(""), 120);
        // `Name (https://...)`: the address of the model itself is enough.
        let name = |v: &Value| {
            let t = text(v);
            t.split_once(" (http").map_or(t.clone(), |(n, _)| n.into())
        };
        let mut author = name(&extras["author"]);
        if author.is_empty() {
            author = text(&asset["copyright"]);
        }
        Credit { title: name(&extras["title"]), author, licence: name(&extras["license"]), link: text(&extras["source"]) }
    }

    /// `Title by Author, licence, link`; `None` when everything is empty.
    pub fn line(&self) -> Option<String> {
        let [title, author, licence, link] = [&self.title, &self.author, &self.licence, &self.link].map(|t| value_text(t, 120));
        let made = match (title.is_empty(), author.is_empty()) {
            (false, false) => format!("{title} by {author}"),
            (true, false) => format!("by {author}"),
            _ => title,
        };
        let parts: Vec<_> = [made, licence, link].into_iter().filter(|t| !t.is_empty()).collect();
        (!parts.is_empty()).then(|| value_text(&parts.join(", "), 300))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glb_write::container;

    #[test]
    fn sketchfab_files_name_their_author() {
        let json = br#"{"asset":{"version":"2.0","extras":{"author":"Ann (https://example.org/ann)","license":"CC-BY-4.0 (http://example.org/by)","source":"https://example.org/m#1","title":"Hill Track"}}}"#;
        let c = Credit::of(&container(json, &[]));
        assert_eq!(c.line().unwrap(), "Hill Track by Ann, CC-BY-4.0, https://example.org/m 1");
        let c = Credit::of(&container(br#"{"asset":{"copyright":"2020 Bo"}}"#, &[]));
        assert_eq!(c.line().unwrap(), "by 2020 Bo");
        assert_eq!(Credit::of(&container(br#"{"asset":{"extras":{"author":5}}}"#, &[])).line(), None);
        assert_eq!(Credit::of(b"nothing"), Credit::default());
    }
}
