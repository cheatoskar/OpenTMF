//! Tests with the real game data. Run only with `--ignored`; folder via `TMF_PACKS_DIR`
//! (default: `C:\Program Files (x86)\TmUnitedForever\Packs`). No game data is written
//! into the repo.

use tmf_gbx::feedback::decode_bitmap;
use tmf_gbx::image::decode_image;
use tmf_gbx::{BitmapLoader, Error, PathCatalog};
use tmf_pak::classes::ids;
use tmf_pak::{FileRef, PackSet, PayloadStream};

fn packs() -> PackSet {
    let dir = tmf_paths::find_packs(None).expect("game install: set TMF_PACKS");
    PackSet::open(dir).expect("open packs")
}

/// Encrypted bitmaps over 256 bytes need feedback: decoded with feedback they give
/// a valid file, without feedback bytes 256..264 differ.
#[test]
#[ignore = "needs game data"]
fn bitmap_feedback_matters_and_works() {
    let set = packs();
    let (mut checked, mut plain_broken) = (0, 0);
    for e in set.find_by_class(ids::CPLUG_BITMAP) {
        if !e.desc.is_encrypted() || e.desc.uncompressed_size <= 256 {
            continue;
        }
        let plain = set.read_ref(e.file_ref).unwrap();
        match decode_bitmap(set.open_stream_ref(e.file_ref).unwrap()) {
            Ok(info) => {
                assert_eq!(info.bytes.len(), plain.len());
                let end = plain.len().min(264);
                assert_ne!(info.bytes[256..end], plain[256..end], "{}", e.path);
                assert_eq!(info.bytes[end..], plain[end..], "{}", e.path);
                assert!(info.feedback_count >= 1);
                checked += 1;
                // Cross-check: the same file decrypted without feedback is usually broken
                // (e.g. for 257-byte files the end of 0xFACADE01 lies in byte 256).
                if decode_bitmap(PayloadStream::decoded(plain)).is_err() {
                    plain_broken += 1;
                }
            }
            Err(Error::NoImage(_)) => {}
            Err(err) => panic!("{}: {err}", e.path),
        }
    }
    eprintln!(
        "{checked} bitmaps checked with feedback, of which {plain_broken} unreadable without feedback"
    );
    assert!(checked > 0 && plain_broken > 0);
}

/// Acceptance: load at least 95 % of the Stadium bitmaps that have an image file.
#[test]
#[ignore = "needs game data"]
fn stadium_bitmaps_load() {
    let set = packs();
    let catalog = PathCatalog::build(&set);
    let loader = BitmapLoader::with_catalog(&set, catalog);
    let pi = set
        .packs()
        .iter()
        .position(|p| p.name() == "Stadium")
        .unwrap();
    let (mut ok, mut no_image, mut total) = (0, 0, 0);
    for (fi, f) in set.packs()[pi].files.iter().enumerate() {
        if f.class_id != ids::CPLUG_BITMAP {
            continue;
        }
        total += 1;
        let r = loader
            .resolve_ref(
                FileRef {
                    pack: pi,
                    index: fi,
                },
                None,
            )
            .and_then(|rb| decode_image(&set.read_located(&rb.image)?));
        match r {
            Ok(img) => {
                assert!(!img.mips.is_empty() && img.width > 0 && img.height > 0);
                ok += 1;
            }
            Err(Error::NoImage(_)) => no_image += 1,
            Err(e) => eprintln!("{}: {e}", f.path),
        }
    }
    eprintln!("{ok} of {total} loaded, {no_image} without image file (procedural/render target)");
    assert!(ok as f64 >= 0.95 * (total - no_image) as f64);
}

/// A loosely read GBX can also be parsed via `PayloadStream::decoded`.
#[test]
#[ignore = "needs game data"]
fn decoded_stream_parses_plain_bitmap() {
    let set = packs();
    let e = set
        .find_by_class(ids::CPLUG_BITMAP)
        .into_iter()
        .find(|e| e.desc.uncompressed_size < 256)
        .unwrap();
    let bytes = set.read_ref(e.file_ref).unwrap();
    let info = decode_bitmap(PayloadStream::decoded(bytes)).unwrap();
    assert_eq!(info.class_id, ids::CPLUG_BITMAP);
}
