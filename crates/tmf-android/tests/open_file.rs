//! "Open with": type by content and the name of the copy (plain Rust, tested on the host).

#[path = "../src/open_file.rs"]
#[allow(dead_code)]
mod open_file;

use open_file::{Kind, file_name, kind, store};

fn header(version: u16, class: u32) -> Vec<u8> {
    let mut v = b"GBX".to_vec();
    v.extend_from_slice(&version.to_le_bytes());
    v.extend_from_slice(if version >= 4 { b"BUCR" } else { b"BUC" });
    v.extend_from_slice(&class.to_le_bytes());
    v.extend_from_slice(&[0; 16]);
    v
}

#[test]
fn kind_comes_from_the_class_id() {
    assert_eq!(kind(&header(6, 0x0304_3000)), Some(Kind::Challenge));
    assert_eq!(kind(&header(6, 0x0309_3000)), Some(Kind::Replay));
    assert_eq!(kind(&header(5, 0x2400_3000)), Some(Kind::Challenge));
    assert_eq!(kind(&header(3, 0x2407_E000)), Some(Kind::Replay));
    // Ghost, skin package, other files: not opened.
    assert_eq!(kind(&header(6, 0x0309_2000)), None);
    assert_eq!(kind(b"PK\x03\x04 a zip"), None);
    assert_eq!(kind(b"GBX"), None);
    assert_eq!(kind(&header(7, 0x0304_3000)), None);
}

#[test]
fn copy_name_follows_the_content_not_the_sender() {
    assert_eq!(file_name(Some("C15-Speed_4869.Replay.Gbx"), Kind::Replay), "C15-Speed_4869.Replay.Gbx");
    assert_eq!(file_name(Some("A01-Race.Challenge.Gbx"), Kind::Challenge), "A01-Race.Challenge.Gbx");
    assert_eq!(file_name(Some("Karj Short 160.Map.Gbx"), Kind::Challenge), "Karj Short 160.Challenge.Gbx");
    // A replay renamed by the sender must not be driven (the client looks for ".challenge" in the name).
    assert_eq!(file_name(Some("x.Challenge (1).Gbx"), Kind::Replay), "x_Challenge (1).Replay.Gbx");
    assert_eq!(file_name(Some("../../etc/a.gbx"), Kind::Replay), "a.Replay.Gbx");
    assert_eq!(file_name(Some("dir\\b:c?.GBX"), Kind::Challenge), "b_c.Challenge.Gbx");
    assert_eq!(file_name(None, Kind::Replay), "Datei.Replay.Gbx");
    assert_eq!(file_name(Some("1234"), Kind::Challenge), "1234.Challenge.Gbx");
    assert_eq!(file_name(Some(".gbx"), Kind::Challenge), "Datei.Challenge.Gbx");
    assert_eq!(file_name(Some("Größe.Replay.Gbx"), Kind::Replay), "Größe.Replay.Gbx");
    assert_eq!(file_name(Some(&"ä".repeat(300)), Kind::Replay).chars().count(), 100 + ".Replay.Gbx".len());
}

#[test]
fn store_writes_tracks_and_replays_only() {
    let dir = std::env::temp_dir().join(format!("tmf-open-{}", std::process::id()));
    let replay = header(6, 0x0309_3000);
    let p = store(&dir, Some("download"), &replay).unwrap();
    assert_eq!(p, dir.join("download.Replay.Gbx"));
    assert_eq!(std::fs::read(&p).unwrap(), replay);
    assert!(store(&dir, Some("bild.png"), b"\x89PNG").is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Real files: `cargo test --release -p tmf-android -- --ignored` (C15 replay from testdata or `TMF_TESTDATA`, a
/// campaign track from the install or `TMF_PACKS`).
#[test]
#[ignore]
fn real_files() {
    let testdata = std::env::var("TMF_TESTDATA").unwrap_or_else(|_| concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata").into());
    let replay = std::path::Path::new(&testdata).join("C15-Speed_4869.Replay.Gbx");
    assert_eq!(kind(&std::fs::read(replay).unwrap()), Some(Kind::Replay));
    let packs = std::env::var("TMF_PACKS").unwrap_or_else(|_| "C:/Program Files (x86)/TmUnitedForever/Packs".into());
    let dir = std::path::Path::new(&packs).join("../GameData/Tracks/Campaigns/Nations/White");
    let track = std::fs::read_dir(&dir).unwrap().flatten().find(|e| e.file_name().to_string_lossy().ends_with(".Challenge.Gbx")).unwrap();
    assert_eq!(kind(&std::fs::read(track.path()).unwrap()), Some(Kind::Challenge));
}
