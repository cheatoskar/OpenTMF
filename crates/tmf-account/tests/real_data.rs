//! Reads the real install and profiles at run time (nothing is copied) and prints only counts and yes/no values,
//! never a name, login or key. `cargo test --release -p tmf-account -- --ignored --nocapture`

#[test]
#[ignore]
fn real_install_status() {
    let packs = tmf_paths::find_packs(None).expect("no Packs folder found");
    let game = tmf_paths::game_dir_of(&packs);
    let users = tmf_paths::user_dirs_for(Some(&packs));
    let (ent, list) = tmf_account::load(&game, &users, &[]);
    let install = tmf_account::install::read(&game);
    eprintln!(
        "install kind: {:?}, distro present: {}",
        install.kind,
        install.distro.is_some()
    );
    eprintln!("entitlement: {:?} ({:?})", ent.edition, ent.basis);
    eprintln!(
        "profiles: {} (variants {}, unreadable {}), with login {}, online linked {}",
        list.len(),
        list.iter().filter(|e| e.profile.variant).count(),
        list.iter().filter(|e| !e.profile.readable).count(),
        list.iter().filter(|e| e.login_present()).count(),
        list.iter().filter(|e| e.online_linked()).count(),
    );
    for (i, e) in list.iter().enumerate() {
        eprintln!(
            "  #{i}: login chars {:?}, support key {}",
            e.profile.login.as_ref().map(tmf_account::Secret::len),
            e.profile.support_key
        );
    }
    assert!(!list.is_empty(), "no original profiles found");
}
