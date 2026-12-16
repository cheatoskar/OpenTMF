//! Draw-time font audit (`TMF_FONT_AUDIT=1` / `TMF_FONT_AUDIT=all`).
//! Logs texts whose font falls back or is unresolved, or whose glyphs/pages are missing.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use crate::archive::Value;
use crate::model::Item;
use crate::scene::{Assets, Font, Visual};
use crate::style::Style;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Off,
    Issues,
    All,
}

fn mode() -> Mode {
    static MODE: OnceLock<Mode> = OnceLock::new();
    *MODE.get_or_init(|| match std::env::var("TMF_FONT_AUDIT").ok().as_deref() {
        Some("all" | "ALL" | "2") => Mode::All,
        Some(v) if !v.is_empty() && v != "0" => Mode::Issues,
        _ => Mode::Off,
    })
}

fn seen() -> &'static Mutex<HashSet<String>> {
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SEEN.get_or_init(|| Mutex::new(HashSet::new()))
}

fn emit(line: String) {
    if let Ok(mut set) = seen().lock()
        && !set.insert(line.clone())
    {
        return;
    }
    eprintln!("{line}");
}

fn audit_loaded_fonts(assets: &Assets, m: Mode) {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let check = |name: &str, f: &Font| {
            let loaded_pages = f.pages.iter().filter(|p| p.is_some()).count();
            let missing_pages: Vec<String> = f
                .pages
                .iter()
                .enumerate()
                .filter_map(|(i, p)| p.is_none().then(|| i.to_string()))
                .collect();
            if f.pages.is_empty() || !missing_pages.is_empty() {
                emit(format!(
                    "[FONT_AUDIT_LOAD] status=PAGE_MISSING font={name} glyphs={} pages={loaded_pages}/{} missing_pages=[{}]",
                    f.glyphs.len(),
                    f.pages.len(),
                    missing_pages.join(",")
                ));
            } else if m == Mode::All {
                emit(format!(
                    "[FONT_AUDIT_LOAD] status=OK font={name} glyphs={} pages={loaded_pages}/{}",
                    f.glyphs.len(),
                    f.pages.len()
                ));
            }
        };
        match assets.font.as_ref() {
            Some(f) => check("assets.font(United)", f),
            None => emit("[FONT_AUDIT_LOAD] status=NO_FONT font=assets.font(United) glyphs=0 pages=0/0".to_string()),
        }
        let mut names: Vec<&String> = assets.fonts.keys().collect();
        names.sort();
        for name in names {
            check(name, &assets.fonts[name]);
        }
    });
}

/// Styles in `TMU.StyleSheet` whose `.ControlStyle.Gbx` references `resource:5` (ignored by `style::load_style`).
fn is_resource_font_style(style_id: &str) -> bool {
    matches!(
        style_id,
        "321Go"
            | "ListLineDialog"
            | "AvatarButtonNormal"
            | "ProgressBar"
            | "ProgressBarSmall"
            | "Bgs1"
            | "Bgs1InRace"
            | "BgsPlayerCard"
            | "BgCard"
            | "BgRaceScore"
            | "BgRaceScore2"
            | "BgsChallengeMedals"
            | "MedalsBig"
    )
}

fn missing_chars(font: &Font, text: &str) -> (String, String) {
    let mut missing_glyphs = Vec::new();
    let mut missing_pages = Vec::new();
    for ch in text.chars() {
        if ch == '\n' {
            continue;
        }
        match font.glyphs.get(&(ch as u32)) {
            None => {
                let tag = format!("{ch:?}(U+{:04X})", ch as u32);
                if !missing_glyphs.contains(&tag) {
                    missing_glyphs.push(tag);
                }
            }
            Some(g) => {
                if font.pages.get(g.page).copied().flatten().is_none() {
                    let tag = format!("{ch:?}(page {})", g.page);
                    if !missing_pages.contains(&tag) {
                        missing_pages.push(tag);
                    }
                }
            }
        }
    }
    (missing_glyphs.join(" "), missing_pages.join(" "))
}

fn label_font_ref(it: &Item) -> Option<String> {
    let lf = it.field("label_font").and_then(Value::as_node).filter(|i| *i != u32::MAX)?;
    Some(it.node.archive.external.get(&lf).cloned().unwrap_or_else(|| format!("node#{lf}")))
}

fn inline_style_ref(it: &Item) -> Option<String> {
    let si = it.field("style").and_then(Value::as_node).filter(|i| *i != u32::MAX)?;
    if let Some(ext) = it.node.archive.external.get(&si) {
        return Some(ext.clone());
    }
    let node = it.node.archive.node(si)?;
    let fi = node.node("font").filter(|i| *i != u32::MAX)?;
    Some(it.node.archive.external.get(&fi).cloned().unwrap_or_else(|| format!("node#{fi}")))
}

#[allow(clippy::too_many_arguments)]
pub fn audit_item(
    assets: &Assets,
    it: &Item,
    frame: Option<&str>,
    text_id: &str,
    swapped_id: Option<&str>,
    swapped_found: bool,
    style: Option<&Style>,
    visual: Visual,
    text: &str,
) {
    let m = mode();
    if m == Mode::Off {
        return;
    }
    audit_loaded_fonts(assets, m);
    let frame = frame.unwrap_or("<none>");
    let item_style_id = it.field("style_id").and_then(Value::as_str);
    let style_id = swapped_id.filter(|_| swapped_found).or(item_style_id).unwrap_or_else(|| {
        if it.field("style").and_then(Value::as_node).is_some() { "(inline)" } else { "(none)" }
    });

    if let Some(req) = swapped_id
        && !swapped_found
    {
        emit(format!(
            "[FONT_AUDIT] status=STYLE_SWAP_UNRESOLVED frame={frame} text_id={text_id} style={req} expected_font=- used_font=- missing=- cause=runtime style '{req}' not found in stylesheet"
        ));
    }

    let Some(style) = style else {
        let ext_ref = inline_style_ref(it);
        let exp = ext_ref.as_deref().unwrap_or("-");
        let cause = match &ext_ref {
            Some(r) => format!("inline style '{r}' not resolved"),
            None => "style not resolved".to_string(),
        };
        emit(format!(
            "[FONT_AUDIT] status=STYLE_UNRESOLVED frame={frame} text_id={text_id} style={style_id} expected_font={exp} used_font=- missing=- cause={cause}"
        ));
        return;
    };

    let mut causes = Vec::new();
    if let Some(lf) = label_font_ref(it) {
        causes.push(format!("label_font '{lf}' ignored"));
    }
    if style.text.get(visual.text_state()).or_else(|| style.normal_text()).is_none() {
        causes.push("no TextState in style (default [0,0,0,0])".to_string());
    }

    let inline_ref = if !swapped_found && item_style_id.is_none() { inline_style_ref(it) } else { None };

    let (expected_font, used_font_name, used_font) = match style.font.as_deref() {
        Some(p) => {
            let key = p.to_ascii_lowercase();
            if key.starts_with("menu\\") {
                // The main font itself: `Assets::font_of` maps it to `assets.font`.
                (p.to_string(), "assets.font(United)".to_string(), assets.font_of(Some(p)))
            } else if let Some(f) = assets.fonts.get(&key) {
                (p.to_string(), p.to_string(), Some(f))
            } else {
                causes.push(format!("font '{p}' not loaded -> fallback assets.font"));
                let uname = if assets.font.is_some() { "FALLBACK:assets.font(United)" } else { "NONE" };
                (p.to_string(), uname.to_string(), assets.font.as_ref())
            }
        }
        None => {
            let exp = if let Some(ref r) = inline_ref {
                if r.starts_with("resource:") {
                    causes.push(format!("inline style references '{r}' (ignored) -> fallback assets.font"));
                } else {
                    causes.push(format!("inline font '{r}' unresolved -> fallback assets.font"));
                }
                r.clone()
            } else if is_resource_font_style(style_id) {
                causes.push("style references resource:5 (ignored) -> fallback assets.font".to_string());
                "resource:5".to_string()
            } else {
                "MasterStyle(United)".to_string()
            };
            let uname = if assets.font.is_some() { "assets.font(United)" } else { "NONE" };
            if assets.font.is_none() {
                causes.push("default assets.font not loaded".to_string());
            }
            (exp, uname.to_string(), assets.font.as_ref())
        }
    };

    let (miss_g, miss_p) = match used_font {
        Some(f) => missing_chars(f, text),
        None => ("ALL(no font)".to_string(), String::new()),
    };
    if !miss_g.is_empty() {
        causes.push(format!("missing glyphs: {miss_g}"));
    }
    if !miss_p.is_empty() {
        causes.push(format!("missing font pages: {miss_p}"));
    }

    if causes.is_empty() {
        if m == Mode::All {
            emit(format!(
                "[FONT_AUDIT] status=OK frame={frame} text_id={text_id} style={style_id} expected_font={expected_font} used_font={used_font_name} missing=- cause=-"
            ));
        }
        return;
    }

    let status = if !miss_g.is_empty() {
        "MISSING_GLYPH"
    } else if !miss_p.is_empty() {
        "MISSING_PAGE"
    } else if used_font.is_none() {
        "NO_FONT"
    } else {
        "FALLBACK"
    };
    let miss_out = if !miss_g.is_empty() {
        miss_g
    } else if !miss_p.is_empty() {
        miss_p
    } else {
        "-".to_string()
    };
    emit(format!(
        "[FONT_AUDIT] status={status} frame={frame} text_id={text_id} style={style_id} expected_font={expected_font} used_font={used_font_name} missing=[{miss_out}] cause={}",
        causes.join("; ")
    ));
}

pub fn audit_list_row(
    assets: &Assets,
    frame: Option<&str>,
    list_id: Option<&str>,
    col: usize,
    style_id: &str,
    style: Option<&Style>,
    font: Option<&Font>,
    text: &str,
) {
    let m = mode();
    if m == Mode::Off {
        return;
    }
    audit_loaded_fonts(assets, m);
    let frame = frame.unwrap_or("<none>");
    let text_id = format!("{}/col{col}", list_id.unwrap_or(""));
    let Some(style) = style else {
        emit(format!(
            "[FONT_AUDIT] status=STYLE_UNRESOLVED frame={frame} text_id={text_id} style={style_id} expected_font=- used_font=- missing=- cause=list style not resolved"
        ));
        return;
    };
    let mut causes = Vec::new();
    let expected = style.font.clone().unwrap_or_else(|| "MasterStyle(United)".to_string());
    if style.font.is_some() {
        causes.push("draw_list_rows ignores style.font -> uses assets.font".to_string());
    }
    let used_name = if font.is_some() { "assets.font(United)" } else { "NONE" };
    if font.is_none() {
        causes.push("default assets.font not loaded".to_string());
    }
    let (miss_g, miss_p) = match font {
        Some(f) => missing_chars(f, text),
        None => ("ALL(no font)".to_string(), String::new()),
    };
    if !miss_g.is_empty() {
        causes.push(format!("missing glyphs: {miss_g}"));
    }
    if !miss_p.is_empty() {
        causes.push(format!("missing font pages: {miss_p}"));
    }
    if causes.is_empty() {
        if m == Mode::All {
            emit(format!(
                "[FONT_AUDIT] status=OK frame={frame} text_id={text_id} style={style_id} expected_font={expected} used_font={used_name} missing=- cause=-"
            ));
        }
        return;
    }
    let status = if !miss_g.is_empty() {
        "MISSING_GLYPH"
    } else if !miss_p.is_empty() {
        "MISSING_PAGE"
    } else if font.is_none() {
        "NO_FONT"
    } else {
        "FALLBACK"
    };
    let miss_out = if !miss_g.is_empty() { miss_g } else if !miss_p.is_empty() { miss_p } else { "-".to_string() };
    emit(format!(
        "[FONT_AUDIT] status={status} frame={frame} text_id={text_id} style={style_id} expected_font={expected} used_font={used_name} missing=[{miss_out}] cause={}",
        causes.join("; ")
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{FontMetrics, Glyph};
    use std::collections::HashMap;

    #[test]
    fn missing_chars_reports_missing_glyphs_and_pages() {
        let mut glyphs = HashMap::new();
        glyphs.insert('A' as u32, Glyph { uv: [0.0; 4], width: 10.0, xoff: 0.0, advance: 10.0, yoff: 0.0, height: 10.0, page: 0 });
        glyphs.insert('B' as u32, Glyph { uv: [0.0; 4], width: 10.0, xoff: 0.0, advance: 10.0, yoff: 0.0, height: 10.0, page: 1 });
        let font = Font { glyphs, pages: vec![Some(0), None], aspect: 1.0, metrics: FontMetrics::default(), stretched: false };
        let (mg, mp) = missing_chars(&font, "ABä\nB");
        assert_eq!(mg, "'ä'(U+00E4)");
        assert_eq!(mp, "'B'(page 1)");
    }
}
