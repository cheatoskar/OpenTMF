//! The track being edited, as the host program shows it to others (the client's plugins), and its comments.

use super::{App, UiAction};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct OpenMap {
    /// The file it was opened from or last saved to.
    pub path: Option<PathBuf>,
    pub uid: String,
    pub name: String,
    pub author: String,
    pub environment: String,
    pub mood: String,
    /// As in the header XML ("Race", "Platform", "Puzzle", "Stunts").
    pub map_type: String,
    pub comments: String,
    /// Author, gold, silver, bronze (ms; Stunts: points; -1 = unset).
    pub medals: [i32; 4],
    pub author_score: i32,
    pub laps: u32,
}

impl App {
    /// The open track; `None` in the painter and the replay editor.
    pub fn edited_map(&self) -> Option<OpenMap> {
        if self.painter_only || self.painter.is_some() || self.replay.is_some() {
            return None;
        }
        let c = &self.state.map.challenge;
        let p = &c.parameters;
        let map_type = match c.info.play_mode {
            1 => "Platform",
            2 => "Puzzle",
            3 => "Crazy",
            4 => "Shortcut",
            5 => "Stunts",
            _ => "Race",
        };
        Some(OpenMap {
            path: self.state.path.clone(),
            uid: c.uid().to_string(),
            name: c.name.clone(),
            author: c.ident.author.as_str().to_string(),
            environment: c.environment(),
            mood: c.mood().to_string(),
            map_type: map_type.to_string(),
            comments: c.comments.clone(),
            medals: [p.author_time, p.gold, p.silver, p.bronze],
            author_score: p.author_score,
            laps: if c.lap_race { c.laps } else { 1 },
        })
    }

    /// Sets the comments as the comments dialog does, without its length limit.
    pub fn set_comments(&mut self, comments: String) {
        self.handle_action(UiAction::SetComments(comments));
    }
}
