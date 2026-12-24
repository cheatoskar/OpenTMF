//! Where an installed package came from: `sources.json` `installed`, package id to `{"from": "hub" | "index" | "zip"}`.
//! The Mods page sorts by it.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The signed index of the TM Horizon hub.
    Hub,
    /// Another index, by its URL.
    Index(String),
    /// A ZIP picked by hand, by its SHA-256.
    Zip(String),
}

pub fn load(doc: &Map<String, Value>) -> BTreeMap<String, Origin> {
    let read = |v: &Value| {
        let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        match text("from").as_str() {
            "hub" => Some(Origin::Hub),
            "index" => Some(Origin::Index(text("url"))),
            "zip" => Some(Origin::Zip(text("sha256"))),
            _ => None,
        }
    };
    let list = doc.get("installed").and_then(Value::as_object);
    list.into_iter().flatten().filter_map(|(id, v)| Some((id.clone(), read(v)?))).collect()
}

pub fn save(list: &BTreeMap<String, Origin>, doc: &mut Map<String, Value>) {
    let entry = |o: &Origin| match o {
        Origin::Hub => json!({ "from": "hub" }),
        Origin::Index(url) => json!({ "from": "index", "url": url }),
        Origin::Zip(sha) => json!({ "from": "zip", "sha256": sha }),
    };
    if list.is_empty() {
        doc.remove("installed");
    } else {
        doc.insert("installed".into(), Value::Object(list.iter().map(|(id, o)| (id.clone(), entry(o))).collect()));
    }
}
