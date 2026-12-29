//! Name tags over the cars (analysis of the original executable): where one stands on the
//! picture and which avatar it carries.

use std::path::{Path, PathBuf};

use glam::{Mat4, Vec3};

/// Pixel, fade and up part of a tag at `pos` (the car lifted by 1 m) in a picture of `size`; behind the camera none.
pub fn place(pos: Vec3, proj: &Mat4, view: &Mat4, eye: Vec3, size: (f32, f32)) -> Option<([f32; 2], f32, f32)> {
    let c = *proj * *view * pos.extend(1.0);
    if c.w <= 1e-3 {
        return None;
    }
    let alpha = tmf_menu::scene::name_tag_alpha(pos.distance(eye));
    let anchor = [(c.x / c.w + 1.0) * 0.5 * size.0, (1.0 - c.y / c.w) * 0.5 * size.1];
    (alpha > 0.0).then_some((anchor, alpha, view.y_axis.y))
}

/// The file of an avatar named by a profile or a replay. Replays bring paths of their own: only ones below the game data.
pub fn avatar_file(game: &Path, rel: &str) -> Option<PathBuf> {
    if rel.contains(':') || rel.split(['\\', '/']).any(|c| c.is_empty() || c == "..") {
        return None;
    }
    Some(rel.split('\\').fold(tmf_paths::child_ci(game, "GameData"), |p, c| tmf_paths::child_ci(&p, c)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatars_come_from_the_game_data_only() {
        let game = Path::new("game");
        let file = avatar_file(game, r"Skins\Avatars\Flags\other.dds").unwrap();
        assert!(file.starts_with(game.join("GameData")) && file.ends_with("other.dds"), "{file:?}");
        for bad in ["", r"C:\x.dds", r"..\x.dds", r"Skins\..\..\x.dds", r"\\server\share\x.dds", "/etc/x"] {
            assert_eq!(avatar_file(game, bad), None, "{bad}");
        }
    }
}
