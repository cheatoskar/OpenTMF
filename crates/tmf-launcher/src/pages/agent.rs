//! "Map-MCP" in the settings: how a coding agent gets to `opentmf-map-mcp`, the server for the Model Context Protocol
//! next to the launcher. Command and JSON as in docs/MAP-MCP.md; they are copied, never written into another program.

use std::path::{Path, PathBuf};

use egui::{Align, Layout, Sense, Ui, vec2};

use super::addons::{paint_picture, picture, picture_height};
use super::Filter;
use crate::app::LauncherState;
use crate::strings::agent as S;
use crate::theme::{ACCENT_LIGHT, BORDER, R_ROW, SURFACE_ROW, TEXT, TEXT_DIM, WARN, ty};
use crate::widgets::{BtnSize, button, r, section_card, semi, text, text_field};

/// Key of its picture; no add-on has it.
pub(super) const ID: &str = "agent";
pub(super) const PICTURE: &[(&str, &[u8])] = &[(ID, include_bytes!("../../assets/agent/picture.jpg"))];

const PROGRAM: &str = "opentmf-map-mcp";
/// The name agents know the server by.
const SERVER: &str = "opentmf-map";

/// Whether the search means it; its name alone says neither "MCP" nor "AI".
fn is_meant(query: &str) -> bool {
    ["mcp", "agent", "ai", "claude"].iter().any(|w| w.starts_with(query))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Command,
    Json,
}

pub enum Do {
    Folder(String),
    Copy(What),
    Guide,
}

pub struct Agent {
    pub program: PathBuf,
    /// The program is there.
    pub here: bool,
    /// Where the agent keeps its tracks; the player's choice, not stored.
    folder: String,
    copied: Option<What>,
    error: Option<String>,
}

impl Agent {
    pub fn new(shot: bool) -> Agent {
        if shot {
            return Agent { here: true, ..Agent::next_to(Path::new(r"C:\Games\OpenTMF")) };
        }
        let dir = std::env::current_exe().ok().and_then(|x| x.parent().map(Path::to_path_buf));
        Agent::next_to(&dir.unwrap_or_default())
    }

    fn next_to(dir: &Path) -> Agent {
        let folder = if cfg!(windows) { PathBuf::from(r"C:\Tracks") } else { std::env::home_dir().unwrap_or_default().join("Tracks") };
        let program = dir.join(format!("{PROGRAM}{}", std::env::consts::EXE_SUFFIX));
        Agent { here: program.is_file(), program, folder: folder.display().to_string(), copied: None, error: None }
    }

    pub fn look(&mut self) {
        self.here = self.program.is_file();
    }

    /// `None` without the program or a folder: a command that cannot work is not shown.
    pub fn line(&self, what: What) -> Option<String> {
        // Copied from Explorer, a path has quotes of its own.
        let folder = self.folder.trim().trim_matches('"').trim();
        if !self.here || folder.is_empty() {
            return None;
        }
        let program = self.program.display().to_string();
        Some(match what {
            What::Command => format!("claude mcp add {SERVER} -- {} {}", quoted(&program, cfg!(windows)), quoted(folder, cfg!(windows))),
            What::Json => json(&program, folder),
        })
    }

    pub fn apply(&mut self, what: Do) -> Result<(), String> {
        match what {
            Do::Folder(f) => (self.folder, self.copied) = (f, None),
            Do::Copy(what) => {
                self.copied = None;
                if let Some(line) = self.line(what) {
                    if !tmf_shell::clipboard::set_text(&line) {
                        return Err(S::COPY_FAILED().into());
                    }
                    self.copied = Some(what);
                }
            }
            Do::Guide => return self.guide().map_or(Ok(()), |f| crate::update::open_text(&f)),
        }
        Ok(())
    }

    /// `None` where the package has no such file.
    fn guide(&self) -> Option<PathBuf> {
        Some(self.program.parent()?.join("docs").join("MAP-MCP.md")).filter(|f| f.is_file())
    }
}

/// One argument in double quotes, for a Windows command line or a Unix shell.
fn quoted(s: &str, windows: bool) -> String {
    let mut inside = String::new();
    if windows {
        // A backslash before the closing quote would make it part of the path.
        inside.push_str(s);
        inside.extend(s.chars().rev().take_while(|c| *c == '\\'));
    } else {
        for c in s.chars() {
            if matches!(c, '"' | '\\' | '$' | '`') {
                inside.push('\\');
            }
            inside.push(c);
        }
    }
    format!("\"{inside}\"")
}

fn json(program: &str, folder: &str) -> String {
    let s = |s: &str| serde_json::Value::from(s).to_string();
    format!(
        "{{\n  \"mcpServers\": {{\n    {}: {{\n      \"command\": {},\n      \"args\": [{}]\n    }}\n  }}\n}}",
        s(SERVER),
        s(program),
        s(folder)
    )
}

pub fn show(ui: &mut Ui, st: &mut LauncherState, f: &mut Filter) {
    if !f.query.is_empty() && !is_meant(f.query) {
        return;
    }
    f.matches += 1;
    if !st.shot {
        st.agent.look();
    }
    let mut act = Vec::new();
    section_card(ui, S::SECTION(), |ui| details(ui, &st.agent, &mut act));
    for a in act {
        st.agent.error = st.agent.apply(a).err();
    }
}

fn step(ui: &mut Ui, n: usize, what: &str) {
    ui.add_space(16.0);
    ui.label(egui::RichText::new(format!("{n}.  {what}")).font(semi(ty::CONTROL)).color(TEXT));
    ui.add_space(2.0);
}

fn details(ui: &mut Ui, a: &Agent, act: &mut Vec<Do>) {
    about(ui);
    if !a.here {
        let name = a.program.file_name().unwrap_or_default().to_string_lossy();
        ui.add_space(10.0);
        text(ui, S::MISSING().replace("{file}", &name), ty::CONTROL, WARN);
    } else {
        step(ui, 1, S::STEP_FOLDER());
        let mut folder = a.folder.clone();
        if text_field(ui, &mut folder, "agent-folder", S::FOLDER_HINT(), ui.available_width().min(420.0)).changed() {
            act.push(Do::Folder(folder));
        }
        step(ui, 2, S::STEP_TELL());
        for (what, name) in [(What::Command, S::CLAUDE()), (What::Json, S::OTHERS())] {
            to_copy(ui, a, what, name, act);
        }
        step(ui, 3, S::STEP_ASK());
        text(ui, S::ASK_FOR(), ty::CONTROL, TEXT);
    }
    if let Some(e) = &a.error {
        ui.add_space(8.0);
        text(ui, e, ty::CONTROL, WARN);
    }
    if a.guide().is_some() {
        ui.add_space(14.0);
        if button(ui, S::BTN_GUIDE(), BtnSize::Small, false, true) {
            act.push(Do::Guide);
        }
    }
    ui.add_space(8.0);
}

/// The picture with the sentences beside it.
fn about(ui: &mut Ui) {
    let full = ui.available_width();
    let w = (full * 0.42).clamp(200.0, 340.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 20.0;
        let (rect, _) = ui.allocate_exact_size(vec2(w, picture_height(w)), Sense::hover());
        paint_picture(ui, rect, picture(ui, ID), S::SECTION(), r(R_ROW));
        let left = full - w - 20.0;
        ui.allocate_ui_with_layout(vec2(left, 0.0), Layout::top_down(Align::LEFT), |ui| {
            ui.set_width(left);
            text(ui, S::DOES(), ty::CONTROL, TEXT);
            ui.add_space(4.0);
            text(ui, S::READS(), ty::SMALL, TEXT_DIM);
        });
    });
}

/// A name and "Copy", the text itself below.
fn to_copy(ui: &mut Ui, a: &Agent, what: What, name: &str, act: &mut Vec<Do>) {
    let line = a.line(what);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let done = a.copied == Some(what);
        ui.push_id(name, |ui| {
            if button(ui, if done { S::COPIED() } else { S::BTN_COPY() }, BtnSize::Small, false, line.is_some()) {
                act.push(Do::Copy(what));
            }
        });
        ui.label(egui::RichText::new(name).font(semi(ty::SMALL)).color(if done { ACCENT_LIGHT } else { TEXT_DIM }));
    });
    if let Some(line) = line {
        let frame = egui::Frame::new().fill(SURFACE_ROW).stroke(egui::Stroke::new(1.0, BORDER)).corner_radius(r(R_ROW)).inner_margin(10.0);
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(egui::RichText::new(line).font(egui::FontId::monospace(ty::SMALL)).color(TEXT)).wrap().selectable(true));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(dir: &Path, folder: &str) -> Agent {
        Agent { folder: folder.into(), ..Agent::next_to(dir) }
    }

    #[test]
    fn both_texts_name_this_installation_also_with_spaces_in_its_path() {
        let dir = std::env::temp_dir().join(format!("tmf agent {}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = at(&dir, " \"My Tracks\" ");
        assert!(!a.here && a.line(What::Command).is_none() && a.line(What::Json).is_none(), "nothing to copy without the program");
        std::fs::write(&a.program, "").unwrap();
        a.look();
        let (command, json) = (a.line(What::Command).unwrap(), a.line(What::Json).unwrap());
        let program = a.program.display().to_string();
        assert_eq!(command, format!("claude mcp add opentmf-map -- {} \"My Tracks\"", quoted(&program, cfg!(windows))));
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        let entry = &v["mcpServers"]["opentmf-map"];
        assert_eq!((entry["command"].as_str(), entry["args"][0].as_str()), (Some(program.as_str()), Some("My Tracks")));
        a.folder = "  ".into();
        assert!(a.line(What::Command).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_texts_are_those_of_the_guide() {
        // The public source tree has it in docs/.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let guide = ["docs/release/public/docs/MAP-MCP.md", "docs/MAP-MCP.md"].iter().find_map(|f| std::fs::read_to_string(root.join(f)).ok()).unwrap().replace("\r\n", "\n");
        let (program, folder) = (r"C:\OpenTMF\opentmf-map-mcp.exe", r"C:\Tracks");
        assert!(guide.contains(&json(program, folder)));
        assert!(guide.contains(&format!("claude mcp add {SERVER} -- {} {}\n", quoted(program, true), quoted(folder, true))));
        assert!(guide.contains(&format!("Settings, \"{}\"", crate::strings::nav::AGENT())));
    }

    #[test]
    fn a_path_stays_one_argument() {
        assert_eq!(quoted(r"D:\", true), r#""D:\\""#);
        assert_eq!(quoted(r"D:\Open TMF\x.exe", true), r#""D:\Open TMF\x.exe""#);
        assert_eq!(quoted("/home/a $b/\"c\"", false), r#""/home/a \$b/\"c\"""#);
    }

    #[test]
    fn the_search_knows_it_by_other_words() {
        assert!(["mcp", "agent", "ai", "claude", "age"].into_iter().all(is_meant));
        assert!(!is_meant("kart") && !is_meant("track map"));
    }
}
