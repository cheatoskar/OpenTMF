//! The example track on the Mods page: one file from a release of this project, fetched only when the player asks for it
//! and taken in like any other shared 3D track. The file is not part of the source code.

use std::path::Path;
use std::sync::mpsc::{Receiver, channel};

use tmf_update::release::{self, DOWNLOAD_PREFIX, Source};
use tmf_update::{net::Client, sums};

/// A release asset, pinned: what does not match is thrown away.
struct Asset {
    /// Below [`DOWNLOAD_PREFIX`]: tag and file name.
    file: &'static str,
    size: u64,
    sha256: &'static str,
}

/// `None` until the asset is published; the line on the page stays hidden as long.
const ASSET: Option<Asset> = None;

pub const NAME: &str = "South Garda";
/// CC BY 4.0 asks for title, author, source, licence and what was changed. The same stands in THIRD_PARTY_LICENSES.md.
pub const CREDIT: &str = "\"Race track/Karting Track based on South Garda\" by Mauro3D (https://sketchfab.com/maurogsw), \
https://sketchfab.com/3d-models/race-trackkarting-track-based-on-south-garda-32c21042ba144ce9bd2822a88d5b54ec, \
licensed under CC BY 4.0 (http://creativecommons.org/licenses/by/4.0/). \
Changed: start, checkpoints, item boxes and surfaces added; scaled.";

/// Add-ons whose card names the track.
pub const CARDS: [&str; 2] = ["kart", "track3d"];

#[derive(Default)]
pub enum Example {
    #[default]
    Hidden,
    Offered,
    Loading(Receiver<Result<(), String>>),
    Here,
    Failed(String),
}

impl Example {
    pub fn new(shot: bool) -> Example {
        if ASSET.is_none() || shot {
            return Example::Hidden;
        }
        let here = tmf_paths::tracks3d_dir().is_some_and(|d| tmf_track3d::library::list(&d).iter().any(|e| is_it(e.credit.as_deref())));
        if here { Example::Here } else { Example::Offered }
    }

    pub fn is_shown(&self) -> bool {
        !matches!(self, Example::Hidden)
    }

    pub fn get(&mut self) {
        let (Some(asset), Some(root)) = (ASSET, tmf_paths::tracks3d_dir()) else { return };
        let (tx, rx) = channel();
        std::thread::spawn(move || _ = tx.send(fetch(&asset, &root)));
        *self = Example::Loading(rx);
    }

    pub fn poll(&mut self) {
        if let Example::Loading(rx) = self
            && let Ok(done) = rx.try_recv()
        {
            *self = done.map_or_else(Example::Failed, |()| Example::Here);
        }
    }
}

fn is_it(credit: Option<&str>) -> bool {
    credit.is_some_and(|c| c.contains("Mauro3D") && c.contains(NAME))
}

fn fetch(asset: &Asset, root: &Path) -> Result<(), String> {
    let url = release::pinned(&format!("{DOWNLOAD_PREFIX}{}", asset.file), DOWNLOAD_PREFIX).ok_or("refused URL")?;
    let file = std::env::temp_dir().join(format!("opentmf-example-{}.{}", std::process::id(), tmf_track3d::library::EXTENSION));
    let _ = std::fs::remove_file(&file);
    let client = Client { user_agent: crate::update::USER_AGENT, source: Source::github() };
    let done = client.download(&url, asset.size, asset.size, &file, &|_, _| {}).and_then(|()| take_in(&file, asset, root));
    let _ = std::fs::remove_file(&file);
    done
}

/// Nothing of the file is read before its checksum is right.
fn take_in(file: &Path, asset: &Asset, root: &Path) -> Result<(), String> {
    let got = sums::sha256_file(file).map_err(|e| e.to_string())?;
    if !sums::hex(&got).eq_ignore_ascii_case(asset.sha256) {
        return Err("the file is not the one expected".into());
    }
    tmf_track3d::library::receive(root, file).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_credit_names_all_the_licence_asks_for() {
        for part in ["Race track/Karting Track based on South Garda", "Mauro3D", "https://sketchfab.com/maurogsw", "https://sketchfab.com/3d-models/", "http://creativecommons.org/licenses/by/4.0/", "Changed: start, checkpoints, item boxes and surfaces added; scaled"] {
            assert!(CREDIT.contains(part), "{part}");
        }
        assert!(is_it(Some(CREDIT)) && !is_it(Some("by somebody")) && !is_it(None));
        assert!(CARDS.iter().all(|c| tmf_ui::addons::find(c).is_some()));
    }

    #[test]
    fn a_published_asset_is_fully_pinned() {
        if let Some(a) = ASSET {
            assert!(release::pinned(&format!("{DOWNLOAD_PREFIX}{}", a.file), DOWNLOAD_PREFIX).is_some());
            assert!(a.size > 0 && a.sha256.len() == 64 && a.sha256.bytes().all(|b| b.is_ascii_hexdigit()));
        }
    }

    #[test]
    fn another_file_is_not_taken_in() {
        let dir = std::env::temp_dir().join(format!("opentmf-example-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("x.otm3d");
        std::fs::write(&file, b"something else").unwrap();
        let asset = Asset { file: "v1/x.otm3d", size: 14, sha256: "00" };
        assert!(take_in(&file, &asset, &dir.join("tracks")).unwrap_err().contains("not the one expected"));
        assert!(!dir.join("tracks").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
