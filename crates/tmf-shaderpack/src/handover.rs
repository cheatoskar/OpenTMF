//! The running packs with their exact values as a JSON file, for the video export in its own process.

use crate::{Pack, State, Value};
use serde_json::{json, Value as Json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Packs in run order, each with its user data folder (own LUTs).
pub fn write_packs(list: &[(Arc<Pack>, State, PathBuf)]) -> String {
    let packs: Vec<Json> = list
        .iter()
        .map(|(p, st, data)| {
            let values: serde_json::Map<String, Json> = p
                .params
                .iter()
                .zip(&st.values)
                .map(|(q, v)| {
                    let v = match v {
                        Value::Int(i) => json!(i),
                        Value::Float(f) => json!(f),
                        Value::Vec4(a) => json!(a),
                    };
                    (q.name.clone(), v)
                })
                .collect();
            let off: Vec<&str> = p.passes.iter().zip(&st.pass_off).filter(|(_, off)| **off).map(|(q, _)| q.name.as_str()).collect();
            json!({ "dir": p.dir, "data": data, "values": values, "off": off })
        })
        .collect();
    json!({ "packs": packs }).to_string()
}

pub fn read_packs(text: &str) -> Result<Vec<(Pack, State)>, String> {
    let v: Json = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for e in v["packs"].as_array().ok_or("no packs list")? {
        let dir = e["dir"].as_str().ok_or("pack without dir")?;
        let pack = Pack::load(Path::new(dir), e["data"].as_str().map(Path::new))?;
        let mut st = pack.default_state();
        for (k, v) in e["values"].as_object().into_iter().flatten() {
            let Some(old) = pack.get(&st, k) else { continue };
            let bad = || format!("{}: value of {k}", pack.id);
            let set = match old {
                Value::Int(_) => pack.set_int(&mut st, k, v.as_i64().ok_or_else(bad)? as i32),
                Value::Float(_) => pack.set_float(&mut st, k, v.as_f64().ok_or_else(bad)? as f32),
                Value::Vec4(_) => {
                    let a: Vec<f32> = v.as_array().into_iter().flatten().filter_map(Json::as_f64).map(|f| f as f32).collect();
                    pack.set_vec4(&mut st, k, a.try_into().map_err(|_| bad())?)
                }
            };
            set.map_err(|_| bad())?;
        }
        for name in e["off"].as_array().into_iter().flatten().filter_map(Json::as_str) {
            if let Some(i) = pack.pass_index(name) {
                st.pass_off[i] = true;
            }
        }
        out.push((pack, st));
    }
    Ok(out)
}
