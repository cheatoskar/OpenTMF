//! The counterpart of tmf-client's tests/original.rs.

#[path = "../../tmf-client/tests/words/mod.rs"]
mod words;

#[test]
fn the_words_looked_for_in_the_original_are_those_of_the_mods() {
    assert_eq!(words::found(env!("CARGO_BIN_EXE_tmf-client-mods")), words::WORDS);
}
