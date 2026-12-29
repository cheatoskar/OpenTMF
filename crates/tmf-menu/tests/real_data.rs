//! Tests against the installed game (`cargo test -p tmf-menu -- --ignored`).

use tmf_menu::archive::{self, Library, Value};
use tmf_menu::model::{self, NodeRef};

fn packs() -> tmf_pak::PackSet {
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    tmf_pak::PackSet::open(dir).expect("packs")
}

#[test]
#[ignore]
fn main_menu_frame_main_resolves() {
    let packs = packs();
    let mut lib = Library::new(&packs, archive::Options::default());
    let a = lib.load(r"Menu\Menu\TrackManiaUnited.Menu.Gbx").unwrap();
    assert!(a.parsed > 240_000, "read only {} bytes", a.parsed);
    let first = a.root().unwrap().get("frames").and_then(Value::as_list).unwrap()[0].as_node().unwrap();
    let item = model::build(&mut lib, NodeRef { archive: a.clone(), index: first }).unwrap();
    assert_eq!(item.id.as_deref(), Some("FrameMain"));
    let solo = item.find("CardSolo").expect("CardSolo");
    // The nav column sits on the left edge (menu x is mirrored).
    assert!((solo.pos[0] - 1.0).abs() < 1e-4 && (solo.pos[1] - 0.59375).abs() < 1e-4);
    assert!(item.find("LabelBuddies").is_some());
}

#[test]
#[ignore]
fn url_links_model_complete() {
    let packs = packs();
    let a = archive::read(&packs, r"Menu\Mobil\Control\United\UrlLinks.Toy.Gbx", &Default::default()).unwrap();
    assert!(a.complete(), "{:?}", a.stop.map(|s| s.to_string()));
}

/// Material chain of the atlases (plug nodes read by `tmf_gbx`): Bgs1 through
/// `CPlugMaterialCustom` with the BackgroundLayer model, icons through plain bitmaps.
#[test]
#[ignore]
fn style_sheet_atlases_have_textures() {
    let packs = packs();
    let mut lib = Library::new(&packs, archive::Options::default());
    let mut tex = tmf_menu::texture::Textures::new(&packs);
    let sheet = tmf_menu::style::StyleSheet::load(&mut lib, &mut tex);
    assert!(sheet.styles.len() >= 80, "{} styles", sheet.styles.len());
    let atlases: Vec<_> = sheet.styles.values().filter_map(|s| s.atlas.clone()).collect();
    // Several styles carry a "Bgs1" atlas; not all of them reach the material model by a plain
    // path (shading Plain), so the check must not depend on hash map order.
    let bgs1: Vec<_> = atlases.iter().filter(|a| a.name == "Bgs1").collect();
    assert!(!bgs1.is_empty() && bgs1.iter().all(|a| a.texture.is_some()), "Bgs1 without texture: {:?}", tex.errors);
    assert!(bgs1.iter().any(|a| a.shading == tmf_menu::style::Shading::BackgroundLayer));
    for name in ["Icons128x128_1", "Icons64x64_1", "BgsPlayerCard"] {
        let a = atlases.iter().find(|a| a.name == name).unwrap_or_else(|| panic!("{name}"));
        assert!(a.texture.is_some(), "{name} without texture: {:?}", tex.errors);
    }
}

/// The effects of the text styles, as decoded from the files by hand.
#[test]
#[ignore]
fn text_styles_carry_their_effects() {
    let packs = packs();
    let mut lib = Library::new(&packs, archive::Options::default());
    let mut tex = tmf_menu::texture::Textures::new(&packs);
    let sheet = tmf_menu::style::StyleSheet::load(&mut lib, &mut tex);
    let effect = |n: &str| sheet.get(n).unwrap_or_else(|| panic!("{n}")).effect.clone();
    let rgb = |c: [f32; 3]| c.map(|v| (v * 255.0).round() as i32);
    let nav = effect("TextButtonNav").unwrap();
    let (on, gain, loss) = (nav.focused.as_ref().unwrap(), nav.gain.as_ref().unwrap(), nav.loss.as_ref().unwrap());
    assert!(on.looped && on.length() == 1.0 && !gain.looped && !loss.looped);
    assert_eq!((on.keys[0].scale, rgb(on.keys[0].color), rgb(on.keys[1].color)), ([1.06; 2], [21, 168, 255], [48, 125, 254]));
    assert!((gain.length() - 0.05).abs() < 1e-6 && (loss.length() - 0.3).abs() < 1e-6);
    let button = effect("TextButtonMedium").unwrap();
    assert_eq!(button.focused.as_ref().unwrap().keys[0].scale, [1.02; 2]);
    let value = effect("TextValueSmall").unwrap();
    assert!(!value.focused.as_ref().unwrap().looped);
    let blink = effect("TextTitle2Blink").unwrap();
    assert!(blink.focused.is_none() && blink.rest.as_ref().unwrap().keys.iter().map(|k| k.alpha).eq([1.0, 0.0, 1.0]));
    // The digits stand 0.4 s and are gone after 0.5 s, at one size (reference `abgleich/orig/10-intro`: no digit at -0:01.00).
    let game = tmf_paths::find_packs(None).unwrap().parent().unwrap().to_path_buf();
    let set = tmf_menu::set::MenuSet::load(&packs, &game, "en").unwrap();
    let go = set.assets.inline_styles.values().find(|s| s.name.eq_ignore_ascii_case("321Go")).expect("321Go").effect.clone().unwrap();
    let at = |t: f32| go.shown.as_ref().unwrap().sample(t).map(|k| (k.scale, (k.alpha * 100.0).round())).unwrap();
    assert!(go.rest.is_none() && !go.shown.as_ref().unwrap().looped);
    assert_eq!([at(0.0), at(0.4), at(0.45), at(0.8)], [100.0, 100.0, 50.0, 0.0].map(|a| ([1.0; 2], a)));
    assert!(effect("TextTitle1").is_none());
}

/// The text of a focused card of the main menu grows and changes from frame to frame; without focus nothing runs.
#[test]
#[ignore]
fn a_focused_card_pulses() {
    use tmf_menu::effect::FocusClock;
    use tmf_menu::interact::MenuState;
    use tmf_menu::{scene, screens};
    let packs = packs();
    let game = tmf_paths::find_packs(None).unwrap().parent().unwrap().to_path_buf();
    let mut set = tmf_menu::set::MenuSet::load(&packs, &game, "de").unwrap();
    let main = screens::by_name(&mut set, &packs, &game, "main").unwrap();
    let mut state = MenuState::with_runtime(&main.root, &main.runtime);
    let mut clock = FocusClock::default();
    let mut draw = |state: &MenuState, now: f32| {
        let visuals = state.visuals();
        clock.tick(main.root.id.as_deref(), &visuals, now);
        let view = scene::View { visuals: &visuals, clock: &clock, over: false, wanted: &[], shifts: &[] };
        let d = scene::draw_view(&main.root, &set.assets, &main.runtime, 1280, 720, &view);
        (d.running, d.list.quads.iter().map(|q| (q.rect, q.color)).collect::<Vec<_>>())
    };
    let plain = draw(&state, 0.0);
    assert!(!plain.0);
    assert!(state.focus_id("CardSolo"));
    draw(&state, 1.0);
    let (a, b) = (draw(&state, 2.0), draw(&state, 2.4));
    assert!(a.0 && b.0 && a.1 != b.1 && a.1 != plain.1);
    state.focus = None;
    assert!(draw(&state, 3.0).0, "the focus fades");
    assert_eq!(draw(&state, 3.5), plain);
}

/// Track card under the pointer and clicked card (`abgleich/orig/32-umgebung-waehlen`, focused "Desert", and
/// `07-streckenkarte`): the picture keeps its size, the blue edge blends over it, only the clicked card has the play
/// symbol, which is part of its atlas cell, and the name is blue.
#[test]
#[ignore]
fn a_focused_and_a_chosen_track_card() {
    use tmf_menu::draw::{Blend, Quad};
    use tmf_menu::interact::{MenuState, targets};
    use tmf_menu::{scene, screens};
    let packs = packs();
    let game = tmf_paths::find_packs(None).unwrap().parent().unwrap().to_path_buf();
    let mut set = tmf_menu::set::MenuSet::load(&packs, &game, "en").unwrap();
    let atlas = set.assets.styles.get("BgsChallengeMedals").unwrap().atlas.clone().unwrap();
    for n in ["BgNotPlayed", "BgBronze", "BgSilver", "BgGold", "BgNadeo"] {
        assert_eq!(atlas.icons[n].cells[1..], [6, u32::MAX, 7, 7, u32::MAX], "{n}");
    }
    let mut solo = screens::by_name(&mut set, &packs, &game, "solo").unwrap();
    // As the client's solo page.
    solo.runtime.hide("FrameNone>EntryName");
    let card = targets(&solo.root, &solo.runtime).into_iter().find(|t| t.id.starts_with("GridChallenges#")).unwrap().id;
    // One card with a medal, one without.
    for medal in [true, false] {
        if !medal {
            for f in ["FrameAuthor", "FrameGold", "FrameSilver", "FrameBronze"] {
                solo.runtime.hide(&format!("{card}/{f}"));
            }
            solo.runtime.hidden.remove(&format!("{card}/FrameNone"));
        }
        let picture = solo.runtime.images[&format!("{card}/LabelThumbnail")];
        let draw = |focus: bool, chosen: bool| -> Vec<Quad> {
            let mut runtime = solo.runtime.clone();
            if chosen {
                runtime.selected.insert(card.clone());
            }
            let mut st = MenuState::with_runtime(&solo.root, &runtime);
            if focus {
                assert!(st.focus_id(&card));
            }
            scene::draw_with(&solo.root, &set.assets, &runtime, 1280, 720, &st.visuals()).quads
        };
        let rect = |q: &[Quad]| q.iter().find(|q| q.texture == Some(picture)).unwrap().rect;
        let plain = rect(&draw(false, false));
        for (focus, chosen, cell) in [(true, false, 6), (false, true, 7), (true, true, 7)] {
            let q = draw(focus, chosen);
            let name = format!("medal {medal} focus {focus} chosen {chosen}");
            assert_eq!(rect(&q), plain, "{name}");
            // The last copy of the blurred scene, the picture, the blended edge.
            let copy = q.iter().rposition(|q| q.blend == Blend::Blur).unwrap();
            let thumb = q.iter().position(|q| q.texture == Some(picture)).unwrap();
            let frame = q.iter().position(|q| q.texture == atlas.texture && q.uv == atlas.cell_uv_inset(cell) && q.blend == Blend::Alpha);
            assert!(copy < thumb && thumb < frame.unwrap(), "{name}: {copy} {thumb} {frame:?}");
            let other = atlas.cell_uv_inset(13 - cell);
            assert!(q.iter().all(|q| q.texture != atlas.texture || q.uv != other), "{name}");
            // The name lies on the white strip below the picture.
            let pages = &set.assets.font.as_ref().unwrap().pages;
            let f = q[frame.unwrap()].rect;
            let text: Vec<_> = q[frame.unwrap() + 1..]
                .iter()
                .filter(|q| pages.contains(&q.texture) && q.rect[0] >= f[0] && q.rect[2] <= f[2] && q.rect[1] >= plain[3] - 2.0 && q.rect[3] <= f[3] + 2.0)
                .map(|q| q.color)
                .collect();
            println!("{name}: {:?}", text.first());
            assert!(!text.is_empty() && text.iter().all(|c| c[2] > 0.8 && c[0] < 0.4), "{name}: {text:?}");
        }
    }
}

/// The chosen rows of the display settings are dark with a blue frame, the others white (`abgleich/orig/28-optionen-monitor`).
#[test]
#[ignore]
fn chosen_rows_of_the_display_settings() {
    let packs = packs();
    let game = tmf_paths::find_packs(None).unwrap().parent().unwrap().to_path_buf();
    let mut set = tmf_menu::set::MenuSet::load(&packs, &game, "en").unwrap();
    let s = tmf_menu::screens::by_name(&mut set, &packs, &game, "graphics").unwrap();
    let atlas = set.assets.styles.get("Bgs1").unwrap().atlas.clone().unwrap();
    let icon = &atlas.icons["BgCardSystem"];
    let list = tmf_menu::scene::draw(&s.root, &set.assets, &s.runtime, 1280, 720);
    // A row is a 9-slice whose middle part stretches the middle of its cell.
    let rows = |cell: u32| {
        let c = atlas.cell_uv_inset(cell);
        let (u, v) = ((c[0] + c[2]) * 0.5, (c[1] + c[3]) * 0.5);
        list.quads.iter().filter(|q| q.texture == atlas.texture && q.blend == tmf_menu::draw::Blend::Alpha && q.uv == [u, v, u, v]).count()
    };
    assert_eq!((rows(icon.cells[3]), rows(icon.cells[0])), (2, 23));
}

/// `Bgs1` blurs the scene behind it, `Bgs1InRace` is the plain blend (menu data: `Bg1` / `Bg1InRace`
/// materials); the key list rows use the `BgCard` icon.
#[test]
#[ignore]
fn bgs1_blurs_and_bgs1_in_race_does_not() {
    let packs = packs();
    let mut lib = Library::new(&packs, archive::Options::default());
    let mut tex = tmf_menu::texture::Textures::new(&packs);
    let sheet = tmf_menu::style::StyleSheet::load(&mut lib, &mut tex);
    let shading = |n: &str| sheet.get(n).and_then(|s| s.atlas.as_ref()).map(|a| a.shading);
    assert_eq!(shading("Bgs1"), Some(tmf_menu::style::Shading::BackgroundLayer));
    assert_ne!(shading("Bgs1InRace"), Some(tmf_menu::style::Shading::BackgroundLayer));
    let icons = |n: &str| {
        let mut v: Vec<_> = sheet.get(n).and_then(|s| s.atlas.as_ref()).map(|a| a.icons.keys().cloned().collect()).unwrap_or_default();
        v.sort();
        v
    };
    println!("Bgs1 icons: {:?}", icons("Bgs1"));
    println!("Icons128x128_1 icons: {:?}", icons("Icons128x128_1"));
    for n in ["TextCardInfoSmall", "TextCardSmall", "TextPlayerCardScore", "TextInfoSmall", "TextCardSmallScores2"] {
        println!("{n}: icons {:?} text {:?} size {:?}", icons(n), sheet.get(n).map(|s| s.text.clone()), sheet.get(n).map(|s| s.text_size));
    }
    println!("styles: {:?}", {
        let mut v: Vec<_> = sheet.styles.keys().cloned().collect();
        v.sort();
        v
    });
}

/// Prints the controls of a grid row model of the track browser (which control holds the
/// environment icon, remove cross, copper price).
#[test]
#[ignore]
fn browse_row_controls() {
    use tmf_menu::screens;
    use tmf_menu::set::MenuSet;
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let game = tmf_paths::game_dir_of(&dir);
    let set = MenuSet::load(&packs, &game, "de").expect("menu set");
    let rows = [screens::BrowseRow { name: "A".into(), dir: false, gold: "0:20.00".into(), banner: None, price: None }, screens::BrowseRow { name: "B".into(), dir: true, gold: String::new(), banner: None, price: None }];
    let s = screens::browse_tracks(&set, "x\\", 2, &rows, (0, 1), false).unwrap();
    let grid = s.root.find("GridChallenges").unwrap();
    for (i, c) in grid.children.iter().enumerate() {
        let mut all = Vec::new();
        c.walk(&mut all);
        for it in all {
            let g = |k: &str| it.field(k).and_then(tmf_menu::archive::Value::as_str).unwrap_or("").to_string();
            println!("row{i} {:08x} {:?} style={} sub={} btn={} pos={:?}", it.class, it.id, g("style_id"), g("substyle"), g("button_id"), it.pos);
        }
    }
}

/// The detail card of the track browser with nothing chosen (reference 105925): title "???", the
/// "Training:" block kept with an empty value, medal slots only.
#[test]
#[ignore]
fn browse_card_empty_state() {
    use tmf_menu::screens;
    use tmf_menu::set::MenuSet;
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let game = tmf_paths::game_dir_of(&dir);
    let set = MenuSet::load(&packs, &game, "de").expect("menu set");
    let mut s = screens::browse_tracks(&set, "x\\", 0, &[], (0, 1), true).unwrap();
    let card = s.root.find("SelectedChallengeCard").unwrap();
    let mut all = Vec::new();
    card.walk(&mut all);
    for it in all {
        println!("card {:08x} {:?} pos={:?}", it.class, it.id, it.pos);
    }
    let t = |s: &tmf_menu::screens::Screen, k: &str| s.runtime.texts.get(k).cloned();
    assert_eq!(t(&s, "SelectedChallengeCard/EntryName").as_deref(), Some("???"));
    assert_eq!(t(&s, "SelectedChallengeCard/EntryPlayerRecord").as_deref(), Some(""));
    assert!(!s.runtime.hidden.contains("FramePlayerRecord"));
    assert!(!s.runtime.hidden.contains("FrameNone"));
    let p = screens::BrowsePreview { name: "A little fun".into(), author: "Testprofil".into(), record: String::new(), thumbnail: None, medal: 0, copper: Some(957) };
    screens::browse_preview(&mut s, Some(&p));
    assert_eq!(t(&s, "SelectedChallengeCard/EntryName").as_deref(), Some("A little fun"));
    assert_eq!(t(&s, "SelectedChallengeCard/EntryPlayerRecord").as_deref(), Some("No record"));
    assert_eq!(t(&s, "SelectedChallengeCard/EntryCopperString").as_deref(), Some("957C"));
}

/// Folder and file rows of the replay and track lists sit on one pitch from the grid's top edge
/// (references 233211 replays, 190409 tracks): a folder row followed by a file row keeps the gap.
#[test]
#[ignore]
fn file_list_rows_share_one_pitch() {
    use tmf_menu::screens;
    use tmf_menu::set::MenuSet;
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let game = tmf_paths::game_dir_of(&dir);
    let set = MenuSet::load(&packs, &game, "de").expect("menu set");
    let check = |s: &screens::Screen, grid: &str| {
        let g = s.root.find(grid).unwrap();
        let pitch = g.grid.unwrap().cell[1];
        let ys: Vec<f32> = g.children.iter().map(|c| c.find("ButtonSelection").unwrap().pos[1]).collect();
        assert!(ys.len() >= 3, "{grid}: {ys:?}");
        for w in ys.windows(2) {
            assert!((w[0] - w[1] - pitch).abs() < 1e-4, "{grid}: rows {ys:?}, pitch {pitch}");
        }
    };
    let entry = |name: &str, time: Option<&str>| screens::FileEntry { name: name.into(), time: time.map(Into::into), selected: false };
    let e = [entry("A\\", None), entry("OpenTMF\\", None), entry("R", Some("0:10.00")), entry("S", Some("0:11.00"))];
    check(&screens::replays(&set, "", 2, &e, (0, 1)).unwrap(), "GridReplays");
    let row = |name: &str, dir: bool| screens::BrowseRow { name: name.into(), dir, gold: String::new(), banner: None, price: None };
    let rows = [row("A\\", true), row("OpenTMF\\", true), row("T", false), row("U", false)];
    check(&screens::browse_tracks(&set, "x\\", 2, &rows, (0, 1), false).unwrap(), "GridChallenges");
}

/// Screen presets fill their grids and expose the controls the reference shots show; an open
/// dialog takes the input.
#[test]
#[ignore]
fn screens_fill_and_react() {
    use tmf_menu::interact::{MenuState, targets};
    use tmf_menu::scene::{self, Viewport};
    use tmf_menu::screens;
    use tmf_menu::set::MenuSet;

    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let game = tmf_paths::game_dir_of(&dir);
    let mut set = MenuSet::load(&packs, &game, "en").expect("menu set");
    let ids = |s: &screens::Screen| targets(&s.root, &s.runtime).into_iter().map(|t| t.id).collect::<Vec<_>>();

    let main = screens::by_name(&mut set, &packs, &game, "main").unwrap();
    let main_ids = ids(&main);
    for c in ["CardSolo", "CardMultiplayer", "CardEditor", "CardProfile", "CardBack"] {
        assert!(main_ids.iter().any(|i| i == c), "{c} in {main_ids:?}");
    }
    assert!(!main_ids.iter().any(|i| i == "ButtonPrevPage"), "buddy pager is hidden");

    // Solo campaign screen: 3 campaigns fit one 5-row page, so PagerGridCampaigns is hidden;
    // with >5 campaigns PagerGridCampaigns is shown with ButtonPrevPage disabled and ButtonNextPage enabled.
    let camp = screens::by_name(&mut set, &packs, &game, "campaigns").unwrap();
    assert!(camp.runtime.hidden.contains("PagerGridCampaigns"));
    assert_eq!(ids(&camp).iter().filter(|i| *i == "ButtonPrevPage" || *i == "ButtonNextPage").count(), 2);
    let camp_prod = screens::campaigns_page(&mut set, &screens::campaign_list(&game, &|_| true), 0).unwrap();
    for h in ["GridRankings", "GridZones", "PagerGridZones", "LabelLadder", "GridLadder"] {
        assert!(camp_prod.runtime.hidden.contains(h), "campaigns_page hides {h}");
    }
    assert!(!camp_prod.runtime.texts.values().any(|t| t.contains("Player ") || t.contains("1 000 000")));
    let many = [("A", "United"), ("B", "Nations"), ("C", "Custom"), ("D", "United"), ("E", "Nations"), ("F", "Custom")];
    let camp6 = screens::campaigns(&set, &many, 0, 0, ("World", "1", "1."), "World", &[]).unwrap();
    assert!(!camp6.runtime.hidden.contains("PagerGridCampaigns"));
    let camp6_pagers: Vec<_> = targets(&camp6.root, &camp6.runtime)
        .into_iter()
        .filter(|t| t.id == "ButtonPrevPage" || t.id == "ButtonNextPage")
        .map(|t| (t.id, t.enabled))
        .collect();
    assert_eq!(camp6_pagers.len(), 4);
    assert_eq!(camp6_pagers.iter().filter(|(id, en)| id == "ButtonNextPage" && *en).count(), 2);
    // Second page: the sixth card alone, back enabled, forward not.
    let camp6b = screens::campaigns(&set, &many, 1, 0, ("World", "1", "1."), "World", &[]).unwrap();
    assert_eq!(ids(&camp6b).iter().filter(|i| i.starts_with("GridCampaigns#")).count(), 1);
    assert!(camp6b.runtime.disabled.contains("PagerGridCampaigns>ButtonNextPage"));
    assert!(!camp6b.runtime.disabled.contains("PagerGridCampaigns>ButtonPrevPage"));

    // Engine resources: Arial font (resource:5 + resource:24) and Default.ControlStyle (resource:32) draw Throbber and LabelFameIcon.
    assert!(!set.warnings.iter().any(|w| w.contains("Arial")), "warnings: {:?}", set.warnings);
    assert!(set.assets.fonts.get(r"media\font\arial.font.gbx").is_some_and(|f| f.pages.first().copied().flatten().is_some()));
    let throbber = screens::by_name(&mut set, &packs, &game, "throbber").unwrap();
    assert_eq!(scene::draw(&throbber.root, &set.assets, &throbber.runtime, 1280, 720).quads.len(), 2);
    let player_prof = screens::Screen::new(&set, "FramePlayerProfile").unwrap();
    let with_fame = scene::draw(&player_prof.root, &set.assets, &player_prof.runtime, 1280, 720).quads.len();
    let mut without_fame = player_prof;
    without_fame.runtime.hide("LabelFameIcon");
    assert!(with_fame > scene::draw(&without_fame.root, &set.assets, &without_fame.runtime, 1280, 720).quads.len());

    let solo = screens::by_name(&mut set, &packs, &game, "solo").unwrap();
    assert_eq!(ids(&solo).iter().filter(|i| i.starts_with("GridChallenges#")).count(), 15);
    let list = scene::draw(&solo.root, &set.assets, &solo.runtime, 1280, 720);
    assert!(list.quads.len() > 500, "{} quads", list.quads.len());
    let mut chosen = solo.clone();
    screens::solo_chosen(&mut chosen, &set.assets, "StadiumA1", None);
    assert_eq!(chosen.runtime.texts["/LabelTitle"], "Official time rankings for StadiumA1");
    assert_eq!(["EntryPlayerRecord", "EntryPlayerOfficialRecord"].map(|e| chosen.runtime.texts[&format!("CardPlayerRecord/{e}")].clone()), ["No record"; 2]);
    let shown = |s: &screens::Screen, id: &str| {
        let d = scene::draw_over_scene_extents(&s.root, &set.assets, &s.runtime, 1280, 720, &Default::default(), &[id]);
        d.1.first().copied()
    };
    assert!(shown(&solo, "FrameScores").is_some() && shown(&solo, "FrameRankings").is_none());
    assert!(shown(&chosen, "FrameScores").is_none());
    let window = shown(&chosen, "FrameRankings").unwrap();
    assert!(window[1] < 20.0 && window[3] < 200.0, "over the tracks: {window:?}");

    let credits = screens::by_name(&mut set, &packs, &game, "credits").unwrap();
    let logo = set.credits_logo.expect("the picture of the label");
    let quads = scene::draw(&credits.root, &set.assets, &credits.runtime, 1280, 720).quads;
    let logo: Vec<_> = quads.iter().filter(|q| q.texture == Some(logo)).map(|q| [q.rect[2] - q.rect[0], q.rect[3] - q.rect[1]]).collect();
    assert!(matches!(logo.as_slice(), [[w, h]] if (w - 370.0).abs() < 1.0 && (h - 60.0).abs() < 1.0), "{logo:?}");

    let vehicles = screens::by_name(&mut set, &packs, &game, "vehicles").unwrap();
    let v = ids(&vehicles);
    assert_eq!(v.iter().filter(|i| i.starts_with("FrameVehicles>GridCards#")).count(), 7);
    assert_eq!(v.iter().filter(|i| i.starts_with("FrameSkins>GridCards#")).count(), 9);
    // Green focus arrows: right of the vehicle card, turned up over the skin card.
    let arrow = |frame: &str| vehicles.root.find(frame).unwrap().find("GridCards").unwrap().children[0].find("FrameSelectedFocused").unwrap().children[0].turn;
    assert_eq!((arrow("FrameVehicles"), arrow("FrameSkins")), (0, 1));
    let shot = scene::draw(&vehicles.root, &set.assets, &vehicles.runtime, 1280, 720);
    assert!(shot.quads.iter().any(|q| q.turn == 1), "skin arrow drawn turned");

    let env = screens::by_name(&mut set, &packs, &game, "editors-environment").unwrap();
    let e = ids(&env);
    assert!(e.iter().all(|i| i.starts_with("GridCollection#") || i == "ButtonCancel"), "{e:?}");
    assert_eq!(e.len(), 8);
    let card = env.root.find("GridCollection#0").unwrap();
    let z = |id: &str| card.find(id).unwrap().pos[2];
    assert!(z("ButtonIcon") > z("QuadBg") && z("QuadBg") > z("EntryName"), "the frame of the card lies over its picture");
    let mut st = MenuState::with_runtime(&env.root, &env.runtime);
    st.focus_id("GridCollection#0");
    let vp = Viewport::new(1280, 720);
    st.handle(vp, tmf_menu::interact::Input::Key(tmf_menu::interact::Key::Right));
    assert_eq!(st.focused().unwrap().id, "GridCollection#1");

    // In-race dialogs: only their own buttons react, and nothing of them lies outside the screen.
    let race = screens::race_menu(&set).unwrap();
    let mut r = ids(&race);
    r.sort();
    assert_eq!(
        r,
        // Official mode and the challenge rankings need a connection: hidden offline (reference shot 14).
        ["ButtonInputSettings", "ButtonQuit", "ButtonResume", "ButtonSelectOpponents", "ButtonStereoscopySettings"]
    );
    // Button rows of the reference shot 14 (1080x607).
    let small = scene::draw_over_scene(&race.root, &set.assets, &race.runtime, 1080, 607, &Default::default());
    for row in [279.0f32, 304.0, 329.0] {
        assert!(
            small.quads.iter().any(|q| ((q.rect[1] + q.rect[3]) * 0.5 - row).abs() < 1.5 && q.rect[3] - q.rect[1] > 12.0),
            "no button centred at y {row}"
        );
    }
    let over = scene::draw_over_scene(&race.root, &set.assets, &race.runtime, 1280, 720, &Default::default());
    assert_eq!(over.clear, [0.0; 4]);
    assert!(over.quads.iter().all(|q| q.texture != set.assets.background), "no still background over the race");
    assert!(
        over.quads.iter().any(|q| q.blend == tmf_menu::draw::Blend::Blur),
        "FrameDialogQuitRace emits Bgs1 BgWindow3/BgTitle3_4 Blend::Blur quads"
    );
    // Disabled ButtonSelectOpponents uses BgButtonSmall cell 3 (opaque grey pill, not 0.35 faded),
    // while a disabled NavButton card (cells[2] == -1) keeps 0.35 card alpha.
    assert!(over.quads.iter().all(|q| (q.color[3] - 1.0).abs() < 1e-4));
    let mut multi = screens::party(&set).unwrap();
    assert!(!multi.runtime.disabled.contains("CardLan"), "network play is reachable");
    multi.runtime.disabled.insert("CardLan".into());
    let multi_draw = scene::draw(&multi.root, &set.assets, &multi.runtime, 1280, 720);
    assert!(multi_draw.quads.iter().any(|q| (q.color[3] - 0.35).abs() < 1e-4));
    let mut quit = screens::main_menu(&set).unwrap();
    quit.overlay_screen(screens::ask_yes_no(&set, "Are you sure you want to quit?").unwrap());
    let mut q = ids(&quit);
    q.sort();
    assert_eq!(q, ["ButtonNo", "ButtonYes"]);
    for t in targets(&quit.root, &quit.runtime) {
        let [x0, y0, x1, y1] = t.rect;
        assert!(x0 > -1.4 && x1 < 1.4 && y0 > -0.75 && y1 < 0.75, "{} at {:?}", t.id, t.rect);
    }

    // Race HUD: the interface root parses past FrameDownload, the clock has its LED font and
    // the solo HUD draws only the clock, speed and track boxes.
    assert!(set.assets.fonts.keys().any(|p| p.to_ascii_lowercase().ends_with("led.font.gbx")));
    let mut hud = screens::race_hud(&set).unwrap();
    assert!(hud.root.find("FrameRaceCommon").is_some() && hud.root.find("EntryRaceTime").is_some());
    let draw_hud = |h: &screens::Screen| scene::draw_over_scene(&h.root, &set.assets, &h.runtime, 1280, 720, &Default::default());
    let empty = draw_hud(&hud).quads.len();
    hud.set_race_hud(&screens::RaceHudValues { time: screens::race_clock(16_180), speed: "0".into(), ..Default::default() });
    let filled = draw_hud(&hud);
    assert_eq!(filled.clear, [0.0; 4]);
    assert!(filled.quads.len() >= empty + 8, "7 clock glyphs and one speed digit");
    // Every quad is centred in the window (the backgrounds run past the edges, as in the original).
    let inside = |q: &tmf_menu::draw::Quad| {
        let (x, y) = ((q.rect[0] + q.rect[2]) * 0.5, (q.rect[1] + q.rect[3]) * 0.5);
        (0.0..=1280.0).contains(&x) && (0.0..=720.0).contains(&y)
    };
    assert!(filled.quads.iter().all(inside), "{:?}", filled.quads.iter().find(|q| !inside(q)).map(|q| q.rect));
    hud.set_race_hud(&screens::RaceHudValues { countdown: Some(3), laps: Some((1, 3)), ..Default::default() });
    assert!(draw_hud(&hud).quads.len() > empty + 2, "countdown digit and lap box");
    let alpha = |hud: &mut screens::Screen, countdown_age| {
        hud.set_race_hud(&screens::RaceHudValues { countdown: Some(1), countdown_age, ..Default::default() });
        draw_hud(hud).quads.iter().map(|q| q.color[3]).fold(1.0, f32::min)
    };
    assert!(alpha(&mut hud, 0.6) == 0.0 && alpha(&mut hud, 0.2) > 0.0, "the digit is gone before the next one");
    let ghost = screens::PositionCard { name: "Ghost".into(), score: screens::race_clock(48_690), active: false, medal: None, icon: None };
    hud.set_race_hud(&screens::RaceHudValues { positions: vec![ghost], ..Default::default() });
    assert_eq!(hud.root.find("GridPositions").map(|g| g.children.len()), Some(1));
    assert!(draw_hud(&hud).quads.len() > empty + 10, "ghost card with name and time");
    let bare = |hud: &screens::Screen| hud.runtime.hidden.contains("GridPositions#0/EntryStrInt2");
    assert!(!bare(&hud));
    let note = screens::PositionCard { name: "Portals".into(), score: String::new(), active: false, medal: None, icon: None };
    hud.set_race_hud(&screens::RaceHudValues { positions: vec![note], ..Default::default() });
    assert!(bare(&hud));

    // On a server: the card behind the own rank ends at the left edge of the picture and is round on the right (the original
    // on a server, 14.11.2026), no rank before the first time, bars of the ranking only with an entry.
    let on_server = |rank, rows: Vec<screens::RankRow>| {
        let mut h = screens::race_hud(&set).unwrap();
        h.set_race_hud(&screens::RaceHudValues { net: Some(screens::NetHud { rank: Some((rank, 3)), rows, ..Default::default() }), ..Default::default() });
        draw_hud(&h).quads
    };
    let first = on_server(None, Vec::new());
    let card: Vec<_> = first.iter().filter(|q| q.rect[1] > 105.0 && q.rect[3] < 150.0 && q.rect[0] < 400.0 && q.uv[0] > q.uv[2]).collect();
    let (left, right) = (card.iter().map(|q| q.rect[0]).fold(f32::MAX, f32::min), card.iter().map(|q| q.rect[2]).fold(0.0, f32::max));
    assert!(!card.is_empty() && left.abs() < 2.0 && (right - 130.0).abs() < 3.0, "{} parts from {left} to {right}", card.len());
    assert_eq!(on_server(Some(1), Vec::new()).len(), first.len() + 2, "one digit more, with its shadow");
    let one = on_server(None, vec![screens::RankRow { rank: 1, name: "A".into(), score: "1".into() }]);
    assert!(one.len() >= first.len() + 12, "six rows of two bars: {} {}", one.len(), first.len());

    // Race result: retry and quit react, the medals owned are drawn (one quad each).
    let result = |medals| {
        let v = screens::ResultValues { new_score: "0:48.69".into(), medals, ..Default::default() };
        screens::challenge_result(&set, &v).unwrap()
    };
    let mut r = ids(&result(0));
    r.sort();
    assert_eq!(r, ["ButtonPause", "ButtonPlay", "ButtonQuit", "ButtonReplay", "ButtonRetry", "ButtonRewind", "ButtonSendScore"]);
    let quads = |s: &screens::Screen| draw_hud(s).quads.len();
    assert_eq!(quads(&result(3)), quads(&result(0)) + 3);
    let stunts = screens::ResultValues { new_score: "487".into(), points: true, ..Default::default() };
    let stunts = screens::challenge_result(&set, &stunts).unwrap();
    assert_eq!(stunts.runtime.texts.get("/LabelNewTime").map(String::as_str), Some("New score"));

    // Load Track: one card per track, pager only past a page.
    let entries = |n| (0..n).map(|i| screens::LoadEntry { name: format!("T{i}"), gold: String::new() }).collect::<Vec<_>>();
    let load = screens::editors_load(&set, "Tracks", &entries(3), 0).unwrap();
    assert_eq!(ids(&load).iter().filter(|i| i.starts_with("GridChallenges#")).count(), 3);
    let load = screens::editors_load(&set, "Tracks", &entries(15), 1).unwrap();
    assert_eq!(ids(&load).iter().filter(|i| i.starts_with("GridChallenges#")).count(), 3);
    assert!(ids(&load).iter().any(|i| i.contains("NextPage")));

    // Input settings: both sliders react, rumble does not; the sliders draw bar and cursor.
    let v = screens::InputSettingsValues { sensitivity: (0.5, "5.5".into()), dead_zone: (0.1, "10 %".into()), ..Default::default() };
    let input = screens::input_settings(&set, &v).unwrap();
    let mut i = ids(&input);
    i.sort();
    assert_eq!(i, ["ButtonApplyAll", "ButtonQuit", "SliderAnalogDeadZone", "SliderAnalogSensitivity"]);
    let mut bare = input.clone();
    bare.runtime.sliders.clear();
    let n = |s: &screens::Screen| scene::draw(&s.root, &set.assets, &s.runtime, 1280, 720).quads.len();
    assert_eq!(n(&input), n(&bare) + 4);

    // Replay viewer: transport buttons, camera and quit react; pause is off while paused.
    let rv = |paused| screens::ReplayViewValues { time: "0:12.00".into(), speed: "1x".into(), paused, ..Default::default() };
    let viewer = screens::replay_viewer(&set, &rv(false)).unwrap();
    let mut v = ids(&viewer);
    v.sort();
    assert_eq!(v, ["ButtonPause", "ButtonPlay", "ButtonQuit", "ButtonRetry", "ButtonRewind"]);
    assert!(screens::replay_viewer(&set, &rv(true)).unwrap().runtime.disabled.contains("ButtonPause"));

    // The extents plugins get (`get_hud_rects`) come from the drawn list and leave the list as it is.
    let shown = screens::ReplayViewValues { track: "C15-Speed".into(), author: "Nadeo".into(), ..rv(false) };
    let viewer = screens::replay_viewer(&set, &shown).unwrap();
    let none = Default::default();
    let plain = scene::draw_over_scene(&viewer.root, &set.assets, &viewer.runtime, 1280, 720, &none);
    let (list, rects) = scene::draw_over_scene_extents(&viewer.root, &set.assets, &viewer.runtime, 1280, 720, &none, &screens::REPLAY_VIEWER_CONTROLS);
    assert_eq!(format!("{:?}", list.quads), format!("{:?}", plain.quads));
    println!("replay viewer extents: {rects:?}");
    assert_eq!(rects.len(), screens::REPLAY_VIEWER_CONTROLS.len());
    for r in &rects {
        assert!(r[0] >= 0.0 && r[1] >= 0.0 && r[2] <= 1280.0 && r[3] <= 720.0 && r[2] > r[0] && r[3] > r[1], "{r:?}");
        assert!(r[3] < 0.15 * 720.0 || r[1] > 0.85 * 720.0, "in the top or bottom band: {r:?}");
        assert!(r[2] - r[0] < 0.4 * 1280.0, "a control, not the band: {r:?}");
    }
    let vp = scene::Viewport::new(1280, 720);
    let state = tmf_menu::interact::MenuState::with_runtime(&viewer.root, &viewer.runtime);
    for t in &state.targets {
        let c = [(t.rect[0] + t.rect[2]) * 0.5, (t.rect[1] + t.rect[3]) * 0.5];
        let p = vp.px(c[0], c[1]);
        assert!(rects.iter().any(|r| p[0] > r[0] && p[0] < r[2] && p[1] > r[1] && p[1] < r[3]), "{} not covered", t.id);
    }
    let mut ops = screens::replays(&set, "", 0, &[screens::FileEntry { name: "R".into(), time: None, selected: false }], (0, 1)).unwrap();
    assert!(screens::replay_operations(&mut ops, &set, "0:48.69"));
    let mut o = ids(&ops);
    o.sort();
    assert_eq!(o, ["ButtonBack", "ButtonBench", "ButtonEdit", "ButtonExportToValidate", "ButtonPlay", "ButtonShootVideo", "ButtonValidate", "ButtonView"]);

    // Hot seat: one card per seat, the count buttons; the scoreboard's buttons by phase.
    let card = |name| Some(screens::ProfileCard { name, avatar: None, active: false, account: None });
    let create = ids(&screens::hotseat_create(&set, &[card("Player 1"), card("Player 2"), None], &screens::HotSeatLimit::Time("5:00".into())).unwrap());
    assert_eq!(create.iter().filter(|i| i.starts_with("GridPlayerProfiles#") && !i.contains('/')).count(), 3);
    // The player count buttons are hidden as in the original (eight seats).
    assert!(!create.iter().any(|i| i == "ButtonNumber8") && create.iter().any(|i| i == "CardOk"));
    let hs = |last| screens::HotSeatResultValues { headline: "x".into(), ranking: "a\nb".into(), last };
    let mut r = ids(&screens::hotseat_result(&set, &hs(false)).unwrap());
    r.sort();
    assert_eq!(r, ["ButtonNext", "ButtonRevenge"]);
    let result = screens::hotseat_result(&set, &hs(true)).unwrap();
    let mut r = ids(&result);
    r.sort();
    assert_eq!(r, ["ButtonNext", "ButtonRevenge"]);
    // The ranking starts below the headline.
    let top = |id| result.root.find(id).and_then(tmf_menu::scene::geometry).map(|(c, h)| c[1] + h[1]).unwrap();
    assert!(top("LabelRanking") < result.root.find("LabelWinner").unwrap().pos[1]);
    let mut m = ids(&screens::hotseat_menu(&set).unwrap());
    m.sort();
    assert_eq!(m, ["ButtonGiveUp", "ButtonQuit", "ButtonResume"]);

    // Race menu of a network race: what the original hides is gone, what has no function here cannot be chosen.
    let guest = screens::NetMenuValues { favourite: Some(false), lobby: true, invitation: Some(false), ..Default::default() };
    let host = screens::NetMenuValues { admin: true, host: true, ..Default::default() };
    let sorted = |s: Option<screens::Screen>| {
        let s = s.unwrap();
        let mut l: Vec<String> = targets(&s.root, &s.runtime).into_iter().filter(|t| t.enabled).map(|t| t.id).collect();
        l.sort();
        l
    };
    assert_eq!(sorted(screens::net_race_menu(&set, &guest)), ["ButtonAdvanced", "ButtonExit", "ButtonHelp", "ButtonInvitation", "ButtonLobby", "ButtonMakeFavourite", "ButtonResume"]);
    assert_eq!(sorted(screens::net_race_menu(&set, &host)), ["ButtonAdvanced", "ButtonExit", "ButtonHelp", "ButtonManage", "ButtonResume"]);
    assert_eq!(sorted(screens::net_race_menu_advanced(&set, &host)), ["ButtonCancel", "ButtonInputSettings", "ButtonNext", "ButtonRestart", "ButtonStereoscopySettings"]);
    assert_eq!(sorted(screens::net_race_menu_advanced(&set, &guest)), ["ButtonCancel", "ButtonInputSettings", "ButtonStereoscopySettings"]);
    let voter = screens::NetMenuValues { ballots: true, ballot: true, ..guest.clone() };
    assert_eq!(sorted(screens::net_race_menu_advanced(&set, &voter)), ["ButtonCancel", "ButtonInputSettings", "ButtonNext", "ButtonStereoscopySettings", "ButtonVote"]);
    let watcher = screens::NetMenuValues { panels: Some(true), ..guest.clone() };
    assert_eq!(sorted(screens::net_race_menu_advanced(&set, &watcher)), ["ButtonCancel", "ButtonInputSettings", screens::PANELS_BUTTON, "ButtonStereoscopySettings"]);
    assert_eq!(sorted(screens::net_race_vote(&set, "Next challenge")), ["ButtonCancel", "ButtonVoteNo", "ButtonVoteYes"]);
    let y = |s: &screens::Screen, id| s.root.find(id).and_then(tmf_menu::scene::geometry).unwrap().0[1];
    let s = screens::net_race_menu(&set, &guest).unwrap();
    let rows = ["ButtonHelp", "ButtonMakeFavourite", "ButtonInvitation", "ButtonSpectator", "ButtonAdvanced", "ButtonLobby"].map(|id| y(&s, id));
    assert!(rows.windows(2).all(|r| (r[0] - r[1] - 0.066875).abs() < 1e-4), "{rows:?}");

    // Profile "Advanced": five check boxes and the trail colour react.
    let adv = ids(&screens::profile_advanced(&set, &screens::AdvancedValues::default()).unwrap());
    for c in screens::ADVANCED_CHECKS.iter().chain(&["BgColorTrailSlider"]) {
        assert!(adv.iter().any(|i| i == c), "{c} in {adv:?}");
    }
    assert!(!adv.iter().any(|i| i == "ButtonAutoConnect"));

    // Every greyed control exists on its page and is no longer activatable.
    let presets = [
        ("FrameMain", "main"),
        ("FrameSoloCampaign", "campaigns"),
        ("FrameSolo", "solo"),
        ("FrameProfile2", "profile"),
        ("FrameEditors", "editors"),
        ("FrameVehicleProfile", "vehicles"),
        ("FrameViewReplay2", "replays"),
    ];
    for (frame, ids) in screens::UNAVAILABLE {
        let preset = presets.iter().find(|(f, _)| f == frame).map(|(_, p)| *p).expect("preset");
        let mut s = screens::by_name(&mut set, &packs, &game, preset).unwrap();
        s.grey_unavailable(frame);
        let t = targets(&s.root, &s.runtime);
        for id in *ids {
            // `<parent>><id>` names the button of one of several pagers.
            let own = id.rsplit('>').next().unwrap_or(id);
            assert!(t.iter().any(|x| x.id == own && !x.enabled), "{frame}/{id}");
        }
    }
}

#[test]
#[ignore]
fn dump_icon_names() {
    use tmf_menu::set::MenuSet;
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let game = tmf_paths::game_dir_of(&dir);
    let set = MenuSet::load(&packs, &game, "de").expect("menu set");
    for n in ["Icons128x128_1", "Icons64x64_1"] {
        let a = set.assets.styles.styles.get(n).and_then(|s| s.atlas.clone()).expect(n);
        eprintln!("{n}: {}", a.order.join(" "));
    }
}

#[test]
#[ignore]
fn hot_seat_mode_word() {
    use tmf_menu::set::MenuSet;
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let set = MenuSet::load(&packs, &tmf_paths::game_dir_of(&dir), "de").expect("menu set");
    // Reference `nacht-2212/vs-01`: the hot seat's mode is "Versuche", the label of its number "Turnier".
    let tries = tmf_menu::screens::hotseat_create(&set, &[None], &tmf_menu::screens::HotSeatLimit::Tries("5".into())).unwrap();
    assert_eq!(tries.runtime.texts["/EnumGameMode"], "Versuche");
}

#[test]
#[ignore]
fn dump_text_states() {
    use tmf_menu::set::MenuSet;
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let game = tmf_paths::game_dir_of(&dir);
    let set = MenuSet::load(&packs, &game, "de").expect("menu set");
    for n in ["TextValueSmall", "TextStaticSmall", "TextButtonMedium", "TextRaceValueSmall", "TextRaceStaticSmall", "TextButtonSmall"] {
        let Some(s) = set.assets.styles.styles.get(n) else { eprintln!("{n}: missing"); continue };
        let t: Vec<String> = s.text.iter().map(|t| format!("{:?}/{}/{:x}", t.color, t.format, t.flags)).collect();
        eprintln!("{n}: size={:?} width={:?} {}", s.text_size, s.text_width, t.join(" | "));
    }
}

/// Prints the atlas, cells and border of the card selection button (hover look of the cards).
#[test]
#[ignore]
fn card_selection_button_cells() {
    let packs = packs();
    let mut lib = Library::new(&packs, archive::Options::default());
    let mut tex = tmf_menu::texture::Textures::new(&packs);
    let sheet = tmf_menu::style::StyleSheet::load(&mut lib, &mut tex);
    for n in ["CardSelectionButton", "BgsChallengeMedals", "Bgs1"] {
        let Some(s) = sheet.get(n) else { println!("{n}: none"); continue };
        let Some(a) = s.atlas.as_ref() else { println!("{n}: no atlas"); continue };
        println!("{n}: {} shading {:?} grid {:?}", a.name, a.shading, (a.columns, a.rows));
        if let (Some(t), Ok(dir)) = (a.texture, std::env::var("TMF_ATLAS_OUT")) {
            let _ = tmf_menu::render::save_png(&tex.images[t], &std::path::Path::new(&dir).join(format!("{n}.png")));
        }
        let mut v: Vec<_> = a.icons.iter().collect();
        v.sort_by_key(|(k, _)| (*k).clone());
        for (k, i) in v {
            println!("  {k}: {i:?}");
        }
    }
}

/// Campaign list of the install in the order of reference 232817: United, Nations, Highlands, Star Track.
#[test]
#[ignore]
fn campaign_list_follows_the_campaign_files() {
    let game = tmf_paths::find_packs(None).expect("Packs folder").parent().unwrap().to_path_buf();
    let list = tmf_menu::screens::campaign_list(&game, &|_| true);
    let got: Vec<(&str, &str, &str)> = list.iter().map(|c| (c.folder.as_str(), c.name.as_str(), c.icon)).collect();
    assert_eq!(
        got,
        [
            ("United", "United", "United"),
            ("Nations", "Nations", "Nations"),
            ("Highlands", "Highlands", "CustomStars"),
            ("StarTrack", "Star Track", "CustomStars"),
        ]
    );
    // A player's campaign file joins the list by its index, after the game's own of the same index; one with a
    // lower index goes before them.
    let root = tmf_paths::resolve_ci(&game, "GameData/Tracks/Campaigns").unwrap();
    let star = tmf_paths::resolve_ci(&root, "StarTrack/StarTrack.GameCtnCampaign.Gbx").unwrap();
    let high = std::fs::read_dir(root.join("Highlands")).unwrap().flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with("Campaign.Gbx")).unwrap();
    let list = tmf_menu::screens::campaign_list_with(&root, &[star.clone(), high.clone()], &|f| f != "Highlands");
    let got: Vec<(&str, Option<&std::path::Path>)> = list.iter().map(|c| (c.name.as_str(), c.file.as_deref())).collect();
    assert_eq!(
        got,
        [("United", None), ("Nations", None), ("Highlands", Some(high.as_path())), ("Star Track", None), ("Star Track", Some(star.as_path()))]
    );
}

#[test]
#[ignore]
fn hot_seat_seats_are_clickable_where_they_are_drawn() {
    use tmf_menu::interact::targets;
    use tmf_menu::screens::{self, ProfileCard};
    use tmf_menu::set::MenuSet;

    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let set = MenuSet::load(&packs, &tmf_paths::game_dir_of(&dir), "en").expect("menu set");
    let card = ProfileCard { name: "A", avatar: None, active: false, account: None };
    let s = screens::hotseat_create(&set, &[Some(card), None], &screens::HotSeatLimit::Time("5:00".into())).expect("hot seat");
    let t = targets(&s.root, &s.runtime);
    let seat = |i: usize| t.iter().find(|t| t.id == format!("GridPlayerProfiles#{i}")).map(|t| t.rect).expect("seat");
    let (a, b) = (seat(0), seat(1));
    // One cell apart (menu x is mirrored: the second column has the smaller x), same size and height (reference
    // `nacht-2212/hs-01`).
    assert!((a[0] - b[0] - 0.625).abs() < 1e-3 && (a[2] - a[0] - (b[2] - b[0])).abs() < 1e-3, "{a:?} {b:?}");
    assert!((b[1] - a[1]).abs() < 1e-3, "{a:?} {b:?}");
    // Nothing else lies over the empty seat's centre.
    let c = [(b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5];
    let over: Vec<&str> = t.iter().filter(|t| t.rect[0] <= c[0] && c[0] <= t.rect[2] && t.rect[1] <= c[1] && c[1] <= t.rect[3]).map(|t| t.id.as_str()).collect();
    assert_eq!(over, ["GridPlayerProfiles#1"]);
    assert!(t.iter().any(|t| t.id == "GridPlayerProfiles#0/ButtonRemove"));
}

/// The block type list of the MediaTracker (the game's popup): one enabled target per entry, entries and title in
/// front of the window quad (reference 08).
#[test]
#[ignore]
fn popup_list_cards() {
    use tmf_menu::interact::targets;
    use tmf_menu::screens;
    use tmf_menu::set::MenuSet;
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let game = tmf_paths::game_dir_of(&dir);
    let set = MenuSet::load(&packs, &game, "de").expect("menu set");
    let items: Vec<String> = (0..13).map(|i| format!("Item {i}")).collect();
    let names: Vec<&str> = items.iter().map(String::as_str).collect();
    let s = screens::popup_list(&set, "New Track : Block type", &names, (1, 1)).expect("FrameDialogPopUp");
    let t = targets(&s.root, &s.runtime);
    for i in 0..13 {
        let id = format!("GridContainer#{i}");
        assert!(t.iter().any(|x| x.id == id && x.enabled), "{id}: {:?}", t.iter().map(|x| &x.id).collect::<Vec<_>>());
    }
    let window = s.root.children.iter().find(|c| c.id.as_deref() == Some("QuadBg")).expect("window").pos[2];
    let mut all = Vec::new();
    s.root.find("GridContainer").unwrap().walk(&mut all);
    for it in all {
        assert!(it.pos[2] < window, "{:?} z {} behind the window {window}", it.id, it.pos[2]);
    }
}

/// Split screen (our addition): its card is a copy of `CardHotSeat` one card pitch below it, the LAN card moves one
/// pitch down; the setup page is `FrameHotSeatCreate` with one seat per player and the layout row.
/// Pages of network play: every target lies inside the window, and what was added is there.
#[test]
#[ignore]
fn network_pages() {
    use tmf_menu::set::MenuSet;
    use tmf_menu::{interact, screens};
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let set = MenuSet::load(&packs, &tmf_paths::game_dir_of(&dir), "de").expect("menu set");
    assert_eq!(set.assets.catalog.tr("Waiting room"), "Warteraum");
    let ids = |s: &screens::Screen, wanted: &[&str]| {
        let t = interact::targets(&s.root, &s.runtime);
        for w in wanted {
            let hit = t.iter().find(|t| t.id == *w).unwrap_or_else(|| panic!("{w} missing in {:?}", t.iter().map(|t| &t.id).collect::<Vec<_>>()));
            let [x0, y0, x1, y1] = hit.rect;
            assert!(hit.enabled && x0 > -1.4 && x1 < 1.4 && y0 > -1.0 && y1 < 1.0, "{w} at {:?}", hit.rect);
        }
    };
    let rows = [
        screens::ServerRow { name: "Wohnzimmer".into(), players: 3, locked: true, ..Default::default() },
        screens::ServerRow { name: "192.168.0.9".into(), foreign: true, ..Default::default() },
    ];
    let lan = screens::network_lan(&set, &rows, 2, (1, 1), &["192.168.0.5".into()]).unwrap();
    ids(&lan, &["GridServers#0", "GridPlayers#0", "CardRefresh", "CardCreate", "CardBack", screens::ADDRESS_CARD, screens::CLEAR_CARD]);
    assert!(lan.runtime.disabled.contains("GridServers#1"), "another version cannot be joined");
    let server = screens::OnlineRow { name: "$f00A$fffB".into(), players: Some(3), mode: Some("RT_Cup"), light: Some(screens::Light::Green), ..Default::default() };
    let online = |tab, rows: usize, page| {
        let v = screens::OnlineValues { tab, rows: vec![server.clone(); rows], total: rows, page, notes: vec!["You have no favourites yet."], filter: "All", search: "x".into(), without_list: false };
        screens::network_online(&set, &v).unwrap()
    };
    let nav = ["CardSuggested", "CardFavorites", "CardAll", screens::KEY_CARD, screens::ADDRESS_CARD, "CardCreate", "CardBack"];
    let full = online(screens::OnlineTab::All, screens::ONLINE_PAGE, (2, 3));
    ids(&full, &nav);
    ids(&full, &["CardsGrid#0", "CardsGrid#7", "ButtonRefresh", "ButtonSearch", "ButtonFilterGameMode", "ButtonUp", "ButtonPrevPage", "ButtonNextPage"]);
    for gone in ["FrameScores", "FrameZones", "FrameZonesLadder", "FramePlayersLadder", "FrameLadder", "CardRankings", "ButtonOnlyPaying"] {
        assert!(full.root.find(gone).is_none(), "{gone} means nothing here");
    }
    for tab in [screens::OnlineTab::Favourites, screens::OnlineTab::Suggested] {
        let s = online(tab, screens::ONLINE_PAGE, (1, 1));
        ids(&s, &nav);
        ids(&s, &["CardsGrid#0", "CardsGrid#7", "CardRefresh"]);
        let cross = interact::targets(&s.root, &s.runtime).iter().any(|t| t.id == format!("CardsGrid#0/{}", screens::NOT_FAVOURITE));
        assert_eq!(cross, tab == screens::OnlineTab::Favourites);
        let part = |i: usize, id: &str| s.root.find(&format!("CardsGrid#{i}")).and_then(|c| c.find(id)).and_then(|c| c.extent()).unwrap();
        for i in 1..screens::ONLINE_PAGE {
            assert!(part(i, "QuadBgCard")[3] <= part(i - 1, "QuadBgCard")[1] + 1e-3, "card {i} lies on the one above");
        }
        // Menu x is mirrored: players, kind of game, name, light from left to right.
        let line = ["QuadBgHandle", "EnumRaceType", "EntryPureServerName"].map(|id| part(0, id));
        assert!(line[0][0] >= line[1][2] - 1e-3 && line[1][0] >= line[2][2], "{line:?}");
        assert!(line[2][2] > part(0, "EnumLevel")[2] + 0.4, "room for the name: {line:?}");
    }
    for (favourite, said, ping_ms) in [(Some(true), false, None), (Some(true), true, None), (Some(false), true, Some(5))] {
        let d = screens::network_join(full.clone(), &set, &screens::JoinValues { name: "B".into(), said, ping_ms, favourite, ..Default::default() }).unwrap();
        ids(&d, &["ButtonJoin", screens::FAVOURITE_BUTTON, "ButtonCancel"]);
        assert!(d.runtime.disabled.contains("ButtonSpectator"));
    }
    let v = screens::JoinValues {
        names: Some((vec!["Ada".into(); screens::JOIN_PLAYERS], (2, 5))),
        tracks: vec![screens::JoinTrack::default(); screens::JOIN_TRACKS],
        tracks_total: Some((40, (4, 4))),
        said: true,
        ..Default::default()
    };
    let d = screens::network_join(full.clone(), &set, &v).unwrap();
    ids(&d, &["ButtonJoin", "ButtonCancel", "ButtonPrevPagePlayers", "ButtonNextPagePlayers", "ButtonPrevPageChallenges"]);
    assert!(d.runtime.disabled.contains("ButtonNextPageChallenges"), "the last page");
    assert!(d.root.find(&format!("GridPlayers#{}", screens::JOIN_PLAYERS - 1)).is_some() && d.root.find(&format!("GridChallenges#{}", screens::JOIN_TRACKS - 1)).is_some());
    ids(&screens::network_key(full.clone(), &set).unwrap(), &["ButtonYes", "ButtonNo"]);
    ids(&screens::network_other_key(full.clone(), &set, 7, true).unwrap(), &["ButtonOk", "ButtonCancel"]);
    let create = screens::network_create(&set, &screens::CreateValues { name: "Wohnzimmer".into(), limit: screens::Limit::Time("5:00".into()), players: "8".into(), port: "23600".into(), models: Some("none".into()), ..Default::default() }).unwrap();
    ids(&create, &["EntryServerName", "EnumGameMode", "EntryTimeAttackLimit", "EntryMaxPlayers", "EntryPassword", "EntryNetPort", "EntryNetModels", "CardOk", "CardBack"]);
    assert!(create.root.find("EntryRoundPoints").is_none(), "the point limit belongs to rounds");
    assert!(create.root.find("EntryNetPublic").is_none(), "there is no list to put it on");
    let create = screens::network_create(&set, &screens::CreateValues { limit: screens::Limit::Time("5:00".into()), public: Some("No".into()), ..Default::default() }).unwrap();
    ids(&create, &["EntryNetPublic", "CardOk"]);
    assert!(create.root.find("EntryNetModels").is_none(), "without mods there are no 3D tracks to host");
    let join = screens::network_join(lan.clone(), &set, &screens::JoinValues { name: "Wohnzimmer".into(), players: (3, 8), ..Default::default() }).unwrap();
    ids(&join, &["ButtonJoin", "ButtonCancel"]);
    ids(&screens::network_password(lan.clone(), &set, 3, true).unwrap(), &["ButtonOk", "ButtonCancel"]);
    let address = screens::network_address(lan.clone(), &set, "_").unwrap();
    ids(&address, &["ButtonOk", "ButtonCancel"]);
    assert!(address.runtime.is_literal("/EntryDlg") && address.runtime.editable.contains("/EntryDlg"), "an empty field shows its cursor");
    let window = address.root.find("FrameAskString").unwrap();
    let y = |id: &str| window.find(id).and_then(|i| i.extent()).map(|e| (e[1] + e[3]) * 0.5).unwrap();
    // The buttons have a `QuadBg` each; the window's is the largest.
    fn quads(i: &tmf_menu::model::Item, out: &mut Vec<[f32; 4]>) {
        out.extend(i.extent().filter(|_| i.id.as_deref() == Some("QuadBg")));
        i.children.iter().for_each(|c| quads(c, out));
    }
    let mut all = Vec::new();
    quads(window, &mut all);
    let quad = all.into_iter().max_by(|a, b| ((a[2] - a[0]) * (a[3] - a[1])).total_cmp(&((b[2] - b[0]) * (b[3] - b[1])))).unwrap();
    assert!(y("EntryDlg") > y("ButtonOk") && [y("EntryDlg"), y("ButtonOk")].iter().all(|v| (quad[1]..quad[3]).contains(v)), "{} {} in {quad:?}", y("EntryDlg"), y("ButtonOk"));
    let seats = [Some(screens::ProfileCard { name: "Ada", avatar: None, active: false, account: None }), None, None];
    let seated = screens::hotseat_create(&set, &seats, &screens::HotSeatLimit::Time("5:00".into())).unwrap();
    let t = interact::targets(&seated.root, &seated.runtime);
    let top = |i: usize| t.iter().find(|t| t.id == format!("GridPlayerProfiles#{i}")).unwrap().rect;
    assert!((top(0)[1] - top(1)[1]).abs() < 0.003 && (top(0)[3] - top(1)[3]).abs() < 0.003, "{:?} {:?}", top(0), top(1));
    ids(&screens::network_connecting(lan, &set).unwrap(), &["ButtonAbort"]);
    let v = screens::LobbyValues {
        title: "Waiting room",
        list: "Players",
        back: "Quit",
        more: vec![(screens::READY_CARD, "Ready", "Launch"), (screens::FETCH_CARD, "Get the track", "Browse")],
        targets: (vec![1], vec![1], false),
        server: "Wohnzimmer".into(),
        rows: vec![("Track:", "A01".into()), ("Mode:", "Runden".into())],
        notes: vec!["1".into(), "2".into()],
        players: vec!["Ada".into(), "Bob".into()],
        total: 2,
        page: (1, 1),
        cards: [Some(("Start", "Launch")), None],
    };
    let lobby = screens::network_lobby(&set, &v).unwrap();
    ids(&lobby, &["CardRefresh", "CardBack", screens::READY_CARD, screens::FETCH_CARD, "EntryLobby1", "EntryLobbyNote1"]);
    assert!(lobby.root.find("EntryLobby1").is_some() && lobby.root.find("EntryLobbyNote1").is_some());
}

#[test]
#[ignore]
fn the_pages_of_a_split_screen_cup() {
    use tmf_menu::set::MenuSet;
    use tmf_menu::{interact, screens};
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let game = tmf_paths::game_dir_of(&dir);
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let mut set = MenuSet::load(&packs, &game, "de").expect("menu set");
    let cup = screens::by_name(&mut set, &packs, &game, "split-cup").unwrap();
    let next = screens::by_name(&mut set, &packs, &game, "split-cup-next").unwrap();
    for (s, wanted) in [
        (&cup, &["EntryLobby0", "EntryLobby3", "GridPlayers#0", "GridPlayers#1/ButtonCupUp", "GridPlayers#0/ButtonCupDown", "GridPlayers#7/ButtonCupRemove", "CardRefresh", "CardCreate", screens::CUP_CLEAR_CARD, "CardBack"][..]),
        (&next, &["GridChallenges#0", "GridChallenges#14", "ButtonNext", screens::CUP_LIST_CARD, screens::CUP_SEARCH_CARD, "CardBack"][..]),
    ] {
        let t = interact::targets(&s.root, &s.runtime);
        for w in wanted {
            let hit = t.iter().find(|t| t.id == *w).unwrap_or_else(|| panic!("{w} missing in {:?}", t.iter().map(|t| &t.id).collect::<Vec<_>>()));
            let [x0, y0, x1, y1] = hit.rect;
            assert!(hit.enabled && x0 > -1.4 && x1 < 1.4 && y0 > -1.0 && y1 < 1.0, "{w} at {:?}", hit.rect);
        }
        assert!(t.iter().all(|t| !t.id.starts_with("CardDifficulty") || [screens::CUP_LIST_CARD, screens::CUP_SEARCH_CARD].contains(&t.id.as_str())), "one card for the list, one for the search");
    }
    // All lines stay in the left window.
    let floor = cup.root.find("FrameServers").and_then(|f| f.find("QuadBgCardList")).and_then(|q| q.extent()).unwrap()[1];
    for n in 0..2 {
        let line = cup.root.find(&format!("EntryLobbyNote{n}")).and_then(|i| i.extent()).unwrap();
        assert!(line[1] >= floor, "note {n}: {line:?} below {floor}");
    }
}

#[test]
#[ignore]
fn the_checklist_fits_the_screen_and_every_line_can_be_clicked() {
    use tmf_menu::set::MenuSet;
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let mut set = MenuSet::load(&packs, &tmf_paths::game_dir_of(&dir), "de").expect("menu set");
    for (screen, rows, grey) in [("checklist", 8, &[3][..]), ("checklist-solo", 4, &[1, 2])] {
        let s = tmf_menu::screens::by_name(&mut set, &packs, &tmf_paths::game_dir_of(&dir), screen).unwrap();
        let targets = tmf_menu::interact::targets(&s.root, &s.runtime);
        let of = |id: String| targets.iter().find(|t| t.id == id).unwrap_or_else(|| panic!("{id}"));
        let mut boxes = Vec::new();
        for n in 0..rows {
            let (row, label) = (of(format!("CheckRow#{n}")), of(format!("LabelRow#{n}")));
            assert!(!row.pointer_only && label.pointer_only, "with keys every line is one step");
            assert_eq!((row.enabled, label.enabled), (!grey.contains(&n), !grey.contains(&n)), "row {n}");
            boxes.extend([row.rect, label.rect]);
        }
        let of_item = |id: String| s.root.find(&id).and_then(|i| i.extent()).unwrap_or_else(|| panic!("{id}"));
        boxes.push(of_item("LabelAbout".into()));
        boxes.extend(["ButtonOk", "ButtonCancel"].map(|b| of(b.into()).rect));
        for n in 0..rows {
            assert_eq!(s.root.find(&format!("LabelWhy#{n}")).is_some(), grey.contains(&n), "a reason under every grey row");
        }
        for (i, a) in boxes.iter().enumerate() {
            assert!(a[0] > -0.75 && a[2] < 0.75 && a[1] > -0.7 && a[3] < 0.7, "{screen} {i} {a:?}");
            for b in &boxes[i + 1..] {
                let apart = a[2] <= b[0] + 0.01 || b[2] <= a[0] + 0.01 || a[3] <= b[1] + 0.01 || b[3] <= a[1] + 0.01;
                assert!(apart, "{screen}: {a:?} lies over {b:?}");
            }
        }
    }
}

#[test]
#[ignore]
fn split_screen_card_and_setup_page() {
    use tmf_menu::screens;
    use tmf_menu::set::MenuSet;
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    let set = MenuSet::load(&packs, &tmf_paths::game_dir_of(&dir), "de").expect("menu set");
    let party = screens::party(&set).unwrap();
    let y = |id: &str| party.root.find(id).unwrap_or_else(|| panic!("{id}")).pos[1];
    let pitch = 0.15625;
    assert!((y("CardHotSeat") - y(screens::SPLIT_CARD) - pitch).abs() < 1e-4);
    assert!((y(screens::SPLIT_CARD) - y("CardLan") - pitch).abs() < 1e-4);
    let seats = [
        Some(screens::SplitSeat { name: "A", avatar: None, device: Some("Tastatur"), keys: true }),
        Some(screens::SplitSeat { name: "B", avatar: None, device: None, keys: false }),
        None,
    ];
    let v = screens::SplitSettings { mode: "Time Attack", time_limit: Some("5:00"), count: None, layout: "Four views", layout_fixed: true, extra: None, note: None };
    let s = screens::split_create(&set, &seats, &v).unwrap();
    assert_eq!(s.root.find("GridPlayerProfiles").unwrap().children.len(), 3);
    let pos = |id: &str| s.root.find(id).unwrap_or_else(|| panic!("{id}")).pos;
    assert_eq!(pos("EnumSplitLayout")[1], pos("EnumGameMode")[1], "the layout stands beside the game mode");
    assert!(pos("EnumSplitLayout")[0] < pos("EnumGameMode")[0] && pos("EnumGameMode")[0] < pos("EnumSplitPlayers")[0]);
    assert!(pos("EntryTimeLimit")[1] < pos("EnumGameMode")[1] && !s.runtime.hidden.contains("FrameTimeLimit"));
    assert!(s.runtime.hidden.contains("FrameRounds"), "no count in Time Attack");
    assert!(s.runtime.disabled.contains("EnumSplitLayout"));
    assert!(s.root.find("EnumSplitExtra").is_none(), "no add-on, no row");
    let with = screens::split_create(&set, &seats, &screens::SplitSettings { extra: Some("Portale"), ..v }).unwrap();
    let box_of = |id: &str| with.root.find(id).and_then(|i| i.extent()).unwrap_or_else(|| panic!("{id}"));
    for (a, b) in [("LabelSplitExtra", "LabelSplitPlayers"), ("EnumSplitExtra", "EnumSplitPlayers"), ("EnumSplitExtra", "EntryTimeLimit")] {
        let (a, b) = (box_of(a), box_of(b));
        let apart = a[2] <= b[0] + 1e-3 || b[2] <= a[0] + 1e-3 || a[3] <= b[1] + 1e-3 || b[3] <= a[1] + 1e-3;
        assert!(apart, "{a:?} lies over {b:?}");
    }
    let four = [0; 4].map(|_| Some(screens::SplitSeat { name: "A", avatar: None, device: None, keys: false }));
    let noted = screens::split_create(&set, &four, &screens::SplitSettings { note: Some("a\nb"), ..v }).unwrap();
    let note = noted.root.find("LabelSplitNote").and_then(|i| i.extent()).expect("note");
    let start = noted.root.find("CardOk").and_then(|i| i.extent()).unwrap();
    assert!(s.root.find("LabelSplitNote").is_none() && start[3] < note[1]);
    for t in tmf_menu::interact::targets(&noted.root, &noted.runtime).iter().filter(|t| t.id.starts_with("GridPlayerProfiles")) {
        assert!(note[3] < t.rect[1], "{} {:?} lies over the note {note:?}", t.id, t.rect);
    }
    // A profile seat: the card (profile choice), its device line and its remove cross are separate targets, the
    // device line inside the card and on top of it.
    let t = tmf_menu::interact::targets(&s.root, &s.runtime);
    let ids: Vec<&str> = t.iter().map(|t| t.id.as_str()).collect();
    for k in 0..2 {
        let card = t.iter().position(|t| t.id == format!("GridPlayerProfiles#{k}")).unwrap_or_else(|| panic!("card {k}: {ids:?}"));
        let line = t.iter().position(|t| t.id == format!("GridPlayerProfiles#{k}/EntryLogin")).unwrap_or_else(|| panic!("line {k}: {ids:?}"));
        assert!(t.iter().any(|t| t.id == format!("GridPlayerProfiles#{k}/ButtonRemove")));
        let (c, l) = (t[card].rect, t[line].rect);
        let centre = [(l[0] + l[2]) * 0.5, (l[1] + l[3]) * 0.5];
        println!("card {k} {c:?} line {l:?}");
        assert!(c[0] <= centre[0] && centre[0] <= c[2] && c[1] <= centre[1] && centre[1] <= c[3], "card {c:?} line {l:?}");
        let top = t.iter().rposition(|t| t.rect[0] <= centre[0] && centre[0] <= t.rect[2] && t.rect[1] <= centre[1] && centre[1] <= t.rect[3]);
        assert_eq!(top, Some(line), "the device line wins over the card");
        let keys = t.iter().find(|t| t.id == format!("GridPlayerProfiles#{k}/EntryKeys")).map(|t| t.rect);
        assert_eq!(keys.is_some(), k == 0);
        assert!(keys.is_none_or(|r| r[0] >= l[2] - 1e-4 && r[2] <= c[2]), "beside the device {l:?}: {keys:?}");
    }
    assert!(!ids.contains(&"GridPlayerProfiles#2/EntryLogin"), "an empty seat has no device line");
}

/// The waiting message keeps text, bar and button inside the frame's own window.
#[test]
#[ignore]
fn wait_message_stays_in_its_window() {
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let set = tmf_menu::set::MenuSet::load(&packs(), &tmf_paths::game_dir_of(&dir), "de").unwrap();
    for (progress, abortable) in [(Some(0.5), true), (Some(0.5), false), (None, true), (None, false)] {
        let s = tmf_menu::screens::wait_message(None, &set, "Computing shadows", progress, abortable).unwrap();
        let window = s.root.children.iter().find(|c| c.id.as_deref() == Some("QuadBg")).and_then(|w| w.extent()).unwrap();
        let mut last = window[3];
        for id in ["LabelMessageDlg", "Progress", "ButtonAbort"] {
            if id == "Progress" && progress.is_none() || id == "ButtonAbort" && !abortable {
                continue;
            }
            let mut e = s.root.find(id).and_then(|i| i.extent()).unwrap_or_else(|| panic!("{id}"));
            if id == "LabelMessageDlg" {
                e[1] = e[3] - 0.036;
            }
            println!("{id} {e:?} in {window:?}");
            assert!(e[0] >= window[0] && e[2] <= window[2] && e[1] >= window[1] && e[3] <= last, "{id}");
            last = e[1];
        }
    }
}

/// The third editor stands below the original's two, inside the grown window.
#[test]
#[ignore]
fn own_editor_stays_in_the_window() {
    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let set = tmf_menu::set::MenuSet::load(&packs(), &tmf_paths::game_dir_of(&dir), "de").unwrap();
    let s = tmf_menu::screens::choose_editor(None, &set, true, true, true).unwrap();
    let grown = s.runtime.grow["FrameDialogChooseEditor>QuadBg"];
    let window = s.root.children.iter().find(|c| c.id.as_deref() == Some("QuadBg")).and_then(|w| w.extent()).unwrap();
    let [simple, advanced, own] = ["ButtonSimple", "ButtonAdvanced", "ButtonOpenTmf"].map(|id| s.root.find(id).and_then(|i| i.extent()).unwrap());
    println!("{simple:?} {advanced:?} {own:?} in {window:?} grown by {grown}");
    assert!(own[3] < simple[1].min(advanced[1]) && own[1] > window[1] - grown && own[0] > window[0] && own[2] < window[2]);
}

/// The states of the MediaTracker's icons share one texture and differ in the colour of their shader.
#[test]
#[ignore]
fn tracker_icons_take_the_colour_of_their_shader() {
    let packs = packs();
    let mut lib = Library::new(&packs, archive::Options::default());
    let mut tex = tmf_menu::texture::Textures::new(&packs);
    let a = lib.load(r"Interface\Func\FuncEnum\TrackerIcons.FuncEnum.Gbx").unwrap();
    let a = tmf_menu::style::load_atlas(&mut lib, &mut tex, &NodeRef { archive: a, index: 0 }).unwrap();
    println!("{:?} {:?}", a.states, a.tints);
    // No atlas of the menus changes by it.
    let sheet = tmf_menu::style::StyleSheet::load(&mut lib, &mut tex);
    for (name, st) in &sheet.styles {
        let tinted = st.atlas.as_ref().is_some_and(|a| a.name != "TrackerIcons" && a.tints.iter().any(|t| *t != [1.0; 3]));
        assert!(!tinted, "{name}: {:?}", st.atlas.as_ref().map(|a| (&a.name, &a.tints)));
    }
    let grey = |state: usize| (a.tint_for(state)[0] * 255.0).round();
    assert_eq!([grey(0), grey(2), grey(4)], [191.0, 150.0, 102.0]);
}

/// Every letter is drawn as wide as its picture: a "J", which reaches left of the pen, was squeezed.
#[test]
#[ignore]
fn letters_are_as_wide_as_their_pictures() {
    let packs = packs();
    let mut lib = Library::new(&packs, archive::Options::default());
    let mut tex = tmf_menu::texture::Textures::new(&packs);
    let font = tmf_menu::scene::Font::load(&mut lib, &mut tex, r"Menu\Media\Font\United.Font.Gbx").expect("font");
    let scale = |c: char| {
        let g = &font.glyphs[&(c as u32)];
        (g.uv[2] - g.uv[0]).abs() / g.width
    };
    for c in ('A'..='Z').chain('a'..='z').chain('0'..='9').chain("ÄÖÜäöüßîï".chars()) {
        assert!((scale(c) / scale('H') - 1.0).abs() < 0.01, "{c}: {}", scale(c) / scale('H'));
    }
}

/// Lines that break at the width of the window count too: the buttons stay below the text in every language.
#[test]
#[ignore]
fn the_buttons_of_a_question_stay_below_its_text() {
    use tmf_menu::{scene, screens, set::MenuSet};

    let dir = tmf_paths::find_packs(None).expect("Packs folder");
    let packs = tmf_pak::PackSet::open(&dir).expect("packs");
    for lang in ["en", "de", "fr", "ru"] {
        let set = MenuSet::load(&packs, &tmf_paths::game_dir_of(&dir), lang).expect("menu set");
        let long = "A question of many words that is written in one line and has to break at the width of the window, once more and again.";
        for (w, h) in [(1920, 1080), (2560, 1440), (1280, 1024)] {
            let page = screens::Screen::new(&set, "FrameNetworkLan").unwrap();
            let key = screens::network_key(page, &set).unwrap();
            for (name, s) in [("key", key), ("long", screens::ask_yes_no(&set, long).unwrap()), ("short", screens::ask_yes_no(&set, "Quit?").unwrap())] {
                let quads = |hidden: &[&str]| {
                    let mut r = s.runtime.clone();
                    hidden.iter().for_each(|i| r.hide(i));
                    scene::draw(&s.root, &set.assets, &r, w, h).quads.iter().map(|q| (format!("{q:?}"), q.rect)).collect::<Vec<_>>()
                };
                let only = |all: &[(String, [f32; 4])], less: &[(String, [f32; 4])]| -> Vec<[f32; 4]> {
                    all.iter().filter(|q| !less.iter().any(|o| o.0 == q.0)).map(|q| q.1).collect()
                };
                let (all, no_text) = (quads(&[]), quads(&["LabelMessage"]));
                let text = only(&all, &no_text);
                let buttons = only(&no_text, &quads(&["LabelMessage", "ButtonYes", "ButtonNo"]));
                assert!(!text.is_empty() && !buttons.is_empty(), "{lang} {name}");
                let bottom = text.iter().map(|r| r[3]).fold(f32::MIN, f32::max);
                let top = buttons.iter().map(|r| r[1]).fold(f32::MAX, f32::min);
                assert!(bottom <= top, "{lang} {name} {w}x{h}: text to {bottom}, buttons from {top}");
            }
        }
    }
}
