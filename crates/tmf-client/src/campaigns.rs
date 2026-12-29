//! Campaigns in folders ([`tmf_library::campaign_folders`]): the player's, those of extensions and the ones that come with
//! OpenTMF. Their tracks are played as the campaign says, and what is driven in one is kept apart from records and medals,
//! in a folder of its own beside the profile's records.

use std::path::{Path, PathBuf};

use tmf_library::campaign_folders;
pub use tmf_library::campaign_folders::Campaign;
use tmf_mp::game::{Play, clash};
use tmf_modes::options::RaceModes;
use tmf_ui::addons::Addons;

use crate::records::RecordStore;

/// A race of a campaign.
#[derive(Clone, Debug, PartialEq)]
pub struct Race {
    /// [`Campaign::id`].
    pub campaign: String,
    pub track: PathBuf,
    pub play: RaceModes,
    /// [`Campaign::players`].
    pub players: usize,
    pub last: bool,
}

impl Race {
    pub fn of(c: &Campaign, track: &Path) -> Option<Race> {
        let t = c.track(track)?;
        Some(Race { campaign: c.id.clone(), track: t.file.clone(), play: t.play.clone(), players: c.players, last: c.next(track).is_none() })
    }

    /// Its modes that work for its players; like those of a track they need no add-on.
    pub fn modes(&self) -> impl Iterator<Item = &str> {
        let play = if self.players > 1 { Play::Race } else { Play::Alone };
        self.play.modes.iter().map(String::as_str).filter(move |m| clash(play, m).is_none())
    }
}

/// Where the best times of a campaign are.
pub fn records(own: &RecordStore, id: &str) -> RecordStore {
    RecordStore::new(own.dir().map(|d| d.join("campaigns").join(id)))
}

macro_rules! shipped {
    ($dir:literal, $($name:literal),+ $(,)?) => { &[$(($name, include_bytes!(concat!("../assets/campaigns/", $dir, "/", $name)))),+] };
}
type Files = &'static [(&'static str, &'static [u8])];
/// By their folders.
static SHIPPED: [(&str, Files); 2] = [("opentmf-portals", PORTALS), ("opentmf-portals-coop", PORTALS_COOP)];
static PORTALS_COOP: Files = shipped!["portal-coop", "campaign.toml", "1.Challenge.Gbx", "2.Challenge.Gbx"];
static PORTALS: Files = shipped![
    "portal",
    "campaign.toml",
    "1.Challenge.Gbx",
    "2.Challenge.Gbx",
    "3.Challenge.Gbx",
    "4.Challenge.Gbx",
    "5.Challenge.Gbx",
    "6.Challenge.Gbx",
    "7.Challenge.Gbx",
    "8.Challenge.Gbx",
    "9.Challenge.Gbx",
    "10.Challenge.Gbx",
    "11.Challenge.Gbx",
    "12.Challenge.Gbx",
    "13.Challenge.Gbx",
];

/// Puts the campaigns that come with OpenTMF into their folders, or brings them up to date.
fn unpack(root: &Path) -> std::io::Result<()> {
    for (dir, name, bytes) in SHIPPED.iter().flat_map(|(dir, files)| files.iter().map(move |(n, b)| (root.join(dir), n, b))) {
        let file = dir.join(name);
        if std::fs::read(&file).is_ok_and(|have| have == *bytes) {
            continue;
        }
        std::fs::create_dir_all(&dir)?;
        std::fs::write(file, bytes)?;
    }
    Ok(())
}

fn is_shipped(c: &Campaign) -> bool {
    tmf_paths::own_campaigns_dir().is_some_and(|own| SHIPPED.iter().any(|(dir, _)| c.dir == own.join(dir)))
}

/// The folders of the extensions that are not switched off.
fn of_extensions() -> Vec<(String, PathBuf)> {
    if tmf_plugins::packages::all().forced_off {
        return Vec::new();
    }
    let off: Vec<String> = tmf_plugins::packages::installed().into_iter().filter(|p| !p.on && p.note.is_empty()).map(|p| p.id).collect();
    let found = tmf_paths::plugins_dir().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten();
    let named = found.filter_map(|e| Some((e.file_name().into_string().ok()?, e.path().join("campaigns"))));
    named.filter(|(id, dir)| dir.is_dir() && !off.contains(id)).collect()
}

/// All campaigns as they are on the disk now, those that come with OpenTMF only while their add-on is on. What cannot be
/// read is reported and left out.
pub fn load(addons: &Addons) -> Vec<Campaign> {
    let portals = addons.has("portal");
    let mut roots = of_extensions();
    if let Some(own) = tmf_paths::own_campaigns_dir() {
        if portals && let Err(e) = unpack(&own) {
            eprintln!("The campaigns of OpenTMF cannot be written: {e}");
        }
        roots.push((String::new(), own));
    }
    let (mut campaigns, broken) = campaign_folders::list(&roots);
    campaigns.retain(|c| portals || !is_shipped(c));
    for b in broken {
        eprintln!("Campaign \"{}\": {}", b.folder, b.why);
    }
    for c in &campaigns {
        c.missing.iter().for_each(|t| eprintln!("Campaign \"{}\": the track {t} is missing", c.name));
    }
    campaigns
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("opentmf-campaigns-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn the_shipped_campaigns_are_whole_and_repaired() {
        let root = folder("shipped");
        unpack(&root).unwrap();
        let c = Campaign::load("", &root.join("opentmf-portals")).unwrap();
        assert!(c.missing.is_empty(), "{:?}", c.missing);
        assert_eq!(c.tracks.len() + 1, PORTALS.len());
        use tmf_library::campaign_folders::Difficulty::{self, Blue, Green, White};
        let colours: Vec<Difficulty> = c.tracks.iter().map(|t| t.difficulty).collect();
        assert_eq!(colours, [[White; 9].as_slice(), &[Green, Green, Blue, Blue]].concat());
        for t in &c.tracks {
            assert!(crate::course::brings_modes(&t.file), "{}", t.file.display());
            assert!(crate::catalog::header_medals(&t.file).unwrap().author.is_some());
        }
        let race = Race::of(&c, &c.tracks[0].file).unwrap();
        assert!(!race.last && race.modes().any(|m| m == "portal"));
        assert!(Race::of(&c, &c.tracks.last().unwrap().file).unwrap().last);
        assert_eq!(Race::of(&c, Path::new("elsewhere")), None);
        let two = Campaign::load("", &root.join("opentmf-portals-coop")).unwrap();
        assert_eq!((two.missing.len(), two.tracks.len(), two.players, two.name_in("de")), (0, 2, 2, "Portale Koop"));
        for t in &two.tracks {
            let race = Race::of(&two, &t.file).unwrap();
            assert_eq!(race.modes().collect::<Vec<_>>(), ["portal", "coop", "machines"]);
            assert_eq!(race.play.options.coop.help_after, 0, "no way round the other player");
            assert!(crate::catalog::header_medals(&t.file).unwrap().author.is_some());
        }
        std::fs::write(root.join("opentmf-portals").join("campaign.toml"), "x").unwrap();
        unpack(&root).unwrap();
        assert!(Campaign::load("", &root.join("opentmf-portals")).is_ok());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn times_of_a_campaign_are_no_records() {
        let root = folder("times");
        let own = RecordStore::new(Some(root.clone()));
        let (a, b) = (records(&own, "a-1"), records(&own, "b-1"));
        let best = tmf_rules::PersonalBest { medal: tmf_rules::Medal::Gold, ..Default::default() };
        a.save("SomeTrack", &best).unwrap();
        assert_eq!(a.load("SomeTrack").medal, tmf_rules::Medal::Gold);
        for other in [&own, &b] {
            assert_eq!(other.load("SomeTrack").medal, tmf_rules::Medal::None);
            assert!(other.scan().is_empty());
        }
        assert!(records(&RecordStore::disabled(), "a-1").dir().is_none(), "automated runs write nothing");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
