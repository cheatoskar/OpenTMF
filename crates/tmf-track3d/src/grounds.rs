//! Pictures of the grounds a track can lie on instead of the lawn. Own work, computed by `scripts/make_grounds.py`.

use tmf_scene::Ground;

/// Start of the texture paths; no game file lies there.
const PREFIX: &str = "OpenTMF\\Ground\\";

/// Every ground is two pictures laid by world position, mixed by a third.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Near,
    Far,
    Mix,
}

/// Metres that the near picture, the far one and the mix cover. No two have a common multiple anywhere near. `None`: the
/// game's own lawn.
pub fn widths(g: Ground) -> Option<[f32; 3]> {
    match g {
        Ground::Grass => None,
        Ground::Asphalt => Some([7.0, 43.0, 619.0]),
        Ground::Sand => Some([11.0, 71.0, 619.0]),
        Ground::Moon => Some([23.0, 241.0, 619.0]),
    }
}

pub fn path(g: Ground, layer: Layer) -> String {
    match layer {
        Layer::Near => format!("{PREFIX}{}-near", g.name()),
        Layer::Far => format!("{PREFIX}{}-far", g.name()),
        Layer::Mix => format!("{PREFIX}mix"),
    }
}

/// The picture behind one of the paths above as RGBA8; `None` for every other path.
pub fn picture(path: &str) -> Option<Result<(u32, u32, Vec<u8>), String>> {
    let bytes: &[u8] = match path.strip_prefix(PREFIX)? {
        "asphalt-near" => include_bytes!("../assets/grounds/asphalt-near.jpg"),
        "asphalt-far" => include_bytes!("../assets/grounds/asphalt-far.jpg"),
        "sand-near" => include_bytes!("../assets/grounds/sand-near.jpg"),
        "sand-far" => include_bytes!("../assets/grounds/sand-far.jpg"),
        "moon-near" => include_bytes!("../assets/grounds/moon-near.jpg"),
        "moon-far" => include_bytes!("../assets/grounds/moon-far.jpg"),
        "mix" => include_bytes!("../assets/grounds/mix.png"),
        other => return Some(Err(format!("no ground picture `{other}`"))),
    };
    Some(image::load_from_memory(bytes).map(|i| i.to_rgba8()).map(|i| (i.width(), i.height(), i.into_raw())).map_err(|e| e.to_string()))
}
