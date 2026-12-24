//! Interaction with a menu screen: which controls react, hover/focus/pressed states, keyboard
//! navigation and the actions a click emits. No GPU, no packs: a [`MenuState`] works on the
//! [`Target`]s of a control tree, a [`Navigator`] turns activated targets into page changes and
//! [`MenuAction`]s for the client.
//!
//! In the data a clickable unit is a `CGameControlCard*` with a `CControlButton`
//! (`ButtonSelection`, style `CardSelectionButton`) covering it; the whole card is drawn in the
//! focus state (`NavButton` cell 17 instead of 9, focus text colours). Buttons outside cards
//! (pager arrows) are units of their own.

use std::collections::HashMap;

use crate::classes;
use crate::model::Item;
use crate::scene::{self, ItemPath, Runtime, Viewport, Visual};

/// A control that reacts to the pointer and keyboard.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    /// Path of the unit drawn in the target's state (the card, or the button itself).
    pub path: ItemPath,
    /// Card id, or the button id outside cards.
    pub id: String,
    /// Id of the button control.
    pub button: String,
    /// Hit rectangle in menu space (min x, min y, max x, max y; x mirrored as in the data).
    pub rect: [f32; 4],
    pub enabled: bool,
    /// A button inside a card that is its own target ([`Runtime::inner_buttons`]): clicked, never
    /// reached by the arrow keys (id `<card id>/<button id>`).
    pub pointer_only: bool,
}

impl Target {
    fn contains(&self, p: [f32; 2]) -> bool {
        p[0] >= self.rect[0] && p[0] <= self.rect[2] && p[1] >= self.rect[1] && p[1] <= self.rect[3]
    }

    /// Centre on screen orientation (x grows to the right).
    fn centre(&self) -> [f32; 2] {
        [-(self.rect[0] + self.rect[2]) * 0.5, (self.rect[1] + self.rect[3]) * 0.5]
    }
}

/// The interactive controls of a screen, in tree order (= tab order). Hidden subtrees and
/// buttons without a box are skipped. With an open dialog ([`Runtime::modal`]) only its
/// controls react.
pub fn targets(root: &Item, runtime: &Runtime) -> Vec<Target> {
    let mut out = Vec::new();
    let mut path = Vec::new();
    let start = match runtime.modal.as_deref() {
        Some(m) => match find_path(root, m, &mut path) {
            Some(it) => it,
            None => return out,
        },
        None => root,
    };
    collect(start, runtime, None, None, None, &mut path, &mut out);
    // The system overlay stays usable over dialogs and never takes part in arrow-key navigation.
    let mut overlay = Vec::new();
    if let Some(o) = find_path(root, SYSTEM_OVERLAY, &mut overlay) {
        if runtime.modal.is_some() {
            collect(o, runtime, None, None, None, &mut overlay.clone(), &mut out);
        }
        for t in out.iter_mut().filter(|t| t.path.starts_with(&overlay)) {
            t.pointer_only = true;
        }
    }
    out
}

/// Frame id of the system overlay ([`crate::set::SYSTEM_OVERLAY`]).
pub const SYSTEM_OVERLAY: &str = "FrameSystemOverlay";

fn find_path<'a>(it: &'a Item, id: &str, path: &mut ItemPath) -> Option<&'a Item> {
    if it.id.as_deref() == Some(id) {
        return Some(it);
    }
    for (i, c) in it.children.iter().enumerate() {
        path.push(i);
        if let Some(f) = find_path(c, id, path) {
            return Some(f);
        }
        path.pop();
    }
    None
}

fn collect<'a>(
    it: &'a Item,
    runtime: &Runtime,
    card: Option<&'a str>,
    card_path: Option<&ItemPath>,
    parent: Option<&str>,
    path: &mut ItemPath,
    out: &mut Vec<Target>,
) {
    if runtime.is_hidden(it, card, parent) {
        return;
    }
    let is_card = classes::is_kind_of(it.class, classes::CGAME_CONTROL_CARD);
    let own_path = path.clone();
    let (card, card_path) = if is_card { (it.id.as_deref(), Some(&own_path)) } else { (card, card_path) };
    let key = format!("{}/{}", card.unwrap_or(""), it.id.as_deref().unwrap_or(""));
    let slider = (classes::is_kind_of(it.class, classes::CCONTROL_SLIDER) || classes::is_kind_of(it.class, classes::CCONTROL_QUAD))
        && runtime.sliders.contains_key(&key)
        || [classes::CCONTROL_ENTRY, classes::CCONTROL_ENUM, classes::CCONTROL_LABEL].iter().any(|c| classes::is_kind_of(it.class, *c)) && runtime.clickable.contains(&key);
    // Rows of a list the screen made clickable ([`Runtime::clickable`] `/<list id>`): one target `<list id>#<row>`
    // each (the original selects an action of `ListInputs` by clicking its row).
    if it.class == classes::CCONTROL_LIST
        && let Some(id) = it.id.as_deref().filter(|id| runtime.clickable.contains(&format!("/{id}")))
    {
        for k in 0..runtime.list_rows.get(id).map_or(0, Vec::len) {
            if let Some(rect) = scene::list_row_rect(it, k) {
                out.push(Target { path: scene::list_row_path(path, k), id: format!("{id}#{k}"), button: id.to_string(), rect, enabled: true, pointer_only: false });
            }
        }
    }
    if (slider || classes::is_kind_of(it.class, classes::CCONTROL_BUTTON))
        && let Some((c, half)) = scene::geometry(it)
        && half[0] > 0.0
        && half[1] > 0.0
    {
        let button = it.id.clone().unwrap_or_default();
        let rect = [c[0] - half[0], c[1] - half[1], c[0] + half[0], c[1] + half[1]];
        if let Some(card_id) = card.filter(|_| runtime.inner_buttons.contains(&button)) {
            let id = format!("{card_id}/{button}");
            let enabled = !runtime.disabled.contains(&id);
            let pointer_only = !runtime.inner_keys.contains(&button);
            out.push(Target { path: path.clone(), id, button, rect, enabled, pointer_only });
        } else {
            let (unit, id) = match (card_path, card) {
                (Some(p), Some(c)) => (p.clone(), c.to_string()),
                _ => (path.clone(), button.clone()),
            };
            // One target per card: the first button wins (cards have one selection button).
            let text = classes::is_kind_of(it.class, classes::CCONTROL_LABEL);
            if !out.iter().any(|t: &Target| t.path == unit) {
                let enabled = !(runtime.disabled.contains(&id)
                    || card.is_none()
                        && (runtime.disabled.contains(&button)
                            || parent.is_some_and(|p| runtime.disabled.contains(&format!("{p}>{button}")))));
                out.push(Target { path: unit, id, button, rect, enabled, pointer_only: text });
            }
        }
    }
    for (i, ch) in it.children.iter().enumerate() {
        path.push(i);
        collect(ch, runtime, card, card_path, it.id.as_deref(), path, out);
        path.pop();
    }
}

/// Input events, pointer positions in window pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Input {
    PointerMove([f32; 2]),
    PointerDown([f32; 2]),
    PointerUp([f32; 2]),
    Key(Key),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    /// Enter / gamepad A: activates the focused target.
    Activate,
    /// Escape / gamepad B.
    Back,
}

/// What an input did on the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A target was clicked or activated by key (its id).
    Activated(String),
    Back,
}

/// Hover, focus and pressed state of one screen.
#[derive(Debug, Clone, Default)]
pub struct MenuState {
    pub targets: Vec<Target>,
    pub hover: Option<usize>,
    pub focus: Option<usize>,
    pub pressed: Option<usize>,
}

impl MenuState {
    pub fn new(root: &Item) -> MenuState {
        Self::with_runtime(root, &Runtime::default())
    }

    pub fn with_runtime(root: &Item, runtime: &Runtime) -> MenuState {
        Self::from_targets(targets(root, runtime))
    }

    pub fn from_targets(targets: Vec<Target>) -> MenuState {
        MenuState { targets, ..Default::default() }
    }

    pub fn focus_id(&mut self, id: &str) -> bool {
        self.focus = self.targets.iter().position(|t| t.id == id);
        self.focus.is_some()
    }

    /// Focus a dialog opens with: the first enabled card of the shallowest level of the open dialog (the original focuses
    /// the entry of the dialog's own level, not those inside its grid: the race menu opens on "Resume", the quit
    /// question on "Yes", the editor choice on "Simple"; reference shots of the original). Dialogs with sliders and
    /// pages (no open dialog) start without focus. Returns whether a target was focused.
    pub fn focus_default(&mut self, root: &Item, runtime: &Runtime) -> bool {
        let Some(modal) = runtime.modal.as_deref() else { return false };
        if let Some(id) = runtime.focus.as_deref()
            && self.focus_id(id)
        {
            return true;
        }
        let mut dialog = Vec::new();
        if find_path(root, modal, &mut dialog).is_none() {
            return false;
        }
        let own = |t: &&Target| t.path.starts_with(&dialog) && !t.pointer_only;
        let slider = |t: &Target| runtime.sliders.contains_key(&format!("/{}", t.id)) || runtime.sliders.keys().any(|k| k.ends_with(&format!("/{}", t.id)));
        if self.targets.iter().filter(own).any(slider) {
            return false;
        }
        let depth = self.targets.iter().filter(own).filter(|t| t.enabled).map(|t| t.path.len()).min();
        self.focus = depth.and_then(|d| self.targets.iter().position(|t| own(&t) && t.enabled && t.path.len() == d));
        self.focus.is_some()
    }

    pub fn focused(&self) -> Option<&Target> {
        self.focus.and_then(|i| self.targets.get(i))
    }

    fn hit(&self, vp: Viewport, px: [f32; 2]) -> Option<usize> {
        let p = vp.menu(px[0], px[1]);
        // Later targets are drawn on top in tree order; prefer them.
        self.targets.iter().rposition(|t| t.enabled && t.contains(p))
    }

    pub fn handle(&mut self, vp: Viewport, input: Input) -> Option<Event> {
        match input {
            Input::PointerMove(p) => {
                self.hover = self.hit(vp, p);
                if self.hover.is_some() {
                    self.focus = self.hover;
                }
                None
            }
            Input::PointerDown(p) => {
                self.hover = self.hit(vp, p);
                self.pressed = self.hover;
                if self.hover.is_some() {
                    self.focus = self.hover;
                }
                None
            }
            Input::PointerUp(p) => {
                let hit = self.hit(vp, p);
                let pressed = self.pressed.take();
                match (pressed, hit) {
                    (Some(a), Some(b)) if a == b => Some(Event::Activated(self.targets[a].id.clone())),
                    _ => None,
                }
            }
            Input::Key(Key::Back) => Some(Event::Back),
            Input::Key(Key::Activate) => self.focused().filter(|t| t.enabled).map(|t| Event::Activated(t.id.clone())),
            Input::Key(k) => {
                self.focus = self.step(k).or(self.focus);
                None
            }
        }
    }

    /// Nearest enabled target in direction `k` from the focused one (screen orientation);
    /// without focus the first target.
    fn step(&self, k: Key) -> Option<usize> {
        let Some(from) = self.focused() else { return self.targets.iter().position(|t| t.enabled && !t.pointer_only) };
        let o = from.centre();
        let dir = match k {
            Key::Up => [0.0, 1.0],
            Key::Down => [0.0, -1.0],
            Key::Left => [-1.0, 0.0],
            Key::Right => [1.0, 0.0],
            _ => return None,
        };
        let mut best: Option<(f32, usize)> = None;
        for (i, t) in self.targets.iter().enumerate() {
            if Some(i) == self.focus || !t.enabled || t.pointer_only {
                continue;
            }
            let c = t.centre();
            let d = [c[0] - o[0], c[1] - o[1]];
            let along = d[0] * dir[0] + d[1] * dir[1];
            if along <= 1e-4 {
                continue;
            }
            let across = (d[0] * dir[1] - d[1] * dir[0]).abs();
            // Off-axis distance counts double so a column is walked before jumping sideways.
            let score = along + 2.0 * across;
            if best.is_none_or(|(s, _)| score < s) {
                best = Some((score, i));
            }
        }
        best.map(|(_, i)| i)
    }

    /// Visual states for [`crate::scene::draw_with`].
    pub fn visuals(&self) -> HashMap<ItemPath, Visual> {
        let mut m = HashMap::new();
        for t in &self.targets {
            if !t.enabled {
                m.insert(t.path.clone(), Visual::Disabled);
            }
        }
        if let Some(i) = self.focus.or(self.hover) {
            m.insert(self.targets[i].path.clone(), Visual::Focus);
        }
        if let Some(i) = self.pressed {
            m.insert(self.targets[i].path.clone(), Visual::Pressed);
        }
        m
    }
}

/// What the client has to do after an activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuAction {
    /// The navigator opened this frame (already applied).
    Opened(String),
    /// The navigator went back to this frame (already applied).
    Closed(String),
    Quit,
    /// Play campaign track `index` of the shown list (solo screen).
    StartTrack(usize),
    /// Select a difficulty/campaign group `index` (the client refills the track grid).
    SelectGroup(usize),
    /// Campaign `index` of the campaign list was chosen; the navigator has opened `FrameSolo`
    /// (the client fills it with that campaign).
    SelectCampaign(usize),
    /// Screens drawn by other menu files or by code: online, Manialink browser.
    Online,
    Explorer,
    /// Any other control; the client decides (`frame`, target id).
    Control { frame: String, id: String },
}

/// Page transitions of the menu set. The data names the frames and cards; which card opens which
/// frame is code in the original (`CTrackManiaMenus`), taken here from the names and the reference shots.
fn route(frame: &str, id: &str) -> Route {
    let base = id.split('#').next().unwrap_or(id);
    let index = id.split_once('#').and_then(|(_, i)| i.parse::<usize>().ok());
    match (frame, base) {
        (_, "CardBack") if frame == "FrameMain" => Route::Action(MenuAction::Quit),
        (_, "CardBack") | ("FrameCredits1", "ButtonBack") => Route::Back,
        ("FrameProfile2", "CardCredits") => Route::Open("FrameCredits1"),
        ("FrameMain", "CardSolo") => Route::Open("FrameSoloCampaign"),
        ("FrameMain", "CardMultiplayer") => Route::Action(MenuAction::Online),
        ("FrameMain", "CardMultiLocal") => Route::Open("FrameMultiLocal"),
        ("FrameMain", "CardManialink") => Route::Action(MenuAction::Explorer),
        ("FrameMain", "CardEditor") => Route::Open("FrameEditors"),
        ("FrameMain", "CardProfile") => Route::Open("FrameProfile2"),
        ("FrameSoloCampaign", "GridCampaigns") => Route::OpenWith("FrameSolo", MenuAction::SelectCampaign(index.unwrap_or(0))),
        ("FrameSoloCampaign" | "FrameSolo", "CardBrowse") => Route::Open("FramePlayChallenge2"),
        ("FrameProfile2", "CardSkins") => Route::Open("FrameVehicleProfile"),
        ("FrameProfile2", "CardInputs") => Route::Open("FrameConfigureInputs"),
        ("FrameProfile2", "CardStats") => Route::Open("FrameStatistics"),
        ("FrameProfile2", "CardAdvanced") => Route::Open("FrameProfileAdvanced"),
        ("FrameProfile2", "CardPlayerPage") => Route::Open("FramePlayerPage"),
        // `CardPaint` and `FrameEditors::CardSkinEditor` start the car painter (own app window, `tmf-editor-app`).
        ("FrameEditors", "CardReplayEditor") => Route::Open("FrameViewReplay2"),
        ("FrameSolo", "GridChallenges") => Route::Action(MenuAction::StartTrack(index.unwrap_or(0))),
        ("FrameSolo", b) if b.starts_with("CardDifficulty") => {
            let order = ["CardDifficultyStart", "CardDifficultyEasy", "CardDifficultyNormal", "CardDifficultyHard", "CardDifficultyExtreme"];
            Route::Action(MenuAction::SelectGroup(order.iter().position(|o| *o == b).unwrap_or(0)))
        }
        _ => Route::Action(MenuAction::Control { frame: frame.to_string(), id: id.to_string() }),
    }
}

enum Route {
    Open(&'static str),
    /// Open a frame and report the action instead of `Opened`.
    OpenWith(&'static str, MenuAction),
    Back,
    Action(MenuAction),
}

/// Frame stack of the menus.
#[derive(Debug, Clone)]
pub struct Navigator {
    pub stack: Vec<String>,
}

impl Navigator {
    pub fn new(first: &str) -> Navigator {
        Navigator { stack: vec![first.to_string()] }
    }

    pub fn current(&self) -> &str {
        self.stack.last().map_or("", String::as_str)
    }

    /// Applies a screen event; returns the action for the client.
    pub fn apply(&mut self, event: &Event) -> Option<MenuAction> {
        match event {
            Event::Back => self.back(),
            Event::Activated(id) => match route(self.current(), id) {
                Route::Open(f) => {
                    self.stack.push(f.to_string());
                    Some(MenuAction::Opened(f.to_string()))
                }
                Route::OpenWith(f, a) => {
                    self.stack.push(f.to_string());
                    Some(a)
                }
                Route::Back => self.back(),
                Route::Action(a) => Some(a),
            },
        }
    }

    fn back(&mut self) -> Option<MenuAction> {
        if self.stack.len() > 1 {
            self.stack.pop();
            Some(MenuAction::Closed(self.current().to_string()))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(id: &str, path: usize, x: f32, y: f32) -> Target {
        // A 0.4 x 0.1 box around (x, y), menu space (x mirrored).
        Target { path: vec![path], id: id.into(), button: "ButtonSelection".into(), rect: [x - 0.2, y - 0.05, x + 0.2, y + 0.05], enabled: true, pointer_only: false }
    }

    fn column() -> MenuState {
        // Nav column on the left (menu x 0.75) and one card on the right (menu x -0.5).
        MenuState::from_targets(vec![t("CardSolo", 0, 0.75, 0.5), t("CardEditor", 1, 0.75, 0.3), t("CardBack", 2, 0.75, -0.6), t("CardShare", 3, -0.5, 0.5)])
    }

    #[test]
    fn hover_and_click_activate() {
        let vp = Viewport::new(1600, 1200);
        let mut s = column();
        // Menu (0.75, 0.5) is pixel (200, 200).
        assert_eq!(s.handle(vp, Input::PointerMove([200.0, 200.0])), None);
        assert_eq!(s.hover, Some(0));
        assert_eq!(s.visuals().get(&vec![0]), Some(&Visual::Focus));
        s.handle(vp, Input::PointerDown([200.0, 200.0]));
        assert_eq!(s.visuals().get(&vec![0]), Some(&Visual::Pressed));
        assert_eq!(s.handle(vp, Input::PointerUp([200.0, 200.0])), Some(Event::Activated("CardSolo".into())));
        // Release outside: no click.
        s.handle(vp, Input::PointerDown([200.0, 200.0]));
        assert_eq!(s.handle(vp, Input::PointerUp([800.0, 900.0])), None);
    }

    #[test]
    fn keyboard_walks_the_column_then_sideways() {
        let vp = Viewport::new(1600, 1200);
        let mut s = column();
        s.handle(vp, Input::Key(Key::Down));
        assert_eq!(s.focused().unwrap().id, "CardSolo");
        s.handle(vp, Input::Key(Key::Down));
        assert_eq!(s.focused().unwrap().id, "CardEditor");
        s.handle(vp, Input::Key(Key::Down));
        assert_eq!(s.focused().unwrap().id, "CardBack");
        s.handle(vp, Input::Key(Key::Down));
        assert_eq!(s.focused().unwrap().id, "CardBack", "stays at the end");
        s.focus_id("CardSolo");
        s.handle(vp, Input::Key(Key::Right));
        assert_eq!(s.focused().unwrap().id, "CardShare");
        assert_eq!(s.handle(vp, Input::Key(Key::Activate)), Some(Event::Activated("CardShare".into())));
    }

    #[test]
    fn navigator_routes() {
        let mut n = Navigator::new("FrameMain");
        assert_eq!(n.apply(&Event::Activated("CardSolo".into())), Some(MenuAction::Opened("FrameSoloCampaign".into())));
        assert_eq!(n.apply(&Event::Activated("GridCampaigns#1".into())), Some(MenuAction::SelectCampaign(1)));
        assert_eq!(n.current(), "FrameSolo");
        assert_eq!(n.apply(&Event::Activated("GridChallenges#4".into())), Some(MenuAction::StartTrack(4)));
        assert_eq!(n.apply(&Event::Activated("CardDifficultyNormal".into())), Some(MenuAction::SelectGroup(2)));
        assert_eq!(n.apply(&Event::Activated("CardBack".into())), Some(MenuAction::Closed("FrameSoloCampaign".into())));
        assert_eq!(n.apply(&Event::Back), Some(MenuAction::Closed("FrameMain".into())));
        assert_eq!(n.apply(&Event::Back), None);
        assert_eq!(n.apply(&Event::Activated("CardBack".into())), Some(MenuAction::Quit));
        assert_eq!(
            n.apply(&Event::Activated("ButtonDiscoverUnited".into())),
            Some(MenuAction::Control { frame: "FrameMain".into(), id: "ButtonDiscoverUnited".into() })
        );
        n.apply(&Event::Activated("CardProfile".into()));
        assert_eq!(n.apply(&Event::Activated("CardSkins".into())), Some(MenuAction::Opened("FrameVehicleProfile".into())));
    }

    #[test]
    fn disabled_targets_and_dialogs() {
        let vp = Viewport::new(1600, 1200);
        let mut s = column();
        s.targets[0].enabled = false;
        s.handle(vp, Input::Key(Key::Down));
        assert_eq!(s.focused().unwrap().id, "CardEditor", "skips the disabled card");
        assert_eq!(s.handle(vp, Input::PointerMove([200.0, 200.0])), None);
        assert_eq!(s.hover, None);
    }
}
