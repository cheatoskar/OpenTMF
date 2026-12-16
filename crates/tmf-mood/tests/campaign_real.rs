//! Environment and mood of the older campaign tracks (class 0x24003000, sizes like `30x30` in the
//! decoration id, empty decoration in StarTrack) from the install, one track per environment.

#![cfg(feature = "read")]

use tmf_mood::Mood;
use tmf_mood::ident::ident_of_file;

#[test]
#[ignore = "needs the installed campaign tracks"]
fn older_campaign_headers_give_environment_and_mood() {
    let packs = tmf_paths::find_packs(None).expect("packs folder");
    let dir = tmf_paths::game_dir_of(&packs).join("GameData/Tracks/Campaigns");
    // (file, environment, decoration id as stored, mood)
    let cases = [
        ("United/Platform/White/PlatformA2", "Island", "Sunset", Mood::Sunset),
        ("United/Platform/White/PlatformA3", "Speed", "Sunset", Mood::Sunset),
        ("United/Race/Rally/Green/RallyB1", "Rally", "30x30", Mood::Day),
        ("United/Race/Rally/White/RallyA2", "Rally", "30x30", Mood::Day),
        ("United/Race/Rally/White/RallyA3", "Rally", "30x30Sunset", Mood::Sunset),
        ("United/Race/Snow/White/SnowA1", "Alpine", "Day", Mood::Day),
        ("United/Race/Bay/White/BayA2", "Bay", "Sunrise", Mood::Sunrise),
        ("United/Race/Coast/White/CoastA2", "Coast", "Sunrise", Mood::Sunrise),
        ("United/Race/Island/Blue/IslandC1", "Island", "Day", Mood::Day),
        ("StarTrack/Bay/White/StarBayA2", "Bay", "", Mood::Day),
        ("StarTrack/Rally/White/StarRallyA2", "Rally", "", Mood::Day),
    ];
    for (file, env, deco, mood) in cases {
        let bytes = std::fs::read(dir.join(format!("{file}.Challenge.Gbx"))).unwrap();
        let id = ident_of_file(&bytes).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!((id.environment.as_str(), id.decoration.as_str()), (env, deco), "{file}");
        assert_eq!(Mood::from_decoration(&id.decoration), Some(mood), "{file}");
    }
}
