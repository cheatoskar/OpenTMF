//! The program without mods has none in it: looked for in what it is linked from and in the finished file.

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

mod words;

/// Crates of this repository the original is made of.
const ORIGINAL: &[&str] = &[
    "tmf-account",
    "tmf-audio",
    "tmf-bink",
    "tmf-client",
    "tmf-collide",
    "tmf-devwin",
    "tmf-editor",
    "tmf-editor-app",
    "tmf-fx",
    "tmf-gbx",
    "tmf-library",
    "tmf-lightmap",
    "tmf-media",
    "tmf-menu",
    "tmf-mood",
    "tmf-mp",
    "tmf-net",
    "tmf-pak",
    "tmf-paths",
    "tmf-physics",
    "tmf-physics-sys",
    "tmf-render",
    "tmf-replay",
    "tmf-rules",
    "tmf-scene",
    "tmf-shell",
    "tmf-skin",
    "tmf-tmx",
    "tmf-ui",
    "tmf-video",
];

/// Crates of the mods that are still linked: which one, who may ask for it, and why. Shorter is better; whoever adds a
/// line here lets mods into the original.
const STILL_THERE: [(&str, &[&str], &str); 4] = [
    ("tmf-modes", &["tmf-client", "tmf-editor-app", "tmf-mp", "tmf-place", "tmf-track3d", "tmf-ui"], "The network format and the settings file name modes and their options, which the original has to read and leave alone."),
    ("tmf-track3d", &["tmf-client", "tmf-editor-app", "tmf-mp"], "The server reads a track's own blocks before it takes the track, and the editor has its code for own blocks and tunnels in the same modules as the original's tools."),
    ("tmf-place", &["tmf-editor-app"], "Placing objects freely runs through the editor's tools; without `mods` it is never created."),
    ("tmf-shaderpack", &["tmf-audio", "tmf-render"], "The renderer's uniforms and the weather sounds are declared with its types; without `mods` no pack is ever loaded."),
];

/// Who asks for which crate of this repository, as `cargo tree` says for this package alone.
fn edges() -> BTreeMap<String, BTreeSet<String>> {
    let out = Command::new(env!("CARGO"))
        .args(["tree", "--offline", "-p", "tmf-client", "-e", "normal", "--features", "fv", "--prefix", "depth", "--format", " {p}"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let text = String::from_utf8(out.stdout).unwrap();
    let (mut above, mut all) = (Vec::<String>::new(), BTreeMap::<String, BTreeSet<String>>::new());
    for line in text.lines() {
        let Some((depth, rest)) = line.split_once(' ') else { continue };
        let name = rest.split(' ').next().unwrap().to_string();
        above.truncate(depth.parse().unwrap());
        if name.starts_with("tmf-") || name.starts_with("opentmf-") {
            all.entry(name.clone()).or_default().extend(above.last().cloned());
        }
        above.push(name);
    }
    all
}

#[test]
fn no_crate_of_the_mods_is_linked_unnoticed() {
    let all = edges();
    assert!(all.len() > 20, "{all:?}");
    for (name, from) in &all {
        if ORIGINAL.contains(&name.as_str()) {
            continue;
        }
        let Some((_, may, _)) = STILL_THERE.iter().find(|e| e.0 == name) else {
            panic!("{name} is new in the original, asked for by {from:?}: a crate of the original belongs in ORIGINAL, one of the mods behind the feature `mods`");
        };
        let more: Vec<_> = from.iter().filter(|f| !may.contains(&f.as_str())).collect();
        assert!(more.is_empty(), "{name} belongs to the mods and is now used by {more:?} too");
    }
    for (name, may, why) in STILL_THERE {
        let from = all.get(name).unwrap_or_else(|| panic!("{name} is gone from the original: take it off the list"));
        assert!(may.iter().all(|m| from.contains(*m)) && !why.is_empty(), "{name}: fewer crates use it now, shorten the list: {from:?}");
    }
}

#[test]
fn the_finished_program_has_no_words_of_the_mods() {
    let found = words::found(env!("CARGO_BIN_EXE_tmf-client"));
    assert!(found.is_empty(), "{found:?}");
}
