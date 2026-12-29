//! Both programs are built from one source with a list of dependencies each.

/// Lines of one table, without comments, spaces and empty lines.
fn table<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let lines = text.lines().map(str::trim).skip_while(|l| *l != name).skip(1);
    lines.take_while(|l| !l.starts_with('[')).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}

#[test]
fn both_programs_have_the_same_dependencies_but_for_the_mods() {
    let (client, mods) = (include_str!("../../tmf-client/Cargo.toml"), include_str!("../Cargo.toml"));
    for name in ["[dependencies]", "[target.'cfg(unix)'.dependencies]", "[target.'cfg(windows)'.dependencies]", "[dev-dependencies]", "[build-dependencies]"] {
        let (client, mods) = (table(client, name), table(mods, name));
        assert!(!client.is_empty() && client.iter().all(|l| mods.contains(l)), "{name}: {client:#?} {mods:#?}");
        let more: Vec<_> = mods.iter().filter(|l| !client.contains(l)).map(|l| l.split(' ').next().unwrap()).collect();
        let want: &[&str] = if name == "[dependencies]" { &["tmf-plugins", "tmf-place", "tmf-kart", "serde_json"] } else { &[] };
        assert_eq!(more, want, "{name}");
    }
    let features = |t| table(t, "[features]").into_iter().find(|l| l.starts_with("fv =")).unwrap();
    assert_eq!(features(client), features(mods));
}
