//! Looks: TMVS preset files (`Key=Value` per param, `[Info] Description=`), per mood and per Intensity level
//! (spec 8.3, tmvs-needs H6).

use crate::{Pack, ParamType, State, Value};
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// `[Info] Name=`: a player's own look handed over as text (`photo_set`); files go by their file name.
    pub name: String,
    pub description: String,
    /// Keys and raw values outside `[Info]`, in file order.
    pub entries: Vec<(String, String)>,
}

pub fn parse_look(text: &str) -> Look {
    let mut look = Look::default();
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_ascii_lowercase();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        if section == "info" {
            if k.eq_ignore_ascii_case("description") {
                look.description = v.to_string();
            } else if k.eq_ignore_ascii_case("name") {
                look.name = v.to_string();
            }
        } else {
            look.entries.push((k.to_string(), v.to_string()));
        }
    }
    look
}

fn floats(v: &str) -> Vec<f32> {
    v.split(',').filter_map(|x| x.trim().parse::<f32>().ok()).collect()
}

impl Pack {
    fn look_dirs(&self) -> Vec<PathBuf> {
        let mut d = vec![self.looks.folder.clone()];
        d.extend(self.looks.user_folder.clone());
        d
    }

    /// Every look file's name (without `.ini`), pack folder and player folder, sorted, once each.
    pub fn look_names(&self) -> Vec<String> {
        let mut out = Vec::new();
        for d in self.look_dirs() {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ini")) {
                    out.extend(p.file_stem().map(|s| s.to_string_lossy().into_owned()));
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// The file of look `name` (a slug or a file name) at `level`: `<name>-<level>.ini` when the pack has levels,
    /// else `<name>.ini`. The player's folder wins over the pack's. Names with path parts are refused.
    pub fn look_path(&self, name: &str, level: Option<&str>) -> Option<PathBuf> {
        let name = name.strip_suffix(".ini").unwrap_or(name);
        if name.is_empty() || name.contains(['/', '\\', ':']) || name.starts_with('.') {
            return None;
        }
        let mut cands = Vec::new();
        if let Some(l) = level.filter(|l| self.looks.levels.iter().any(|x| x.eq_ignore_ascii_case(l))) {
            cands.push(format!("{name}-{}.ini", l.to_ascii_lowercase()));
        }
        cands.push(format!("{name}.ini"));
        let mut dirs = self.look_dirs();
        dirs.reverse();
        for c in &cands {
            for d in &dirs {
                let p = d.join(c);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        None
    }

    /// The look for a mood (0 Sunrise .. 3 Night): `per_mood`, else `default`.
    pub fn mood_look(&self, mood: usize) -> Option<&str> {
        self.looks.per_mood.get(mood).and_then(|m| m.as_deref()).or(self.looks.default.as_deref())
    }

    /// Applies a look's values with the params' ranges. Returns the keys the pack does not have (logged and skipped).
    pub fn apply_look(&self, st: &mut State, look: &Look) -> Vec<String> {
        let mut unknown = Vec::new();
        for (k, v) in &look.entries {
            let Some(i) = self.param_index(k) else {
                unknown.push(k.clone());
                continue;
            };
            let p = &self.params[i];
            let parsed = match p.ty {
                ParamType::Float => v.parse::<f32>().ok().map(Value::Float),
                ParamType::Bool => match v.to_ascii_lowercase().as_str() {
                    "true" | "on" | "yes" => Some(Value::Int(1)),
                    "false" | "off" | "no" => Some(Value::Int(0)),
                    x => x.parse::<f32>().ok().map(|f| Value::Int(i32::from(f != 0.0))),
                },
                ParamType::Int | ParamType::Enum | ParamType::Lut => v.parse::<f32>().ok().map(|f| Value::Int(f.round() as i32)),
                ParamType::Color | ParamType::Vec4 => {
                    let f = floats(v);
                    (f.len() >= 3).then(|| {
                        let old = match st.values[i] {
                            Value::Vec4(o) => o,
                            _ => [0.0, 0.0, 0.0, 1.0],
                        };
                        Value::Vec4([f[0], f[1], f[2], f.get(3).copied().unwrap_or(old[3])])
                    })
                }
            };
            match parsed {
                Some(Value::Float(f)) => {
                    let _ = self.set_float(st, k, f);
                }
                Some(Value::Int(n)) => {
                    let _ = self.set_int(st, k, n);
                }
                Some(Value::Vec4(x)) => {
                    let _ = self.set_vec4(st, k, x);
                }
                None => unknown.push(format!("{k} (value \"{v}\")")),
            }
        }
        unknown
    }

    /// Reads and applies a look file.
    pub fn load_look(&self, st: &mut State, path: &std::path::Path) -> Result<Vec<String>, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(self.apply_look(st, &parse_look(&text)))
    }
}
