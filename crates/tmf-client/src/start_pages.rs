//! What the middle of the main menu shows (`screens::front`): the add-ons, each with a way to where it is switched on,
//! what is new in this version, and a newer version the launcher has found. Nothing here asks the net.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use tmf_menu::draw::Rgba;
use tmf_menu::interact::{Input, MenuState};
use tmf_menu::screens::{self, FrontPage};
use tmf_ui::addons::{ALL, Addon, Addons};

use super::{MenuFront, Request, SPLIT_FRAME, UiSound, menu_modes};
use crate::catalog::Catalog;

const TURN: Duration = Duration::from_secs(10);
/// The launcher has the switch, and on phones there is none.
const HERE: bool = !cfg!(target_os = "android");
/// Kept no larger than the launcher keeps them.
const PICTURE: [u32; 2] = [960, 540];

pub(crate) static PICTURES: [(&str, &[u8]); ALL.len()] = [
    ("kart", include_bytes!("../../tmf-launcher/assets/addons/kart.jpg")),
    ("portal", include_bytes!("../../tmf-launcher/assets/addons/portal.jpg")),
    ("coop", include_bytes!("../../tmf-launcher/assets/addons/coop.jpg")),
    ("machines", include_bytes!("../../tmf-launcher/assets/addons/machines.jpg")),
    ("firstperson", include_bytes!("../../tmf-launcher/assets/addons/firstperson.jpg")),
    ("track3d", include_bytes!("../../tmf-launcher/assets/addons/track3d.jpg")),
    ("collision", include_bytes!("../../tmf-launcher/assets/addons/collision.jpg")),
    ("football", include_bytes!("../../tmf-launcher/assets/addons/football.jpg")),
];

const LOGO: (&str, &[u8]) = ("opentmf", include_bytes!("../../../assets/brand/opentmf-front.jpg"));

/// The version [`NEWS`] tells of, without a preview suffix. For a release set the number and the points together; until
/// then the first page has no news rather than old ones.
const NEWS_OF: &str = "0.5.0";

/// What is new, 3 to 5 points: heading and one sentence, both msgids of `screens::own_texts`.
static NEWS: &[(&str, &str)] = &[
    ("|News|Car Football", "Two teams, one big ball, two goals: alone, in split screen and on servers."),
    ("|News|Portal campaign", "Tracks from easy to hard, over water, up towers and through gates."),
    ("|News|Tracks that move", "Gates, platforms, jump plates and switches, placed in the editor."),
    ("|News|Public servers", "Join from the list, race for places and vote for the next track."),
    ("|News|Eight ghosts at once", "Drop replays on the window to race them; all your tracks and medals in the launcher."),
];

/// The newer version the launcher knows of, handed over at the start of the game.
const UPDATE: &str = "TMF_UPDATE";

#[derive(Clone, Debug, PartialEq)]
struct Slide {
    page: FrontPage,
    /// One of [`PICTURES`] or [`LOGO`].
    picture: &'static str,
    addon: Option<&'static str>,
}

pub(super) struct StartPages {
    on: bool,
    slides: Vec<Slide>,
    at: usize,
    since: Instant,
    /// Window the pages were made for.
    size: (u32, u32),
    /// The last input was a key: the page then stays while one of its controls has the focus.
    keys: bool,
    pictures: HashMap<&'static str, usize>,
    loader: Option<Receiver<(&'static str, Rgba)>>,
    update: Option<String>,
    /// "Add this one?" is open.
    asking: Option<&'static str>,
}

impl Default for StartPages {
    fn default() -> Self {
        StartPages {
            on: false,
            slides: Vec::new(),
            at: 0,
            since: Instant::now(),
            size: (0, 0),
            keys: false,
            pictures: HashMap::new(),
            loader: None,
            update: std::env::var(UPDATE).ok().filter(|v| is_version(v)),
            asking: None,
        }
    }
}

fn is_ours(id: &str) -> bool {
    [screens::FRONT_CARD, screens::FRONT_PREV, screens::FRONT_NEXT].contains(&id)
}

fn is_version(v: &str) -> bool {
    v.len() <= 32 && v.starts_with(|c: char| c.is_ascii_digit()) && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
}

fn news(version: &str) -> &'static [(&'static str, &'static str)] {
    if version.split('-').next() == Some(NEWS_OF) { NEWS } else { &[] }
}

/// An add-on in at most two short sentences; the launcher has the long ones.
fn short(id: &str) -> &'static str {
    match id {
        "kart" => "Item boxes on the track: drive through one and use what you get.",
        "portal" => "Place two linked portals and drive through at full speed.",
        "coop" => "Some ways only open when both players do their part.",
        "machines" => "Gates, platforms and jump plates move on tracks that have them.",
        "firstperson" => "Camera 3 becomes the view from the driver's seat.",
        "track3d" => "Drive on your own 3D models instead of tracks made of blocks.",
        "collision" => "The cars touch and push each other in split screen.",
        "football" => "Two teams, one big ball, two goals, on a track with a pitch.",
        _ => "",
    }
}

/// What the card of an add-on says.
fn card(a: &Addon, added: &Addons) -> [&'static str; 2] {
    match a.id {
        _ if !added.has(a.id) => ["Add", "Switches the add-on on"],
        "firstperson" => ["Solo", "Camera 3 in every race"],
        "track3d" | "machines" => ["Editors", "Build and drive own tracks"],
        _ => ["Choose", "Party Play, split screen"],
    }
}

fn addon_slide(a: &'static Addon, added: &Addons, tr: &dyn Fn(&str) -> String) -> Slide {
    let name = if a.id == "track3d" { tr("|Modes|3D Tracks") } else { tr(a.name) };
    let title = tr("%1 (preview)").replace("%1", &name);
    let page = FrontPage { title, picture: None, text: tr(short(a.id)), card: Some(card(a, added).map(tr)), ..Default::default() };
    Slide { page, picture: a.id, addon: Some(a.id) }
}

/// The game starts with the logo and what is new, then the portals; the rest of the news comes last.
fn order(mut news: Vec<Slide>, mut addons: Vec<Slide>) -> Vec<Slide> {
    addons.sort_by_key(|s| s.addon != Some("portal"));
    let rest = news.split_off(news.len().min(1));
    news.into_iter().chain(addons).chain(rest).collect()
}

impl MenuFront {
    pub fn set_start_pages(&mut self, on: bool, catalog: &Catalog) {
        let on = on && HERE;
        if on == self.pages.on {
            return;
        }
        self.pages.on = on;
        if on && self.pages.pictures.is_empty() && self.pages.loader.is_none() {
            let (tx, rx) = channel();
            self.pages.loader = Some(rx);
            std::thread::spawn(move || {
                for (id, file) in std::iter::once(LOGO).chain(PICTURES) {
                    if let Some(img) = screens::front_picture(file, PICTURE)
                        && tx.send((id, img)).is_err()
                    {
                        return;
                    }
                }
            });
        }
        if self.main_open() {
            self.build(catalog);
        }
    }

    /// The main page is in view with nothing over it.
    fn main_open(&self) -> bool {
        let modal = |s: &screens::Screen| s.runtime.modal.is_some();
        self.race.is_none() && !self.hud_on && !self.loading_on && self.nav.current() == "FrameMain" && self.screen.as_ref().is_some_and(|s| !modal(s))
    }

    /// Fills the middle of a main page that is being built.
    pub(super) fn add_start_page(&mut self, s: &mut screens::Screen) {
        self.pages.asking = None;
        let Some(d) = self.data.as_ref().filter(|_| self.pages.on) else { return };
        let tr = |m: &str| d.set.assets.catalog.tr(m).to_string();
        let version = env!("CARGO_PKG_VERSION");
        // The number of the picture is set when the page is painted.
        let page = |title: &str, version: &str| FrontPage { title: tr(title).replace("%1", version), picture: Some(0), ..Default::default() };
        let points: Vec<(String, String)> = news(version).iter().map(|(head, text)| (tr(head), tr(text))).collect();
        let news = screens::front_pages(&d.set, &page("New in %1", NEWS_OF), &points, [self.size.0, self.size.1]);
        let mut news: Vec<Slide> = news.into_iter().map(|page| Slide { page, picture: LOGO.0, addon: None }).collect();
        if let Some(v) = &self.pages.update {
            let text = tr("The launcher installs the new version.");
            news.insert(0, Slide { page: FrontPage { text, ..page("OpenTMF %1 is available", v) }, picture: LOGO.0, addon: None });
        } else if news.is_empty() {
            news.push(Slide { page: page("OpenTMF %1", version), picture: LOGO.0, addon: None });
        }
        self.pages.slides = order(news, ALL.iter().map(|a| addon_slide(a, &self.addons, &tr)).collect());
        self.pages.size = self.size;
        self.pages.at = self.pages.at.min(self.pages.slides.len() - 1);
        self.pages.since = Instant::now();
        self.paint_start_page(s);
    }

    fn paint_start_page(&self, s: &mut screens::Screen) {
        let Some(slide) = self.pages.slides.get(self.pages.at) else { return };
        let picture = self.pages.pictures.get(slide.picture).copied();
        s.front(&FrontPage { picture, ..slide.page.clone() }, self.size.0 as f32 / self.size.1 as f32);
    }

    /// Shows the page at hand on the main page in view; focus and pointer stay.
    fn show_start_page(&mut self) {
        let Some(mut s) = self.screen.take() else { return };
        self.paint_start_page(&mut s);
        let focus = self.state.focused().map(|t| t.id.clone());
        self.state = MenuState::with_runtime(&s.root, &s.runtime);
        if let Some(id) = focus {
            self.state.focus_id(&id);
        }
        if self.takes_pointer() && !self.pages.keys {
            let vp = self.viewport();
            self.state.handle(vp, Input::PointerMove(self.cursor));
        }
        self.screen = Some(s);
        self.dirty = true;
    }

    fn turn_start_page(&mut self, back: bool) {
        let n = self.pages.slides.len().max(1);
        self.pages.at = (self.pages.at + if back { n - 1 } else { 1 }) % n;
        self.pages.since = Instant::now();
        self.show_start_page();
    }

    pub(super) fn start_page_input(&mut self, input: Input) {
        self.pages.keys = matches!(input, Input::Key(_));
    }

    /// The player is at the page: it waits.
    fn start_page_in_use(&self) -> bool {
        let p = self.viewport().menu(self.cursor[0], self.cursor[1]);
        let pointer = self.takes_pointer() && screens::front_contains(p);
        pointer || self.pages.keys && self.state.focused().is_some_and(|t| is_ours(&t.id))
    }

    /// Once a frame: pictures that are ready, a new window shape, and the next page after a while.
    pub fn tick_start_pages(&mut self, catalog: &Catalog) {
        if self.data.is_none() || !self.pages.on {
            return;
        }
        let mut new = false;
        while let Some(got) = self.pages.loader.as_ref().map(Receiver::try_recv) {
            match got {
                Ok((id, img)) => {
                    let Some(d) = self.data.as_mut() else { return };
                    self.pages.pictures.insert(id, d.set.add_texture(img));
                    new |= self.pages.slides.get(self.pages.at).is_some_and(|s| s.picture == id);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(_) => self.pages.loader = None,
            }
        }
        if !self.main_open() {
            return;
        }
        if self.pages.size != self.size {
            self.build(catalog);
        } else if new {
            self.show_start_page();
        }
        if self.start_page_in_use() {
            self.pages.since = Instant::now();
        } else if !self.scripted && self.pages.since.elapsed() >= TURN {
            self.turn_start_page(false);
        }
    }

    pub(super) fn start_page_control(&mut self, base: &str, catalog: &Catalog) -> Vec<Request> {
        match base {
            screens::FRONT_PREV => self.turn_start_page(true),
            screens::FRONT_NEXT => self.turn_start_page(false),
            _ => {
                let Some(id) = self.pages.slides.get(self.pages.at).and_then(|s| s.addon) else { return Vec::new() };
                if self.addons.has(id) {
                    return self.go_to_addon(id, catalog);
                }
                self.ask_for_addon(id);
            }
        }
        Vec::new()
    }

    fn ask_for_addon(&mut self, id: &'static str) {
        let Some(d) = self.data.as_ref() else { return };
        let title = self.pages.slides.get(self.pages.at).map(|s| s.page.title.clone()).unwrap_or_default();
        let ask = screens::ask_yes_no(&d.set, &d.set.assets.catalog.tr("Add %1?").replace("%1", &title));
        let (Some(mut s), Some(ask)) = (self.screen.clone(), ask) else { return };
        s.overlay_screen(ask);
        self.show(s);
        self.pages.asking = Some(id);
        self.sounds.push(UiSound::DialogShown);
    }

    pub(super) fn start_page_asks(&self) -> bool {
        self.pages.asking.is_some()
    }

    pub(super) fn start_page_answer(&mut self, yes: bool, catalog: &Catalog) -> Vec<Request> {
        let id = self.pages.asking.take();
        self.build(catalog);
        let Some(id) = id.filter(|_| yes) else { return Vec::new() };
        self.addons.set_if_changed(id, true);
        let mut out = vec![Request::AddAddon(id)];
        out.extend(self.go_to_addon(id, catalog));
        out
    }

    /// Where an added add-on is chosen or used.
    fn go_to_addon(&mut self, id: &str, catalog: &Catalog) -> Vec<Request> {
        match id {
            "firstperson" => self.open_frame("FrameSoloCampaign", catalog),
            "track3d" | "machines" => self.open_frame("FrameEditors", catalog),
            _ => {
                let mut out = self.open_frame("FrameMultiLocal", catalog);
                out.extend(self.control("FrameMultiLocal", screens::SPLIT_CARD, catalog));
                if self.nav.current() == SPLIT_FRAME {
                    self.open_picker(menu_modes::Purpose::Split, catalog);
                }
                out
            }
        }
    }

    fn open_frame(&mut self, frame: &str, catalog: &Catalog) -> Vec<Request> {
        self.nav.stack.push(frame.into());
        self.on_action(tmf_menu::interact::MenuAction::Opened(frame.into()), catalog)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_belong_to_their_version_and_have_german_words() {
        assert_eq!(news(NEWS_OF), NEWS);
        assert_eq!(news(&format!("{NEWS_OF}-beta.1")), NEWS);
        assert!(news("0.4").is_empty() && news(&format!("{NEWS_OF}0")).is_empty());
        assert!((3..=5).contains(&NEWS.len()));
        for t in NEWS.iter().flat_map(|(a, b)| [*a, *b]) {
            assert!(screens::has_own_text("de", t), "{t}");
        }
        for t in ["%1 (preview)", "New in %1", "OpenTMF %1 is available", "The launcher installs the new version."] {
            assert!(screens::has_own_text("de", t), "{t}");
        }
    }

    #[test]
    fn only_a_version_is_taken_from_the_launcher() {
        assert!(is_version("0.5.0") && is_version("0.4.1-beta.2"));
        assert!(!is_version("") && !is_version("new one") && !is_version("1.0\nx") && !is_version(&"1".repeat(40)));
    }

    #[test]
    fn every_add_on_has_a_picture_and_german_words() {
        let mut both = Addons::default();
        for a in &ALL {
            assert!(PICTURES.iter().any(|(id, _)| *id == a.id), "{}", a.id);
            let new = card(a, &both);
            both.set(a.id, true);
            for [name, hint] in [new, card(a, &both)] {
                assert!(screens::has_own_text("de", hint), "{hint}");
                assert!(["Solo", "Editors"].contains(&name) || screens::has_own_text("de", name), "{name}");
            }
            let text = short(a.id);
            assert!(screens::has_own_text("de", text), "{}", a.id);
            assert!(!text.is_empty() && text.matches(". ").count() < 2 && text.len() < 100, "{text}");
        }
    }

    #[test]
    fn the_logo_comes_first_and_the_portals_second() {
        let slide = |t: &str, addon| Slide { page: FrontPage { title: t.into(), ..Default::default() }, picture: LOGO.0, addon };
        let titles = |v: Vec<Slide>| v.into_iter().map(|s| s.page.title).collect::<String>();
        let addons = || vec![slide("k", Some("kart")), slide("p", Some("portal")), slide("c", Some("coop"))];
        assert_eq!(titles(order(vec![slide("1", None), slide("2", None)], addons())), "1pkc2");
        assert_eq!(titles(order(vec![slide("1", None)], addons())), "1pkc");
        assert!(screens::front_picture(LOGO.1, PICTURE).is_some_and(|i| [i.width, i.height] == PICTURE));
    }

    fn quads(m: &mut MenuFront) -> String {
        m.dirty = true;
        format!("{:?}", m.draw().unwrap().0.quads)
    }

    /// `cargo test -p tmf-client start_pages -- --ignored` (needs the installed game).
    #[test]
    #[ignore]
    fn the_main_menu_turns_its_pages_and_every_click_leads_somewhere() {
        use tmf_menu::interact::Key;
        let packs = tmf_paths::find_packs(None).expect("Packs folder");
        let catalog = Catalog::start(None, Default::default());
        let mut m = MenuFront::start(Some(packs), "de".into(), None, true);
        m.resize(1920, 1080);
        while m.load.is_some() {
            m.poll(&catalog);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(m.error.is_none(), "{:?}", m.error);
        let today = {
            let d = m.data.as_mut().unwrap();
            let mut s = screens::by_name(&mut d.set, &d.packs, &d.game, "main").unwrap();
            s.grey_unavailable("FrameMain");
            s
        };
        // The same quads with the same pictures give the same image.
        let before = m.data.as_ref().unwrap().set.textures.len();
        assert!(!m.pages.on && m.pages.slides.is_empty());
        let off = quads(&mut m);
        let screen = m.screen.replace(today);
        assert_eq!(quads(&mut m), off, "switched off the page is the original's");
        m.screen = screen;

        assert_eq!(m.data.as_ref().unwrap().set.textures.len(), before, "switched off nothing is loaded");
        m.pages.update = Some("99.0.0".into());
        m.set_start_pages(true, &catalog);
        while m.pages.loader.is_some() {
            m.tick_start_pages(&catalog);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(m.pages.pictures.len(), ALL.len() + 1);
        assert_eq!([0, 1].map(|i| m.pages.slides[i].picture), [LOGO.0, "portal"]);
        let textures = m.data.as_ref().unwrap().set.textures.len();
        let n = m.pages.slides.len();
        assert!(n >= ALL.len() + 2, "{n} pages; are the news those of this version (NEWS_OF)?");
        assert!(m.pages.slides.iter().any(|s| s.page.title.contains("99.0.0")));
        for size in [(1920, 1080), (1280, 1024), (3440, 1440)] {
            m.resize(size.0, size.1);
            m.tick_start_pages(&catalog);
            for s in &m.pages.slides {
                let page = FrontPage { picture: Some(0), ..s.page.clone() };
                assert!(screens::front_fits(&m.data.as_ref().unwrap().set, &page, [size.0, size.1]), "{size:?} {page:?}");
            }
        }
        m.resize(1920, 1080);
        m.tick_start_pages(&catalog);
        let n = m.pages.slides.len();

        let click = |m: &mut MenuFront, id: &str| {
            assert!(m.state.focus_id(id), "{id}");
            m.input(Input::Key(Key::Activate), &catalog)
        };
        // The arrow keeps the focus, which shows in the picture.
        assert!(m.state.focus_id(screens::FRONT_NEXT));
        let first = quads(&mut m);
        for k in 1..=n {
            click(&mut m, screens::FRONT_NEXT);
            assert_eq!(m.pages.at, k % n);
            assert_eq!(quads(&mut m) == first, k == n);
        }
        click(&mut m, screens::FRONT_PREV);
        assert_eq!(m.pages.at, n - 1);

        let late = Instant::now().checked_sub(TURN).unwrap();
        m.pages.since = late;
        m.tick_start_pages(&catalog);
        assert_eq!(m.pages.at, n - 1, "an arrow has the focus of the keys");
        m.input(Input::PointerMove([960.0, 400.0]), &catalog);
        m.pages.since = late;
        m.tick_start_pages(&catalog);
        assert_eq!(m.pages.at, n - 1, "the pointer is on the page");
        m.input(Input::PointerMove([1900.0, 1000.0]), &catalog);
        m.pages.since = late;
        m.tick_start_pages(&catalog);
        assert_eq!(m.pages.at, 0);

        for i in 0..n {
            for a in [false, true] {
                m.pages.at = i;
                m.build(&catalog);
                let Some(id) = m.pages.slides[i].addon else {
                    assert!(!m.state.focus_id(screens::FRONT_CARD), "news lead nowhere");
                    continue;
                };
                let mut out = click(&mut m, screens::FRONT_CARD);
                if !a {
                    assert!(m.start_page_asks() && out.is_empty(), "{id}");
                    m.input(Input::Key(Key::Back), &catalog);
                    assert!(!m.start_page_asks() && !m.addons.has(id) && m.nav.current() == "FrameMain");
                    click(&mut m, screens::FRONT_CARD);
                    out = click(&mut m, "ButtonYes");
                    assert!(out.iter().any(|r| matches!(r, Request::AddAddon(x) if *x == id)), "{id}");
                }
                assert!(m.addons.has(id));
                let want = match id {
                    "firstperson" => "FrameSoloCampaign",
                    "track3d" | "machines" => "FrameEditors",
                    _ => SPLIT_FRAME,
                };
                assert_eq!(m.nav.current(), want, "{id}");
                assert_eq!(m.picker.is_some(), want == SPLIT_FRAME, "{id}");
                m.nav.stack.truncate(1);
            }
        }
        m.build(&catalog);
        m.set_start_pages(false, &catalog);
        assert_eq!(quads(&mut m), off);
        m.show_note("Quit", &catalog);
        assert!(m.screen.as_ref().unwrap().root.find("LabelFrontHead").is_none());
        assert!(m.data.as_ref().unwrap().set.textures.len() <= textures + 8, "pages load no pictures again");
    }
}
