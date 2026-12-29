//! Words that only the code of the mods brings into a program: looked for in both, so that none is misspelt.

pub const WORDS: [&str; 9] = [
    "TMF_EXPERIMENT",
    "TMF_REPLAY_PLAYER",
    "TMF_PLUGIN_SCRIPT",
    "TMF_PORTALS",
    "TMF_TRACK3D",
    // The plugin host and what it looks for in a foreign library.
    "profile.json",
    "otmf_plugin_init",
    // A track of the add-ons, and the shader of "Improved visuals".
    "OpenTMF Moving Parts",
    "imp_shadow_car",
];

pub fn found(program: &str) -> Vec<&'static str> {
    let bytes = std::fs::read(program).unwrap();
    let has = |w: &str| bytes.windows(w.len()).any(|b| b == w.as_bytes());
    assert!(has("TMF_DATA_DIR"), "words are found at all");
    WORDS.into_iter().filter(|w| has(w)).collect()
}
