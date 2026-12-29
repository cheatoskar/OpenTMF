//! Tracks page: every track on this computer with the player's best result and medal, one click away from driving it.
//! Own feature of OpenTMF: the original shows a best time per track in its solo grids and beside the chosen track of
//! its browser, but has no list over all of them. Tiles as on the Play page.

use egui::{Align, Align2, Layout, Rect, Sense, Ui, UiBuilder, pos2, vec2};
use tmf_library::Environment;
use tmf_rules::{GameMode, Medal, Score};

use super::play::{GAP, TRACK_TEXT, Tile, track, track_id};
use crate::app::{LauncherState, fmt_time, scrolled};
use crate::library::{Entry, Order, Which};
use crate::strings::library as S;
use crate::theme::{TEXT, TEXT_DIM, ty};
use crate::widgets::{combo_high, field, font};

pub fn show(ui: &mut Ui, st: &mut LauncherState, rect: Rect) {
    st.servers.thumbs.begin(ui.ctx());
    st.library.load_once();
    let top = ui.scope_builder(UiBuilder::new().id_salt("library-choice").max_rect(rect), |ui| choice(ui, st)).response.rect;
    let n = st.library.look_up();
    let grid = Rect::from_min_max(pos2(rect.left(), top.bottom() + 16.0), rect.max);
    if n == 0 {
        let line = if st.library.is_loading() { S::LOADING() } else { S::NOTHING() };
        ui.painter().text(grid.min + vec2(0.0, 8.0), Align2::LEFT_TOP, line, font(ty::BODY), TEXT_DIM);
        return;
    }
    let mut clicked = None;
    scrolled(ui, "library", grid, st.shot_scroll, |ui| clicked = tiles(ui, st, n));
    if let Some(p) = clicked {
        st.launch(Some(&p));
    }
}

/// Of the page: how many tracks were driven.
pub fn title(st: &LauncherState) -> String {
    let (all, driven, _) = st.library.tally();
    if all == 0 {
        return crate::app::Page::Tracks.label().into();
    }
    S::TALLY().replace("{driven}", &driven.to_string()).replace("{all}", &all.to_string())
}

/// Sorts the autosaves into folders or back, on a thread.
pub fn arrange(by_track: bool) {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    // One after the other, and the last click counts.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    static WANTED: AtomicBool = AtomicBool::new(true);
    WANTED.store(by_track, SeqCst);
    let Some(dir) = tmf_paths::own_replays_dir() else { return };
    std::thread::spawn(move || {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        match tmf_library::autosaves::arrange(&dir.join("Autosaves"), WANTED.load(SeqCst)) {
            Ok(m) => eprintln!("autosaves: {} moved, {} stayed", m.files, m.stayed),
            Err(e) => eprintln!("autosaves not sorted: {e}"),
        }
    });
}

/// 1 bronze to 4 author.
pub fn medal_word(medal: u8) -> &'static str {
    medal_name(match medal {
        1 => Medal::Bronze,
        2 => Medal::Silver,
        3 => Medal::Gold,
        4 => Medal::Author,
        _ => Medal::None,
    })
}

fn medal_name(m: Medal) -> &'static str {
    match m {
        Medal::None => S::NO_MEDAL(),
        Medal::Bronze => S::BRONZE(),
        Medal::Silver => S::SILVER(),
        Medal::Gold => S::GOLD(),
        Medal::Author => S::AUTHOR(),
    }
}

fn which_name(w: Which) -> &'static str {
    match w {
        Which::All => S::ALL(),
        Which::Driven => S::DRIVEN(),
        Which::NotDriven => S::NOT_DRIVEN(),
        Which::Medal(m) => medal_name(m),
    }
}

fn order_name(o: Order) -> &'static str {
    match o {
        Order::Name => S::BY_NAME(),
        Order::Newest => S::BY_NEW(),
        Order::Driven => S::BY_DRIVEN(),
        Order::Medal => S::BY_MEDAL(),
        Order::Length => S::BY_LENGTH(),
    }
}

/// How many of each medal there are, the search and the choices: in one line, or in two where it is narrow.
fn choice(ui: &mut Ui, st: &mut LauncherState) {
    const H: f32 = 38.0;
    const GAP: f32 = 10.0;
    let (_, _, medals) = st.library.tally();
    let full = ui.available_width();
    let words: Vec<_> = Medal::EARNABLE.into_iter().zip(medals).map(|(m, n)| (m as u8, ui.painter().layout_no_wrap(format!("{n} {}", medal_name(m)), font(ty::CONTROL), TEXT))).collect();
    let tally_w: f32 = words.iter().map(|(_, g)| 32.0 + g.size().x + 22.0).sum();
    let environments = st.library.environments();
    let combos = if environments.len() > 1 { 172.0 + GAP } else { 0.0 } + 2.0 * (150.0 + GAP);
    let one_line = full >= tally_w + 180.0 + combos;

    let mut x = ui.max_rect().left();
    let y = ui.max_rect().top() + if one_line { H / 2.0 } else { 12.0 };
    for (m, g) in words {
        if st.medals.paint(ui, m, Rect::from_center_size(pos2(x + 12.0, y), vec2(24.0, 24.0))) {
            x += 32.0;
        }
        let w = g.size().x;
        ui.painter().galley(pos2(x, y - g.size().y / 2.0), g, TEXT);
        x += w + 22.0;
    }
    let left = if one_line { x + 8.0 } else { ui.max_rect().left() };
    let line = Rect::from_min_size(pos2(left, if one_line { ui.max_rect().top() } else { y + 24.0 }), vec2(ui.max_rect().right() - left, H));
    let c = &mut st.library.choice;
    ui.scope_builder(UiBuilder::new().id_salt("library-line").max_rect(line).layout(Layout::left_to_right(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        // `combo` does not wrap.
        let room = line.width() - combos;
        field(ui, &mut c.find, "library-find", S::FIND(), room.max(110.0), H);
        let tight = if room < 110.0 { (110.0 - room) / 3.0 } else { 0.0 };
        if environments.len() > 1 {
            let names = std::iter::once((None, S::ANY_ENVIRONMENT().to_string())).chain(environments.iter().map(|e| (Some(*e), e.name().to_string())));
            combo_high(ui, "library-environment", c.environment.map_or(S::ANY_ENVIRONMENT(), Environment::name), (172.0 - tight, H), names, &mut c.environment);
        }
        combo_high(ui, "library-which", which_name(c.which), (150.0 - tight, H), Which::ALL.map(|w| (w, which_name(w).to_string())), &mut c.which);
        combo_high(ui, "library-order", order_name(c.order), (150.0 - tight, H), Order::ALL.map(|o| (o, order_name(o).to_string())), &mut c.order);
    });
}

fn amount(mode: GameMode, v: u32) -> String {
    match mode {
        GameMode::Race | GameMode::Puzzle => fmt_time(v),
        GameMode::Platform => format!("{v} {}", S::RESPAWNS()),
        GameMode::Stunts => format!("{v} {}", S::POINTS()),
    }
}

/// The best result as the track's mode counts it.
fn best(e: &Entry) -> String {
    match e.best {
        _ if e.own_blocks => S::OWN_BLOCKS().to_string(),
        None => S::NOT_DRIVEN().to_string(),
        Some(Score::Time { time_ms }) => fmt_time(time_ms),
        Some(Score::Platform { respawns, .. }) => amount(GameMode::Platform, respawns),
        Some(Score::Stunts { points, .. }) => amount(GameMode::Stunts, points),
    }
}

/// Name, where it is and by whom, and what the next medal takes.
fn about(e: &Entry) -> String {
    let mut lines = vec![e.name.clone(), format!("{}  ·  {}", e.environment.name(), e.author)];
    if let Some((m, v)) = e.limits.next_target(e.medal).filter(|_| !e.own_blocks) {
        lines.push(format!("{} {} {}", S::NEXT(), medal_name(m), amount(e.limits.mode, v)));
    }
    lines.join("\n")
}

/// Only the rows in view are laid out, and only their pictures are loaded.
fn tiles(ui: &mut Ui, st: &mut LauncherState, n: usize) -> Option<std::path::PathBuf> {
    const LEAST: f32 = 190.0;
    const BETWEEN: f32 = 20.0;
    let w = ui.available_width();
    let columns = (((w + GAP) / (LEAST + GAP)) as usize).max(1);
    let one = (w - GAP * (columns - 1) as f32) / columns as f32;
    let size = vec2(one, (one / 1.6).round() + TRACK_TEXT);
    let step = size + vec2(GAP, BETWEEN);
    let (area, _) = ui.allocate_exact_size(vec2(w, n.div_ceil(columns) as f32 * step.y - BETWEEN), Sense::hover());
    let view = ui.clip_rect();
    // One more on both sides: the focus has to have somewhere to go.
    let first = (((view.top() - area.top()) / step.y).floor().max(1.0) as usize - 1) * columns;
    let last = (((view.bottom() - area.top()) / step.y).ceil().max(0.0) as usize + 1) * columns;
    let can = st.child.is_none() && (st.shot || st.client_exists) && (st.shot || st.packs.is_some());
    // On its way in, the page is partly out of sight, which says nothing about the list.
    let rests = !st.turning.moves();
    let (mut clicked, mut whole) = (None, None);
    ui.scope_builder(UiBuilder::new().id_salt("library-tiles").max_rect(area), |ui| {
        for i in first..last.min(n) {
            let Some(e) = st.library.shown(i) else { continue };
            let rect = Rect::from_min_size(area.min + vec2((i % columns) as f32 * step.x, (i / columns) as f32 * step.y), size);
            let tex = e.picture.as_ref().filter(|_| ui.is_rect_visible(rect)).and_then(|s| st.servers.thumbs.get(ui, s));
            let focus = ui.memory(|m| m.has_focus(track_id(("library", i))));
            let author = e.limits.target(Medal::Author).filter(|_| focus && !e.own_blocks);
            let end = author.map(|v| (format!("{} {}", S::AUTHOR(), amount(e.limits.mode, v)), TEXT_DIM));
            let tile = Tile { name: &e.name, sub: best(e), medal: e.medal as u8, end, about: about(e) };
            if track(ui, rect, ("library", i), &tile, tex, &st.medals, can) {
                clicked = Some(e.path.clone());
            }
            if focus && rests && ui.input(|x| !x.pointer.any_down()) && !view.contains_rect(rect) {
                ui.scroll_to_rect(rect.expand2(vec2(0.0, BETWEEN)), None);
            }
            if whole.is_none() && rect.top() >= view.top() - 1.0 {
                whole = Some(i);
            }
        }
    });
    // The keys begin at the first one in sight. After the tiles, so that the Enter that ended a search starts nothing.
    if can && rests && ui.memory(|m| m.focused().is_none())
        && let Some(i) = whole
    {
        ui.memory_mut(|m| m.request_focus(track_id(("library", i))));
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::TrackLibrary;

    #[test]
    fn a_result_reads_as_its_mode_counts() {
        let mut t = TrackLibrary::sample();
        let n = t.look_up();
        let of = |mode| (0..n).filter_map(|i| t.shown(i)).find(|e| e.limits.mode == mode && e.best.is_some()).unwrap();
        assert!(best(of(GameMode::Race)).contains(':'));
        assert!(best(of(GameMode::Platform)).ends_with(S::RESPAWNS()) && best(of(GameMode::Stunts)).ends_with(S::POINTS()));
        let mut blocks = of(GameMode::Race).clone();
        blocks.own_blocks = true;
        assert_eq!(best(&blocks), S::OWN_BLOCKS());
        assert!(!about(&blocks).contains(S::NEXT()));
        let open = (0..n).filter_map(|i| t.shown(i)).find(|e| e.medal == Medal::None && e.limits.mode == GameMode::Race).unwrap();
        assert!(about(open).contains(S::BRONZE()), "{}", about(open));
    }
}
