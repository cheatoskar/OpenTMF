//! Campaigns in folders ([`crate::campaigns`]) on the campaign list (`FrameSoloCampaign`), the track page (`FrameSolo`) and
//! the race result (`FrameDialogChallengeResult`) of the original.

use super::*;
use crate::campaigns::Race;
use crate::campaigns::Campaign;
use tmf_modes::options::RaceModes;

impl MenuFront {
    /// Their cards, after the game's campaigns and those of the player's `Tracks\Campaigns`.
    pub(super) fn own_entries(&self) -> impl Iterator<Item = screens::CampaignEntry> {
        // What such a campaign sets belongs to its own races, not to a match on this screen.
        self.own_campaigns.iter().flatten().filter(|_| !self.split_pick && !self.hotseat_pick).map(|c| screens::CampaignEntry {
            folder: c.id.clone(),
            name: c.name_in(&self.lang).to_string(),
            icon: "Custom",
            file: Some(c.dir.clone()),
        })
    }

    /// [`Self::medal_total_before`] over the campaign of the race.
    pub(super) fn campaign_total_before(&self, c: &Race, track: Option<&Path>, old: u8, catalog: &Catalog) -> u32 {
        let files: Vec<PathBuf> = self.own_campaigns.iter().flatten().filter(|o| o.id == c.campaign).flat_map(|o| &o.tracks).map(|t| t.file.clone()).collect();
        let maps = track_files_of(&files);
        let medals = catalog.medals_in(&c.campaign, &maps.iter().collect::<Vec<_>>());
        maps.iter().zip(medals).map(|(m, now)| if Some(m.file.path()) == track { u32::from(old) } else { now as u32 }).sum()
    }

    /// The campaign says how it is played: nothing is asked. Only who plays, if it is for several.
    pub(super) fn start_campaign_track(&mut self, race: Race, catalog: &Catalog) -> Vec<Request> {
        if !self.entitlement.allows_mode(&track_mode(&race.track)) {
            self.show_race_only_note();
            return Vec::new();
        }
        if race.players > 1 {
            self.split_seats.resize(self.split_seats.len().max(race.players), None);
            self.split_profiles.resize(self.split_seats.len(), None);
            self.split_waiting.resize(self.split_seats.len(), None);
            self.split_track = Some(race);
            self.open_split_setup(catalog);
            return Vec::new();
        }
        self.ask_after_load = None;
        self.active_ghosts.clear();
        self.raced = true;
        self.sounds.push(UiSound::StartChallenge);
        vec![Request::PlayCampaign(race)]
    }

    /// Mode and add-ons of the split screen page. A track of a campaign brings its own, which are not kept for other matches.
    pub(super) fn split_play(&self) -> (crate::split_mode::Settings, RaceModes) {
        match &self.split_track {
            Some(r) => (crate::split_mode::Settings { mode: crate::split_mode::Mode::Race, ..self.split_mode }, r.play.clone()),
            None => (self.split_mode, self.race_modes.split.clone()),
        }
    }

    /// The add-ons that take part in it.
    pub(super) fn split_extra(&self) -> Vec<&'static str> {
        match &self.split_track {
            Some(r) => r.modes().filter_map(|m| tmf_modes::objects::MODES.into_iter().find(|n| *n == m)).collect(),
            None => crate::experiment::picked(&self.addons, &self.race_modes.split, self.split_mode.mode.play()),
        }
    }

    /// "Start" on the split screen page that a track of a campaign opened. The way out of the race leads to the track's page.
    pub(super) fn start_split_track(&mut self) -> Option<Vec<Request>> {
        let setup = self.split_setup();
        let race = self.split_track.take()?;
        self.save_party();
        self.nav.stack.pop();
        self.raced = true;
        self.sounds.push(UiSound::StartChallenge);
        Some(vec![Request::SplitCampaign { race, setup }])
    }

    /// The track after the one of the race; the campaign's page goes along.
    pub(super) fn next_in_campaign(&mut self) -> Option<Race> {
        let now = self.campaign_race.as_ref()?;
        let c = self.own_campaigns.iter().flatten().find(|c| c.id == now.campaign)?;
        let next = c.next(&now.track)?;
        let at = c.group(next.difficulty).position(|t| t.file == next.file)?;
        let race = Race::of(c, &next.file);
        (self.group, self.group_open) = (next.difficulty as usize, true);
        (self.solo_page, self.solo_sel) = (at / PAGE, Some(at % PAGE));
        race
    }

    /// Every race says whether it is one of a campaign.
    pub fn set_campaign_race(&mut self, race: Option<Race>) {
        self.campaign_race = race;
    }

    /// The campaign page is that of campaign `id`.
    pub(super) fn shows_campaign(&self, id: &str) -> bool {
        self.nav.current() == "FrameSolo" && self.data.as_ref().is_some_and(|d| self.chosen_campaign(&campaigns_root(&d.game)).folder == id)
    }

    /// The next look at the campaigns reads their folders again.
    pub(super) fn forget_own_campaigns(&mut self) {
        for c in self.own_campaigns.take().into_iter().flatten() {
            self.tracks.retain(|key, _| !key.starts_with(&c.dir));
            self.group_maps.retain(|files, _| !files.iter().any(|f| f.starts_with(&c.dir)));
        }
    }

    /// The campaign in a folder behind a card.
    pub(super) fn own_campaign(&self, c: &screens::CampaignEntry) -> Option<&Campaign> {
        self.own_campaigns.iter().flatten().find(|o| c.file.as_ref() == Some(&o.dir) && c.folder == o.id)
    }

    /// Medals on tracks of campaign `c`.
    pub(super) fn medals_of(&self, c: &screens::CampaignEntry, maps: &[&tmf_library::MapEntry], catalog: &Catalog) -> Vec<tmf_rules::Medal> {
        self.own_campaign(c).map_or_else(|| catalog.medals(maps), |o| catalog.medals_in(&o.id, maps))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn started(catalog: &Catalog) -> MenuFront {
        let mut m = MenuFront::start(Some(tmf_paths::find_packs(None).expect("Packs folder")), "de".into(), Some("wait"), true);
        let end = Instant::now() + Duration::from_secs(120);
        while m.screen.is_none() {
            assert!(Instant::now() < end && m.error.is_none(), "{:?}", m.error);
            m.poll(catalog);
            std::thread::sleep(Duration::from_millis(20));
        }
        m.resize(1920, 1080);
        m
    }

    fn run(m: &mut MenuFront, steps: &str, catalog: &Catalog) -> Vec<Request> {
        m.script = super::super::parse_script(steps);
        let mut out = Vec::new();
        while !m.script.is_empty() {
            out.extend(m.step_script(catalog, false));
        }
        assert!(!m.script_failed, "{steps} on {}", m.nav.current());
        out
    }

    /// With `TMF_SHOTS=<folder>`: the page as the game draws it.
    fn shot(m: &mut MenuFront, name: &str) {
        let Some(dir) = std::env::var_os("TMF_SHOTS") else { return };
        m.dirty = true;
        let (mut list, textures) = m.draw().unwrap();
        list.textures = textures.to_vec();
        let img = tmf_menu::render::render(&tmf_menu::render::offscreen_gpu().unwrap(), &list).unwrap();
        tmf_menu::render::save_png(&img, &Path::new(&dir).join(name)).unwrap();
    }

    fn text(m: &MenuFront, id: &str) -> String {
        m.screen.as_ref().unwrap().runtime.texts.get(id).cloned().unwrap_or_default()
    }

    fn records() -> crate::records::RecordStore {
        crate::records::RecordStore::new(std::env::var_os("TMF_DATA_DIR").map(|d| PathBuf::from(d).join("records")))
    }

    /// A track alone starts at once. One for two opens the page of the split screen with two seats and the modes of the
    /// campaign, and "Start" there is the race; the way back leads to the page of the campaign.
    #[test]
    #[ignore = "needs the installed game and TMF_DATA_DIR, where the campaigns are written"]
    fn a_track_for_two_goes_through_the_split_screen_page() {
        assert!(std::env::var_os("TMF_DATA_DIR").is_some());
        let catalog = Catalog::empty();
        let mut m = started(&catalog);
        m.addons.set("portal", true);
        let root = campaigns_root(&m.data.as_ref().unwrap().game);
        m.profiles = ["Ada", "Bob"].map(|n| ProfileRow { name: n.into(), avatar: String::new() }).to_vec();
        m.split_restored = false;
        (m.split_seats, m.split_profiles) = (vec![None; 2], vec![None; 2]);
        let open = |m: &mut MenuFront, name: &str, group: usize, track: usize| {
            m.nav.stack.truncate(1);
            m.build(&catalog);
            run(m, "go:CardSolo", &catalog);
            let at = m.campaign_choices(&root).iter().position(|c| c.name == name).unwrap();
            m.campaign_page = at / screens::CAMPAIGN_PAGE;
            m.build(&catalog);
            run(m, &format!("go:GridCampaigns#{}", at % screens::CAMPAIGN_PAGE), &catalog);
            assert_eq!(m.nav.current(), "FrameSolo");
            m.on_action(MenuAction::SelectGroup(group), &catalog);
            // The first click chooses, the second one starts.
            assert!(m.on_action(MenuAction::StartTrack(track), &catalog).is_empty());
            shot(m, &format!("{name}.png"));
            m.on_action(MenuAction::StartTrack(track), &catalog)
        };
        match open(&mut m, "Portale", 1, 1).as_slice() {
            [Request::PlayCampaign(r)] => assert!(r.track.ends_with("11.Challenge.Gbx") && r.players == 1, "{r:?}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(m.nav.current(), "FrameSolo");

        let other_modes = m.race_modes.clone();
        for (group, file) in [(1, "1.Challenge.Gbx"), (2, "2.Challenge.Gbx")] {
            assert!(open(&mut m, "Portale Koop", group, 0).is_empty());
            assert_eq!((m.nav.current(), m.split_seats.len()), (SPLIT_FRAME, 2));
            m.split_profiles = vec![Some("Ada".into()), None];
            m.build(&catalog);
            shot(&mut m, &format!("split-{file}.png"));
            let mode = text(&m, "/EnumGameMode");
            for fixed in ["EnumGameMode", "EnumSplitExtra"] {
                assert!(m.control(SPLIT_FRAME, fixed, &catalog).is_empty() && m.picker.is_none());
            }
            assert_eq!(text(&m, "/EnumGameMode"), mode);
            assert!(m.control(SPLIT_FRAME, "CardOk", &catalog).is_empty(), "every player needs a profile");
            m.control(SPLIT_FRAME, "ButtonOk", &catalog);
            m.split_profiles[1] = Some("Bob".into());
            m.build(&catalog);
            // 3, 4 and 2 again.
            for n in [3, 4, 2] {
                m.control(SPLIT_FRAME, "EnumSplitPlayers", &catalog);
                assert_eq!(m.split_seats.len(), n);
                // Without gamepads there is a message about it.
                m.control(SPLIT_FRAME, "ButtonOk", &catalog);
            }
            let started = m.control(SPLIT_FRAME, "CardOk", &catalog);
            let [Request::SplitCampaign { race, setup }] = started.as_slice() else { panic!("{started:?}") };
            assert!(race.track.ends_with(file) && race.players == 2);
            assert_eq!((setup.players(), setup.names.as_slice()), (2, ["Ada".to_string(), "Bob".to_string()].as_slice()));
            assert_eq!((setup.mode.mode, setup.extra.modes.as_slice()), (crate::split_mode::Mode::Race, ["portal", "coop", "machines"].map(String::from).as_slice()));
            assert_eq!(setup.extra.options.coop.help_after, 0);
            assert!(m.nav.current() == "FrameSolo" && m.split_track.is_none());
            assert_eq!(m.race_modes, other_modes, "nothing of it stays for other matches");
        }
    }

    /// Card, tracks, race, and from the result to the next track until the last.
    #[test]
    #[ignore = "needs the installed game and TMF_DATA_DIR, where the campaign is written"]
    fn a_campaign_is_driven_from_its_card_to_its_last_track() {
        assert!(std::env::var_os("TMF_DATA_DIR").is_some());
        // Left by a run that failed.
        let _ = std::fs::remove_dir_all(records().dir().unwrap().join("campaigns"));
        let mut catalog = Catalog::empty();
        catalog.set_records(records());
        let mut m = started(&catalog);
        let root = campaigns_root(&m.data.as_ref().unwrap().game);
        run(&mut m, "go:CardSolo", &catalog);
        assert_eq!(m.nav.current(), "FrameSoloCampaign");
        let plain = m.campaign_choices(&root);
        assert!(!plain.iter().any(|c| c.name.starts_with("Portal")), "not without the add-on: {plain:?}");
        m.addons.set("portal", true);
        m.nav.stack.truncate(1);
        m.build(&catalog);
        run(&mut m, "go:CardSolo", &catalog);
        let cards = m.campaign_choices(&root);
        assert_eq!(cards.len(), plain.len() + 2);
        let at = cards.iter().position(|c| c.name == "Portale").expect("the campaign has a card");
        assert!(cards[..at].iter().any(|c| c.folder == "Nations") && at + 2 == cards.len(), "after those of the game: {cards:?}");
        m.campaign_page = at / screens::CAMPAIGN_PAGE;
        m.build(&catalog);
        shot(&mut m, "campaigns.png");
        assert!((0..screens::CAMPAIGN_PAGE).any(|i| text(&m, &format!("GridCampaigns#{i}/EntryStrInt1")) == "Portale"));
        // Beside the list stand the best players of a zone: the same whatever card the pointer is on.
        for (name, file) in [("Nations", "campaigns-pointer-nations.png"), ("Portale", "campaigns-pointer-portals.png")] {
            let card = format!("GridCampaigns#{}", cards.iter().position(|c| c.name == name).unwrap() % screens::CAMPAIGN_PAGE);
            let on = (0..108).any(|y| {
                m.input(Input::PointerMove([200.0, y as f32 * 10.0]), &catalog);
                m.state.focused().is_some_and(|t| t.id == card)
            });
            assert!(on, "{card}");
            shot(&mut m, file);
        }

        run(&mut m, &format!("go:GridCampaigns#{}", at % screens::CAMPAIGN_PAGE), &catalog);
        assert_eq!(m.nav.current(), "FrameSolo");
        (m.group, m.group_open) = (0, true);
        m.build(&catalog);
        shot(&mut m, "tracks.png");
        let c = m.own_campaigns.as_ref().unwrap().iter().find(|c| c.name == "Portals").unwrap().clone();
        let mut race = match m.start_track(c.tracks[0].file.clone(), &catalog).as_slice() {
            [Request::PlayCampaign(r)] => r.clone(),
            other => panic!("{other:?}"),
        };
        let v = screens::ResultValues { new_score: "0:20.00".into(), best_score: Some("0:20.00".into()), medals: 3, track: "x".into(), ..Default::default() };
        for (i, t) in c.tracks.iter().enumerate() {
            assert_eq!((&race.track, race.last), (&t.file, i + 1 == c.tracks.len()));
            assert!(race.modes().any(|m| m == "portal"));
            m.set_campaign_race(Some(race.clone()));
            assert!(m.show_finish(&v));
            if i == 0 {
                shot(&mut m, "result.png");
            }
            let hidden = m.race.as_ref().unwrap().screen.runtime.hidden.contains("ButtonSendScore");
            assert_eq!(hidden, race.last, "{i}");
            if race.last {
                assert!(m.next_in_campaign().is_none());
                break;
            }
            assert!(m.race.as_mut().unwrap().state.focus_id("ButtonSendScore"));
            race = match m.input(Input::Key(Key::Activate), &catalog).as_slice() {
                [Request::PlayCampaign(r)] => r.clone(),
                other => panic!("{other:?}"),
            };
        }
        // A medal of the campaign counts on its own page and nowhere else.
        let first = track_files_of(&[c.tracks[0].file.clone()]).swap_remove(0);
        let result = tmf_rules::RunResult { mode: tmf_rules::GameMode::Race, finish_time_ms: first.gold_ms, respawns: 0, stunts_score: None, laps: Vec::new(), splits: Vec::new() };
        let gold = tmf_rules::PersonalBest { best: Some(result), medal: tmf_rules::Medal::Gold, best_lap_ms: None };
        crate::campaigns::records(&records(), &c.id).save(&first.uid, &gold).unwrap();
        m.close_race_menu();
        let before = text(&m, "/EntryMedals");
        m.race_left(&catalog);
        assert_eq!((before, text(&m, "/EntryMedals")), ("0".into(), "3".into()));
        assert_eq!((m.campaign_medals(&catalog), m.nav.current()), (3, "FrameSolo"));
        run(&mut m, "go:CardBack", &catalog);
        assert_eq!((m.nav.current(), text(&m, "/EntryMedals")), ("FrameSoloCampaign", "0".into()));
        std::fs::remove_dir_all(records().dir().unwrap().join("campaigns")).unwrap();
        // Any other race has the button of the original again.
        m.set_campaign_race(None);
        assert!(m.show_finish(&v) && !m.race.as_ref().unwrap().screen.runtime.hidden.contains("ButtonSendScore"));
    }
}
