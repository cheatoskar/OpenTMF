//! The app is built from the client's source with its own list of dependencies, and no build on a PC notices what is
//! missing there.

/// Lines of one table, without comments, spaces and empty lines.
fn table<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    let lines = text.lines().map(str::trim).skip_while(|l| *l != name).skip(1);
    lines.take_while(|l| !l.starts_with('[')).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()
}

#[test]
fn the_app_has_what_the_client_needs() {
    let (client, app) = (include_str!("../../tmf-client-mods/Cargo.toml"), include_str!("../Cargo.toml"));
    let (client, app) = (table(client, "[dependencies]"), table(app, "[target.'cfg(target_os = \"android\")'.dependencies]"));
    assert!(client.len() > 30 && app.len() > 30, "{} and {} lines", client.len(), app.len());
    let missing: Vec<_> = client.iter().filter(|l| !app.contains(l) && !l.starts_with("winit =")).collect();
    assert!(missing.is_empty(), "crates/tmf-android/Cargo.toml: {missing:#?}");
}
