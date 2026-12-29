//! Servers page: host one at home in three steps, join one, manage one elsewhere. Own feature of OpenTMF, no counterpart
//! in the original.

use egui::epaint::CornerRadius;
use egui::{Align, CursorIcon, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, TextureId, Ui, pos2, vec2};
use tmf_admin::form::{item_name, missing, mode_mut, mode_name, why_not};
use tmf_library::cups::{Cup, Folders};
use tmf_modes::items::Item;
use tmf_mp::admin::{MAX_PASSWORD_BYTES, MAX_RACES, Reply, Request, Role, Settings, Status, TrackRow};
use tmf_mp::cup::PointRule;
use tmf_mp::favourites::{self, Favourite};
use tmf_mp::flow::{GridOrder, Mode};
use tmf_mp::game::{Choice, Game, Modes, presets};
use tmf_mp::invite::Invite;
use tmf_mp::{DEFAULT_PORT, MAX_PLAYERS};

use super::addons::{paint_picture, picture};
use super::tracks;
use crate::app::LauncherState;
use crate::cups::{Cups, set_game};
use crate::router::{Firewall, News, Port, Reach, Router};
use crate::servers::{Connection, Form, ServersState, Step, Tab, is_plain};
use crate::strings::servers as S;
use crate::theme::{ACCENT, ACCENT_LIGHT, BAD, BORDER, BORDER_STRONG, CARD_GAP, GOOD, H_REGULAR, R_ROW, TEXT, TEXT_DIM, WARN, ty};
use crate::thumbs::Thumbs;
use crate::tracks::Tracks;
use crate::widgets::{BtnSize, Icon, StatusKind, activated, alpha, banner, button, button_width, combo, draw_focus_ring, ellipsize_right, font, icon, r, row, section_card, semi, setting_row, status_badge, tab, text, text_field, tick, toggle, TAB_GAP};

pub fn show(ui: &mut Ui, st: &mut LauncherState) {
    let s = &mut st.servers;
    s.enter(st.packs.as_deref());
    s.thumbs.begin(ui.ctx());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = TAB_GAP;
        for (which, name) in [(Tab::Host, S::TAB_HOST()), (Tab::Join, S::TAB_JOIN()), (Tab::Remote, S::TAB_REMOTE())] {
            if tab(ui, name, s.tab == which) {
                s.tab = which;
            }
        }
    });
    ui.add_space(16.0);
    if let Some((good, m)) = s.message.clone() {
        let c = if good { GOOD } else { BAD };
        banner(ui, c, TEXT, &m);
    }
    let mut join = None;
    if let Some(asked) = s.stranger.clone() {
        section_card(ui, S::STRANGER_TITLE(), |ui| {
            text(ui, S::STRANGER(), ty::BODY, WARN);
            text(ui, asked.address(), ty::SMALL, TEXT_DIM);
            ui.horizontal(|ui| {
                if button(ui, S::STRANGER_CANCEL(), BtnSize::Regular, true, true) {
                    s.stranger = None;
                }
                if button(ui, S::STRANGER_TRUST(), BtnSize::Regular, false, true) {
                    join = s.trust_stranger();
                }
            });
        });
    }
    match s.tab {
        Tab::Host => host(ui, s, &mut join),
        Tab::Join => join_page(ui, s, &mut join),
        Tab::Remote => remote(ui, s),
    }
    if let Some((address, password)) = join {
        st.join_server(&address, &password);
    }
}

type Join = Option<(String, String)>;

// ---------------------------------------------------------------------------------------- host

fn host(ui: &mut Ui, s: &mut ServersState, join: &mut Join) {
    if s.home.is_some() {
        running(ui, s, join);
        return;
    }
    steps(ui, s);
    match s.step {
        Step::Game => {
            let pictures = track_pictures(ui, s);
            let mut template = false;
            section(ui, S::STEP_GAME(), S::HELP_GAME(), |ui| template = templates(ui, &mut s.form, pictures));
            if template {
                s.keep_cup();
            }
            fold(ui, "home-change", S::CUSTOMIZE(), S::CUSTOMIZE_HINT(), |ui| customize(ui, "home", &mut s.form));
        }
        Step::Tracks => section(ui, S::STEP_TRACKS(), S::HELP_TRACKS(), |ui| tracks::show(ui, s)),
        Step::People => {
            section(ui, S::STEP_PEOPLE(), S::HELP_PEOPLE(), |ui| people(ui, "home", &mut s.form));
            section(ui, S::SEC_START(), S::HELP_START(), |ui| {
                by_itself(ui, &mut s.form);
                let old = s.start_with_launcher;
                switch(ui, S::START_WITH_LAUNCHER(), Some(S::START_WITH_LAUNCHER_HINT()), Some(&mut s.start_with_launcher));
                if s.start_with_launcher != old {
                    s.save();
                }
            });
            guide(ui, s.port);
            fold(ui, "home-advanced", S::ADVANCED(), S::ADVANCED_HINT(), |ui| {
                advanced(ui, "home", &mut s.form);
                network(ui, s);
            });
        }
    }
    if !s.last_words.is_empty() {
        fold(ui, "home-log", S::SEC_LAST_LOG(), "", |ui| log(ui, &s.last_words));
    }
}

/// How far one is and, at the right end, the way on. Starting is possible from everywhere.
fn steps(ui: &mut Ui, s: &mut ServersState) {
    const GAP: f32 = 8.0;
    crate::widgets::card(ui, |ui, _| {
        let problem = s.form.finish().err();
        let (at, before, next) = (s.step, s.step.before(), s.step.next());
        let sizes = [S::BACK(), S::NEXT_STEP(), S::START()].map(|l| button_width(ui, l, BtnSize::Regular));
        let buttons = sizes.iter().sum::<f32>() + 2.0 * GAP;
        let full = ui.available_width();
        let (line, _) = ui.allocate_exact_size(vec2(full, H_REGULAR), Sense::hover());
        let mut end = line.left();
        for (i, (step, name)) in Step::ALL.into_iter().zip([S::STEP_GAME(), S::STEP_TRACKS(), S::STEP_PEOPLE()]).enumerate() {
            if i > 0 {
                let done = i <= at as usize;
                ui.painter().hline(end + 10.0..=end + 34.0, line.center().y, Stroke::new(1.5, if done { ACCENT_LIGHT } else { BORDER_STRONG }));
                end += 44.0;
            }
            let (right, clicked) = step_mark(ui, pos2(end, line.center().y), i, name, at);
            end = right;
            if clicked {
                s.step = step;
            }
        }
        let line = if end + 24.0 + buttons <= line.right() { line } else { ui.allocate_exact_size(vec2(full, H_REGULAR), Sense::hover()).0 };

        // Each has its place, also while one of them is not needed: the others stay where they are.
        let mut x = line.right() - buttons;
        let places = sizes.map(|w| {
            let place = Rect::from_min_size(pos2(x, line.top()), vec2(w, H_REGULAR));
            x += w + GAP;
            place
        });
        let place = |ui: &mut Ui, i: usize, label: &str, primary: bool, enabled: bool| {
            let area = egui::UiBuilder::new().id_salt(("step-button", i)).max_rect(places[i]);
            ui.scope_builder(area, |ui| button(ui, label, BtnSize::Regular, primary, enabled)).inner
        };
        if let Some(before) = before
            && place(ui, 0, S::BACK(), false, true)
        {
            s.step = before;
        }
        if let Some(next) = next
            && place(ui, 1, S::NEXT_STEP(), true, true)
        {
            s.step = next;
        }
        // The list of tracks may still be on its way when none is chosen.
        let ready = problem.is_none() && (!s.chosen.is_empty() || !s.tracks.is_loading());
        if place(ui, 2, S::START(), next.is_none(), ready) {
            s.start();
            s.save();
        }

        let hint = match at {
            _ if problem.is_some() => problem.as_deref().unwrap_or_default(),
            Step::Game if s.chosen.is_empty() => S::START_ANY(),
            Step::Game | Step::People => S::START_HINT(),
            Step::Tracks => return,
        };
        text(ui, hint, ty::SMALL, if problem.is_some() { WARN } else { TEXT_DIM });
    });
}

/// Number and name of a step, a tick instead of the number once it is behind; its right end, and whether it was clicked.
fn step_mark(ui: &mut Ui, left: Pos2, i: usize, name: &str, at: Step) -> (f32, bool) {
    const R: f32 = 11.0;
    let (here, done) = (i == at as usize, i < at as usize);
    let word = ui.painter().layout_no_wrap(name.to_string(), font(ty::CONTROL), TEXT);
    let rect = Rect::from_min_size(left - vec2(0.0, 16.0), vec2(2.0 * R + 8.0 + word.size().x, 32.0));
    let resp = ui.interact(rect, ui.scope_id().with(("step", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let p = ui.painter();
    let (c, light) = (left + vec2(R, 0.0), here || resp.hovered());
    if here {
        p.circle_filled(c, R, ACCENT);
    } else {
        p.circle(c, R, alpha(ACCENT, if done { 70 } else { 0 }), Stroke::new(1.5, if done { ACCENT_LIGHT } else { BORDER_STRONG }));
    }
    if done {
        icon(p, Icon::Check, c, 6.0, TEXT);
    } else {
        p.text(c, egui::Align2::CENTER_CENTER, i + 1, font(ty::SMALL), if light { TEXT } else { TEXT_DIM });
    }
    p.galley(pos2(c.x + R + 8.0, left.y - word.size().y / 2.0), word, if light { TEXT } else { TEXT_DIM });
    draw_focus_ring(p, rect.expand(2.0), 8, resp.has_focus());
    (rect.right(), activated(ui, &resp))
}

/// Of the first tracks of two cups, for the templates without an add-on.
fn track_pictures(ui: &Ui, s: &mut ServersState) -> [Option<TextureId>; 2] {
    [0, 1].map(|i| {
        let path = s.cups.list.get(i)?.files.first()?.as_ref()?;
        s.thumbs.get(ui, s.tracks.at(path)?.picture.as_ref()?)
    })
}

/// How friends get in, in plain words.
fn guide(ui: &mut Ui, port: u16) {
    fold(ui, "home-guide", S::GUIDE(), "", |ui| {
        for (n, line) in [S::GUIDE_1(), S::GUIDE_2(), S::GUIDE_3(), S::GUIDE_4()].iter().enumerate() {
            text(ui, format!("{}. {}", n + 1, line.replace("{port}", &port.to_string())), ty::CONTROL, TEXT);
        }
    });
}

fn network(ui: &mut Ui, s: &mut ServersState) {
    setting_row(ui, S::PORT(), Some(S::PORT_HINT()), false, |ui| {
        let mut p = u32::from(s.port);
        if number(ui, &mut p, 1024, 65535) {
            s.port = p as u16;
        }
        if s.port != DEFAULT_PORT && button(ui, S::DEFAULT(), BtnSize::Small, false, true) {
            s.port = DEFAULT_PORT;
        }
    });
    address_row(ui, s);
}

fn address_row(ui: &mut Ui, s: &mut ServersState) {
    setting_row(ui, S::ADDRESS(), Some(S::ADDRESS_HINT()), false, |ui| {
        text_field(ui, &mut s.address, "server-address", S::ADDRESS_EXAMPLE(), 240.0);
    });
    if s.address.trim().is_empty() && s.own.len() > 1 {
        setting_row(ui, S::OWN_ADDRESS(), Some(S::OWN_ADDRESS_HINT()), false, |ui| {
            let named: Vec<(usize, String)> = s.own.iter().map(|a| if a.adapter.is_empty() { a.ip.to_string() } else { format!("{} ({})", a.ip, a.adapter) }).enumerate().collect();
            let now = named.get(s.own_at).map(|(_, n)| n.clone()).unwrap_or_default();
            combo(ui, "own-address", &now, 240.0, named, &mut s.own_at);
        });
    }
}

fn running(ui: &mut Ui, s: &mut ServersState, join: &mut Join) {
    let invitation = s.invitation();
    let port = s.port;
    let pictures = track_pictures(ui, s);
    let Some(h) = &mut s.home else { return };
    section(ui, S::SEC_RUNNING(), S::HELP_RUNNING(), |ui| {
        summary(ui, h.connection.status.as_ref(), h.is_stopping());
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let ready = h.connection.status.is_some() && !h.is_stopping();
            if button(ui, S::JOIN_OWN(), BtnSize::Regular, true, ready) {
                let own = Invite { host: "127.0.0.1".into(), port, server: invitation.as_ref().and_then(|i| i.server) };
                *join = Some((own.to_string(), s.form.password.clone()));
            }
            flow_buttons(ui, &mut h.connection, ready);
            if button(ui, S::STOP(), BtnSize::Regular, false, !h.is_stopping()) {
                h.stop();
            }
        });
    });
    notice(ui, &mut h.connection);
    reachable(ui, s);
    let Some(h) = &mut s.home else { return };
    players(ui, &mut h.connection);
    if let Some(g) = h.connection.played.take() {
        s.form.take_game(g);
    }
    if !s.form.plain {
        play_cup(ui, &s.cups, &s.tracks, &mut s.thumbs, &s.form, &mut h.connection);
    }
    change(ui, "home", &mut s.form, pictures);
    save_button(ui, &s.form, &mut h.connection);
    server_tracks(ui, &s.form.settings, &mut h.connection);
    guide(ui, port);
    fold(ui, "home-net", S::SEC_NETWORK(), "", |ui| address_row(ui, s));
    if let Some(h) = &s.home {
        fold(ui, "home-log", S::SEC_LOG(), "", |ui| log(ui, &h.lines));
    }
}

fn copy(ui: &mut Ui, label: &str, primary: bool, line: Option<String>) {
    if button(ui, label, BtnSize::Small, primary, line.is_some())
        && let Some(l) = line
    {
        tmf_shell::clipboard::set_text(&l);
    }
}

/// Who can get in from where: a light, a plain sentence and the next step.
fn reachable(ui: &mut Ui, s: &mut ServersState) {
    section(ui, S::REACH(), S::HELP_REACH(), |ui| {
        row(ui, |ui, _| {
            let here = s.own.get(s.own_at).map(|a| a.ip);
            match here {
                Some(ip) => status_badge(ui, StatusKind::Good, &format!("{} {ip}:{}", S::REACH_HOME(), s.port)),
                None => status_badge(ui, StatusKind::Warn, S::REACH_NO_NETWORK()),
            }
            text(ui, S::REACH_HOME_TEXT(), ty::CONTROL, TEXT);
            copy(ui, S::COPY_HOME(), true, s.invitation().map(|i| i.to_string()));
        });
        row(ui, |ui, _| internet(ui, s));
        let (kind, line) = match s.firewall {
            Firewall::Unknown => return,
            Firewall::Allowed => (StatusKind::Good, S::WALL_OPEN()),
            Firewall::NoRule => (StatusKind::Neutral, S::WALL_ASKS()),
            Firewall::Partly => (StatusKind::Warn, S::WALL_PARTLY()),
            Firewall::Blocked => (StatusKind::Bad, S::WALL_SHUT()),
        };
        row(ui, |ui, _| {
            status_badge(ui, kind, S::WALL());
            text(ui, line, ty::CONTROL, TEXT);
        });
    });
}

fn internet(ui: &mut Ui, s: &mut ServersState) {
    let reach = s.reach();
    let (kind, short, line) = match reach {
        Reach::Proven => (StatusKind::Good, S::NET_PROVEN(), S::NET_PROVEN_TEXT()),
        Reach::Direct(_) => (StatusKind::Good, S::NET_SHOULD(), S::NET_DIRECT_TEXT()),
        Reach::Open(_) => (StatusKind::Good, S::NET_SHOULD(), S::NET_OPEN_TEXT()),
        Reach::Asking => (StatusKind::Neutral, S::NET_ASKING(), S::NET_ASKING_TEXT()),
        Reach::Opening => (StatusKind::Neutral, S::NET_OPENING(), S::NET_ASKING_TEXT()),
        Reach::CanOpen => (StatusKind::Warn, S::NET_CLOSED(), S::NET_CAN_OPEN_TEXT()),
        Reach::ByHand { taken: false } => (StatusKind::Warn, S::NET_CLOSED(), S::NET_BY_HAND_TEXT()),
        Reach::ByHand { taken: true } => (StatusKind::Warn, S::NET_CLOSED(), S::NET_TAKEN_TEXT()),
        Reach::NoAnswer => (StatusKind::Warn, S::NET_NO_ANSWER(), S::NET_NO_ANSWER_TEXT()),
        Reach::Shared(_) => (StatusKind::Bad, S::NET_SHARED(), S::NET_SHARED_TEXT()),
    };
    status_badge(ui, kind, short);
    text(ui, line, ty::CONTROL, TEXT);
    match reach {
        Reach::CanOpen | Reach::NoAnswer => {
            if button(ui, if reach == Reach::CanOpen { S::OPEN_PORT() } else { S::OPEN_AGAIN() }, BtnSize::Small, true, true)
                && let Some(r) = &mut s.router
            {
                r.open();
            }
            if reach == Reach::NoAnswer {
                by_hand(ui, s);
            }
        }
        Reach::ByHand { .. } => by_hand(ui, s),
        Reach::Shared(_) => [S::SHARED_1(), S::SHARED_2(), S::SHARED_3()].iter().for_each(|l| _ = text(ui, format!("• {l}"), ty::CONTROL, TEXT_DIM)),
        _ => {}
    }
    let line = s.invitation_outside().map(|i| i.to_string());
    if !matches!(reach, Reach::Shared(_) | Reach::Asking | Reach::Opening | Reach::CanOpen) {
        if s.address_outside().is_none() {
            text(ui, S::NO_ADDRESS(), ty::CONTROL, WARN);
        }
        copy(ui, S::COPY_NET(), true, line);
    }
}

/// What to do in the router, step by step.
fn by_hand(ui: &mut Ui, s: &ServersState) {
    let own = s.own.first();
    text(ui, S::HAND_WHO(), ty::CONTROL, TEXT_DIM);
    let steps = [
        (S::HAND_1(), own.and_then(|a| a.gateway).map(|g| format!("http://{g}"))),
        (S::HAND_2(), Some(s.port.to_string())),
        (S::HAND_3(), own.map(|a| a.ip.to_string())),
    ];
    for (n, (what, value)) in steps.into_iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            text(ui, format!("{}. {what}", n + 1), ty::CONTROL, TEXT);
            if let Some(v) = value {
                text(ui, &v, ty::CONTROL, ACCENT_LIGHT);
                ui.push_id(n, |ui| copy(ui, S::COPY_VALUE(), false, Some(v)));
            }
        });
    }
}

/// Everything about a server that runs.
fn change(ui: &mut Ui, of: &str, form: &mut Form, pictures: [Option<TextureId>; 2]) {
    fold(ui, (of, "game"), S::CHANGE_GAME(), S::HELP_GAME(), |ui| {
        templates(ui, form, pictures);
        customize(ui, of, form);
    });
    fold(ui, (of, "people"), S::CHANGE_PEOPLE(), S::HELP_PEOPLE(), |ui| {
        people(ui, of, form);
        by_itself(ui, form);
    });
    fold(ui, (of, "advanced"), S::ADVANCED(), S::ADVANCED_HINT(), |ui| advanced(ui, of, form));
}

/// A cup as a whole: its tracks go to the server and are played there in their order, with the game as it is set.
fn play_cup(ui: &mut Ui, cups: &Cups, all: &Tracks, thumbs: &mut Thumbs, form: &Form, c: &mut Connection) {
    section(ui, S::PLAY_CUP(), S::HELP_CUP(), |ui| {
        text(ui, if c.is_sending() { S::PLAY_CUP_SENDS() } else { S::PLAY_CUP_HINT() }, ty::SMALL, TEXT_DIM);
        ui.add_space(4.0);
        let clicked = tracks::cups(ui, cups, false, all, thumbs).filter(|_| !c.is_sending());
        let Some(l) = clicked.map(|i| &cups.list[i]) else { return };
        let settings = match form.finish() {
            Ok(s) => s,
            Err(e) => return c.error = Some(e),
        };
        let (chosen, _, errors) = Cups::read(l);
        if !errors.is_empty() || chosen.is_empty() {
            c.error = Some(errors.join(". ")).filter(|e| !e.is_empty());
            return;
        }
        let mut game = settings.game;
        set_game(&mut game, chosen.len(), l.cup.laps);
        c.play_cup(chosen, game);
    });
}

fn save_button(ui: &mut Ui, form: &Form, c: &mut Connection) {
    let checked = form.finish();
    ui.horizontal(|ui| {
        if button(ui, S::SAVE(), BtnSize::Regular, true, checked.is_ok() && !c.is_busy())
            && let Ok(settings) = &checked
        {
            c.ask(Request::ChangeSettings { settings: settings.clone() });
            c.ask(Request::Choose { game: settings.game.clone() });
        }
        text(ui, checked.as_ref().err().cloned().unwrap_or_else(|| S::SAVE_HINT().into()), ty::CONTROL, TEXT_DIM);
    });
    ui.add_space(CARD_GAP);
}

/// What the server refused last.
fn notice(ui: &mut Ui, c: &mut Connection) {
    let Some(e) = c.error.clone() else { return };
    banner(ui, BAD, TEXT, &e);
    if !c.ended && button(ui, S::CLOSE(), BtnSize::Small, false, true) {
        c.error = None;
    }
}

fn summary(ui: &mut Ui, s: Option<&Status>, stopping: bool) {
    let (kind, line) = match s {
        _ if stopping => (StatusKind::Warn, S::STOPPING().to_string()),
        None => (StatusKind::Neutral, S::STARTING().to_string()),
        Some(s) => {
            let here = s.players.iter().filter(|p| p.online).count();
            let race = if s.races > 1 { format!(" · {} {}/{}", S::RACE(), s.race, s.races) } else { String::new() };
            let checked = if s.checks_times { format!(" · {}", S::CHECKED()) } else { String::new() };
            (StatusKind::Good, format!("{here}/{} {} · {}{race}{checked}", s.max_players, S::PLAYERS(), phase(&s.phase)))
        }
    };
    status_badge(ui, kind, &line);
    ui.add_space(6.0);
}

fn phase(p: &str) -> &str {
    match p {
        "lobby" => S::PHASE_LOBBY(),
        "loading" => S::PHASE_LOADING(),
        "countdown" => S::PHASE_COUNTDOWN(),
        "race" => S::PHASE_RACE(),
        "results" => S::PHASE_RESULTS(),
        "over" => S::PHASE_OVER(),
        p => p,
    }
}

fn flow_buttons(ui: &mut Ui, c: &mut Connection, ready: bool) {
    let phase = c.status.as_ref().map_or_else(String::new, |s| s.phase.clone());
    if phase == "lobby" && button(ui, S::START_RACE(), BtnSize::Regular, false, ready) {
        c.ask(Request::Start);
    }
    if button(ui, S::NEXT(), BtnSize::Regular, false, ready) {
        c.ask(Request::Next);
    }
    if phase == "race" && button(ui, S::END(), BtnSize::Regular, false, ready) {
        c.ask(Request::End);
    }
}

fn players(ui: &mut Ui, c: &mut Connection) {
    let rows = c.status.as_ref().map(|s| s.players.clone()).unwrap_or_default();
    section(ui, S::PLAYERS(), S::HELP_PLAYERS(), |ui| {
        if rows.is_empty() {
            text(ui, S::NOBODY(), ty::CONTROL, TEXT_DIM);
        }
        for p in &rows {
            row(ui, |ui, _| {
                ui.horizontal(|ui| {
                    text(ui, ellipsize_right(&p.name, 32), ty::BODY, if p.online { TEXT } else { TEXT_DIM });
                    text(ui, format!("{} · {} · {} ms", p.short_id, p.points, p.ping_ms), ty::SMALL, TEXT_DIM);
                    if p.ready {
                        text(ui, S::READY(), ty::SMALL, GOOD);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if p.role == Role::Owner {
                            return;
                        }
                        if button(ui, S::BAN(), BtnSize::Small, false, true) {
                            c.ask(Request::Ban { id: p.id.clone() });
                        }
                        if button(ui, S::KICK(), BtnSize::Small, false, true) {
                            c.ask(Request::Kick { player: p.player });
                        }
                        let friend = c.friends.contains(&p.id);
                        if tick(ui, S::FRIEND(), friend) {
                            let id = p.id.clone();
                            c.ask(if friend { Request::Disallow { id } } else { Request::Allow { id } });
                            c.ask(Request::People);
                        }
                    });
                });
            });
        }
    });
}

fn log(ui: &mut Ui, lines: &[String]) {
    lines.iter().rev().take(20).rev().for_each(|l| {
        text(ui, l.as_str(), ty::SMALL, TEXT_DIM);
    });
}

// ---------------------------------------------------------------------------------------- the game

fn session_name(m: Mode) -> &'static str {
    match m {
        Mode::TimeAttack => S::TIME_ATTACK(),
        Mode::Rounds => S::ROUNDS(),
        Mode::Cup => S::CUP(),
        Mode::Coop => S::COOP(),
    }
}

/// Add-ons whose pictures stand for the built-in templates, what happens in them and for how many. In the order of
/// [`presets`].
fn about_template(i: usize) -> (Option<&'static str>, &'static str, &'static str) {
    match i {
        0 => (Some("kart"), S::T_KART(), S::FOR_GROUP()),
        1 => (Some("kart"), S::T_KART_SOFT(), S::FOR_GROUP()),
        2 => (Some("collision"), S::T_CRASH(), S::FOR_GROUP()),
        3 => (Some("portal"), S::T_KART_PORTALS(), S::FOR_GROUP()),
        4 => (Some("portal"), S::T_PORTALS(), S::FOR_GROUP()),
        5 => (Some("coop"), S::T_COOP(), S::FOR_COOP()),
        6 => (Some("football"), S::T_FOOTBALL(), S::FOR_GROUP()),
        7 => (None, S::T_TIME(), S::FOR_ANY()),
        8 => (None, S::T_ROUNDS(), S::FOR_GROUP()),
        _ => (None, S::T_OWN(), S::FOR_GROUP()),
    }
}

/// Cards of the templates: a click fills everything in. `true`: one was loaded.
fn templates(ui: &mut Ui, form: &mut Form, tracks: [Option<TextureId>; 2]) -> bool {
    const GAP: f32 = 18.0;
    let mut all: Vec<_> = presets().into_iter().enumerate().collect();
    all.extend(form.settings.presets.iter().cloned().map(|p| (usize::MAX, p)));
    all.retain(|(_, p)| !form.plain || is_plain(&p.game));
    let full = ui.available_width();
    let n = ((full / 215.0) as usize).clamp(1, 4);
    let w = ((full - GAP * (n - 1) as f32) / n as f32).floor();
    let pic_h = (w * 9.0 / 16.0).round();
    let mut clicked = None;
    for (line, cards) in all.chunks(n).enumerate() {
        let lay = |s: &str, size, color| ui.painter().layout(s.to_string(), font(size), color, w);
        let texts: Vec<_> = cards
            .iter()
            .map(|(which, p)| {
                let (_, what, who) = about_template(*which);
                [lay(&p.name, ty::BODY, TEXT), lay(what, ty::SMALL, TEXT_DIM), lay(who, ty::SMALL, ACCENT_LIGHT)]
            })
            .collect();
        let h = texts.iter().map(|t| t.iter().map(|g| g.size().y + 4.0).sum::<f32>()).fold(0.0, f32::max) + pic_h + 14.0;
        let (rect, _) = ui.allocate_exact_size(vec2(full, h), Sense::hover());
        for (k, ((which, p), t)) in cards.iter().zip(texts).enumerate() {
            let i = line * n + k;
            let at = Rect::from_min_size(rect.min + vec2(k as f32 * (w + GAP), 0.0), vec2(w, h));
            let resp = ui.interact(at, ui.scope_id().with(("template", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            let g = &form.settings.game;
            let on = (g.session, g.modes) == (p.game.session, p.game.modes);
            let pic = Rect::from_min_size(at.min, vec2(w, pic_h));
            let tex = match about_template(*which).0 {
                Some(id) => picture(ui, id),
                None => tracks[i % 2],
            };
            paint_picture(ui, pic, tex, &p.name, CornerRadius::same(R_ROW));
            let (width, border) = if on { (3.0, ACCENT_LIGHT) } else { (1.0, if resp.hovered() { TEXT_DIM } else { BORDER }) };
            ui.painter().rect_stroke(pic, r(R_ROW), Stroke::new(width, border), StrokeKind::Outside);
            let mut y = pic.bottom() + 8.0;
            for g in t {
                let step = g.size().y + 4.0;
                ui.painter().galley(pos2(at.left(), y), g, TEXT);
                y += step;
            }
            draw_focus_ring(ui.painter(), at, R_ROW, resp.has_focus());
            if activated(ui, &resp) {
                clicked = Some(i);
            }
        }
        ui.add_space(GAP);
    }
    if let Some(i) = clicked {
        form.choose(&all[i].1.game);
    }
    clicked.is_some()
}

/// Every single value of the game: the kind, add-ons in any combination with their own settings, how a race goes.
fn customize(ui: &mut Ui, of: &str, form: &mut Form) {
    setting_row(ui, S::KIND(), Some(S::KIND_HINT()), false, |ui| {
        let names = [Mode::TimeAttack, Mode::Rounds, Mode::Cup, Mode::Coop].map(|m| (m, session_name(m)));
        pick(ui, &format!("{of}-kind"), if form.plain { &names[..2] } else { &names }, &mut form.settings.game.session);
    });
    let choices: &[&str] = if form.plain { &[] } else { &Modes::CHOICES };
    for name in choices.iter().copied() {
        let mut on = form.settings.game.modes.has(name);
        let id = ui.scope_id().with((of, "addon", name));
        let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(false);
        setting_row(ui, mode_name(name), None, false, |ui| {
            if toggle(ui, &mut on) {
                form.tick(name, on);
            }
            if on && tick(ui, S::ADDON_SETTINGS(), open) {
                open = !open;
                ui.data_mut(|d| d.insert_temp(id, open));
            }
        });
        if on && open {
            egui::Frame::new().inner_margin(egui::Margin { left: 28, ..Default::default() }).show(ui, |ui| mode_options(ui, name, form));
        }
    }
    race(ui, of, form);
    if let Some(why) = why_not(&form.settings, &form.settings.game) {
        text(ui, format!("{}: {}", S::NOT_POSSIBLE(), why.text()), ty::BODY, WARN);
    }
}

/// The settings most people never open.
fn advanced(ui: &mut Ui, of: &str, form: &mut Form) {
    let s = &mut form.settings;
    setting_row(ui, S::MAX_PLAYERS(), Some(S::MAX_PLAYERS_HINT()), false, |ui| {
        let mut n = s.max_players as u32;
        if number(ui, &mut n, 1, MAX_PLAYERS as u32) {
            s.max_players = n as usize;
            s.start_when_ready = s.start_when_ready.min(n as u8);
        }
    });
    setting_row(ui, S::CHOICE(), Some(S::CHOICE_HINT()), false, |ui| {
        let names = [(Choice::Host, S::CHOICE_HOST()), (Choice::Vote, S::CHOICE_VOTE()), (Choice::Rotation, S::CHOICE_NOBODY())];
        pick(ui, &format!("{of}-choice"), &names, &mut s.choice);
    });
    if s.choice == Choice::Vote {
        setting_row(ui, S::VOTE_SECONDS(), Some(S::VOTE_SECONDS_HINT()), false, |ui| _ = number(ui, &mut s.vote_seconds, 5, 600));
    }
    setting_row(ui, S::MAX_PING(), Some(S::MAX_PING_HINT()), false, |ui| _ = number(ui, &mut s.max_ping_ms, 0, 2000));
    switch(ui, S::LAN(), Some(S::LAN_HINT()), Some(&mut s.visible_in_lan));
    switch(ui, S::SHARE(), Some(S::SHARE_HINT()), Some(&mut s.share_tracks));
    text(ui, S::PANELS(), ty::BODY, TEXT);
    text(ui, S::PANELS_HINT(), ty::SMALL, TEXT_DIM);
    let p = &mut s.panels;
    switch(ui, S::PANEL_LIVE(), None, Some(&mut p.live));
    // The server the launcher starts compares times with the clock only.
    if of != "home" {
        switch(ui, S::PANEL_RECORDS(), Some(S::PANEL_RECORDS_HINT()), Some(&mut p.records));
    }
    switch(ui, S::PANEL_TRACK(), None, Some(&mut p.track));
    switch(ui, S::PANEL_VOTE(), Some(S::PANEL_VOTE_HINT()), Some(&mut p.vote));
    switch(ui, S::PANEL_OWN(), Some(S::PANEL_OWN_HINT()), Some(&mut p.own));
    setting_row(ui, S::PANEL_WELCOME(), Some(S::PANEL_WELCOME_HINT()), false, |ui| {
        toggle(ui, &mut p.welcome);
        // One line here; the web page and server.toml have five.
        if p.welcome && !p.welcome_text.contains('\n') {
            text_field(ui, &mut p.welcome_text, (of, "welcome"), "", 320.0);
        }
    });
    if form.plain {
        return;
    }
    text(ui, S::SEC_MODES(), ty::BODY, TEXT);
    text(ui, S::MODES_HINT(), ty::SMALL, TEXT_DIM);
    for name in Modes::NAMES {
        switch(ui, mode_name(name), None, mode_mut(&mut s.modes, name));
    }
    switch(ui, S::TRACKS_3D(), None, Some(&mut s.track3d));
}

/// When a race begins without anybody pressing start.
fn by_itself(ui: &mut Ui, form: &mut Form) {
    let s = &mut form.settings;
    setting_row(ui, S::START_READY(), Some(S::START_READY_HINT()), false, |ui| {
        let mut on = s.start_when_ready > 0;
        if toggle(ui, &mut on) {
            s.start_when_ready = if on { 2.min(s.max_players as u8) } else { 0 };
        }
        if on {
            let mut n = u32::from(s.start_when_ready).max(1);
            number(ui, &mut n, 1, s.max_players as u32);
            s.start_when_ready = n as u8;
            text(ui, S::PLAYERS_READY(), ty::CONTROL, TEXT_DIM);
        }
    });
    setting_row(ui, S::START_AFTER(), Some(S::START_AFTER_HINT()), false, |ui| {
        let mut on = s.start_after_seconds > 0;
        if toggle(ui, &mut on) {
            s.start_after_seconds = if on { 60 } else { 0 };
        }
        if on {
            let mut n = s.start_after_seconds.max(5);
            number(ui, &mut n, 5, 3600);
            s.start_after_seconds = n;
            text(ui, S::SECONDS(), ty::CONTROL, TEXT_DIM);
        }
    });
}

/// How a mode plays.
fn mode_options(ui: &mut Ui, mode: &str, form: &mut Form) {
    if mode == "football" && form.settings.few_places().is_some() {
        text(ui, S::FEW_PLACES(), ty::SMALL, WARN);
    }
    if mode == "items" {
        setting_row(ui, S::WHICH_ITEMS(), Some(S::WHICH_ITEMS_HINT()), true, |ui| {
            let set = form.items();
            ui.horizontal_wrapped(|ui| {
                for i in Item::ALL {
                    if tick(ui, item_name(i), set.has(i)) {
                        form.toggle_item(i);
                    }
                }
            });
        });
    }
    let o = &mut form.settings.game.options;
    for k in tmf_modes::catalog::knobs().filter(|k| k.mode == mode) {
        let mut v = k.get(o);
        setting_row(ui, k.label, k.hint, true, |ui| match k.range {
            Some(_) if k.unit == tmf_modes::catalog::Unit::Arena => pick(ui, k.key, &[(0, S::ARENA_AUTO()), (1, S::ARENA_SMALL()), (2, S::ARENA_LARGE())], &mut v),
            Some((least, most)) => _ = number(ui, &mut v, least, most),
            None => {
                let mut on = v == 1;
                toggle(ui, &mut on);
                v = u32::from(on);
            }
        });
        k.set(o, v);
    }
}

fn race(ui: &mut Ui, of: &str, form: &mut Form) {
    let g: &mut Game = &mut form.settings.game;
    setting_row(ui, S::LAPS(), Some(S::LAPS_HINT()), false, |ui| {
        let mut n = g.laps.unwrap_or(0);
        if number(ui, &mut n, 0, 100) {
            g.laps = Some(n).filter(|n| *n > 0);
        }
    });
    // A football match has its own clock, among the settings of the mode.
    if g.session == Mode::TimeAttack && !g.modes.football {
        setting_row(ui, S::TIME_LIMIT(), None, false, |ui| _ = number(ui, &mut g.time_limit_minutes, 1, 1440));
    }
    if g.session == Mode::Rounds {
        setting_row(ui, S::POINTS_LIMIT(), Some(S::ZERO_OFF()), false, |ui| _ = number(ui, &mut g.points_limit, 0, 100_000));
    }
    if g.session == Mode::Cup {
        setting_row(ui, S::RACES(), None, false, |ui| {
            let mut n = u32::from(g.races);
            if number(ui, &mut n, 1, u32::from(MAX_RACES)) {
                g.races = n as u8;
            }
        });
        setting_row(ui, S::ORDER(), None, false, |ui| {
            let names = [(GridOrder::Reverse, S::ORDER_REVERSE()), (GridOrder::Standings, S::ORDER_STANDINGS()), (GridOrder::Joined, S::ORDER_JOINED())];
            pick(ui, &format!("{of}-order"), &names, &mut g.start_order);
        });
        setting_row(ui, S::POINTS_RULE(), None, false, |ui| {
            let old = form.point_rule();
            let mut names = vec![(Some(PointRule::Auto), S::POINTS_AUTO()), (Some(PointRule::Game), S::POINTS_GAME()), (Some(PointRule::Kart), S::POINTS_KART())];
            names.extend(old.is_none().then(|| (None, S::POINTS_OWN())));
            let mut new = old;
            pick(ui, &format!("{of}-points-rule"), &names, &mut new);
            if let Some(r) = new.filter(|_| new != old) {
                form.set_points(r);
            }
        });
        setting_row(ui, S::POINTS(), Some(S::POINTS_HINT()), false, |ui| {
            text_field(ui, &mut form.points, (of, "points"), "10, 8, 6, 5, 4", 240.0);
        });
    }
}

/// Who may join.
fn people(ui: &mut Ui, of: &str, form: &mut Form) {
    let s = &mut form.settings;
    setting_row(ui, S::NAME(), Some(S::NAME_HINT()), false, |ui| {
        text_field(ui, &mut s.name, (of, "name"), "OpenTMF", 240.0);
    });
    setting_row(ui, S::PASSWORD(), Some(S::PASSWORD_HINT()), false, |ui| {
        toggle(ui, &mut form.needs_password);
        if form.needs_password {
            let hint = if s.has_password { S::PASSWORD_KEPT() } else { "" };
            ui.add(egui::TextEdit::singleline(&mut form.password).id_salt((of, "password")).password(true).hint_text(hint).char_limit(MAX_PASSWORD_BYTES).desired_width(180.0));
        }
    });
    switch(ui, S::FRIENDS(), Some(S::FRIENDS_HINT()), Some(&mut s.friends_only));
}

// ---------------------------------------------------------------------------------------- tracks

fn track_words(ui: &mut Ui, needs: Modes, model: bool, why: Option<String>) {
    let mut words: Vec<&str> = needs.names().map(mode_name).collect();
    if model {
        words.push(S::TRACKS_3D());
    }
    if !words.is_empty() {
        text(ui, format!("{} {}", S::NEEDS(), words.join(", ")), ty::SMALL, ACCENT_LIGHT);
    }
    if let Some(w) = why {
        text(ui, format!("{}: {w}", S::NOT_POSSIBLE()), ty::SMALL, WARN);
    }
}

/// The tracks a running server has.
fn server_tracks(ui: &mut Ui, s: &Settings, c: &mut Connection) {
    let rows: Vec<TrackRow> = c.tracks.clone();
    section(ui, S::SERVER_TRACKS(), S::HELP_SERVER_TRACKS(), |ui| {
        for (i, t) in rows.iter().enumerate() {
            row(ui, |ui, _| {
                ui.horizontal(|ui| {
                    text(ui, ellipsize_right(&t.title, 44), ty::BODY, if t.current { GOOD } else { TEXT });
                    let lacks = missing(s, t);
                    let why = (!lacks.is_empty()).then(|| format!("{} {}", S::NOT_ALLOWED(), lacks.join(", "))).or_else(|| t.obstacle.as_ref().map(|o| o.text()));
                    track_words(ui, t.needs, t.model, why);
                    if let Some(by) = &t.credit {
                        text(ui, ellipsize_right(by, 40), ty::SMALL, TEXT_DIM);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, S::REMOVE(), BtnSize::Small, false, rows.len() > 1) {
                            c.ask(Request::RemoveTrack { sha256: t.sha256.clone() });
                            c.ask(Request::Tracks);
                        }
                        if button(ui, S::UP(), BtnSize::Small, false, i > 0) {
                            let mut order: Vec<String> = rows.iter().map(|t| t.sha256.clone()).collect();
                            order.swap(i, i - 1);
                            c.ask(Request::OrderTracks { sha256: order });
                            c.ask(Request::Tracks);
                        }
                    });
                });
            });
        }
    });
}

// ---------------------------------------------------------------------------------------- join and remote

fn join_page(ui: &mut Ui, s: &mut ServersState, join: &mut Join) {
    s.look_at_favourites();
    section(ui, S::SEC_FAVOURITES(), S::HELP_FAVOURITES(), |ui| {
        if s.favourites.is_empty() {
            text(ui, S::NO_FAVOURITES(), ty::CONTROL, TEXT_DIM);
        }
        let mut gone = None;
        for f in &s.favourites {
            row(ui, |ui, _| {
                ui.horizontal(|ui| {
                    text(ui, ellipsize_right(&f.name, 32), ty::BODY, TEXT);
                    text(ui, ellipsize_right(&f.address, 40), ty::SMALL, TEXT_DIM);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, S::JOIN(), BtnSize::Small, true, true) {
                            *join = Some((f.address.clone(), s.join_password.clone()));
                        }
                        if button(ui, S::REMOVE(), BtnSize::Small, false, true) {
                            gone = Some(f.address.clone());
                        }
                    });
                });
            });
        }
        if let Some(address) = gone {
            s.remove_favourite(&address);
        }
    });
    section(ui, S::SEC_JOIN(), S::HELP_JOIN(), |ui| {
        setting_row(ui, S::JOIN_ADDRESS(), Some(S::JOIN_ADDRESS_HINT()), false, |ui| {
            text_field(ui, &mut s.join_address, "join-address", "opentmf://…", 300.0);
        });
        setting_row(ui, S::PASSWORD(), None, false, |ui| {
            ui.add(egui::TextEdit::singleline(&mut s.join_password).id_salt("join-password").password(true).desired_width(180.0));
        });
        setting_row(ui, S::FAVOURITE_NAME(), None, false, |ui| {
            text_field(ui, &mut s.join_name, "join-name", "", 240.0);
        });
        ui.horizontal(|ui| {
            let good = Invite::parse(&s.join_address).is_ok();
            if button(ui, S::JOIN(), BtnSize::Regular, true, good) {
                *join = Some((s.join_address.clone(), s.join_password.clone()));
            }
            if button(ui, S::ADD_FAVOURITE(), BtnSize::Regular, false, good && s.favourites.len() < favourites::MAX) {
                let address = s.join_address.trim().to_string();
                let name = Some(s.join_name.trim()).filter(|n| !n.is_empty()).unwrap_or(&address).to_string();
                s.add_favourite(Favourite { name, address });
            }
        });
    });
    fold(ui, "own-key", S::SEC_KEY(), "", |ui| {
        let id = s.key_id().to_string();
        setting_row(ui, S::KEY_ID(), Some(S::KEY_ID_HINT()), false, |ui| {
            text(ui, id, ty::CONTROL, TEXT);
        });
        text(ui, S::KEY_LOST(), ty::CONTROL, WARN);
        setting_row(ui, S::KEY_PASSPHRASE(), Some(S::KEY_PASSPHRASE_HINT()), false, |ui| {
            ui.add(egui::TextEdit::singleline(&mut s.key_passphrase).id_salt("key-passphrase").password(true).char_limit(256).desired_width(240.0));
        });
        setting_row(ui, S::KEY_FILE(), Some(S::KEY_FILE_HINT()), false, |ui| {
            text_field(ui, &mut s.key_file, "key-file", "", 300.0);
        });
        ui.horizontal(|ui| {
            let long = s.key_passphrase.chars().count() >= tmf_mp::identity::MIN_PASSPHRASE;
            if button(ui, S::KEY_EXPORT(), BtnSize::Regular, false, long) {
                s.export_key();
            }
            if button(ui, S::KEY_IMPORT(), BtnSize::Regular, false, long && !s.key_file.trim().is_empty()) {
                s.import_key();
            }
        });
    });
    section(ui, S::SEC_LAN(), S::HELP_LAN(), |ui| {
        if button(ui, S::SEARCH_LAN(), BtnSize::Regular, false, !s.is_searching()) {
            s.search_network();
        }
        for g in &s.games {
            // The game that is started comes with the same package.
            let info = g.info.as_ref().filter(|i| i.fits(tmf_mp::PHYSICS));
            // Add-ons are not in the answer; the game itself refuses those.
            if s.form.plain && info.is_some_and(|i| !matches!(i.mode, Mode::TimeAttack | Mode::Rounds)) {
                continue;
            }
            row(ui, |ui, _| {
                ui.horizontal(|ui| {
                    match info {
                        Some(i) => {
                            text(ui, ellipsize_right(&i.server, 32), ty::BODY, TEXT);
                            let lock = if i.password { format!(" · {}", S::PASSWORD()) } else { String::new() };
                            text(ui, format!("{}/{} · {} · {}{lock}", i.players, i.max_players, session_name(i.mode), ellipsize_right(&i.title, 32)), ty::SMALL, TEXT_DIM);
                        }
                        None => _ = text(ui, S::OTHER_VERSION(), ty::BODY, TEXT_DIM),
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if button(ui, S::JOIN(), BtnSize::Small, true, info.is_some()) {
                            let to = Invite { host: g.address.ip().to_string(), port: g.address.port(), server: Some(g.server) };
                            *join = Some((to.to_string(), s.join_password.clone()));
                        }
                    });
                });
            });
        }
    });
}

fn remote(ui: &mut Ui, s: &mut ServersState) {
    let pictures = track_pictures(ui, s);
    let Some(c) = &mut s.remote else {
        section(ui, S::SEC_REMOTE(), S::HELP_REMOTE(), |ui| {
            text(ui, S::REMOTE_HINT(), ty::CONTROL, TEXT_DIM);
            setting_row(ui, S::JOIN_ADDRESS(), None, false, |ui| {
                text_field(ui, &mut s.remote_address, "remote-address", "opentmf://…", 300.0);
            });
            setting_row(ui, S::CODE(), Some(S::CODE_HINT()), false, |ui| {
                text_field(ui, &mut s.remote_code, "remote-code", "xxxx-xxxx-xxxx", 200.0);
            });
            setting_row(ui, S::PASSWORD(), Some(S::REMOTE_PASSWORD_HINT()), false, |ui| {
                ui.add(egui::TextEdit::singleline(&mut s.remote_password).id_salt("remote-password").password(true).desired_width(180.0));
            });
            if button(ui, S::CONNECT(), BtnSize::Regular, true, !s.remote_address.trim().is_empty()) {
                s.connect_remote();
            }
        });
        return;
    };
    let mut leave = false;
    section(ui, S::SEC_REMOTE(), S::HELP_REMOTE(), |ui| {
        summary(ui, c.status.as_ref(), false);
        ui.horizontal(|ui| {
            let ready = c.status.is_some() && !c.ended;
            flow_buttons(ui, c, ready);
            leave = button(ui, S::DISCONNECT(), BtnSize::Regular, false, true);
        });
    });
    notice(ui, c);
    players(ui, c);
    // Taken out while it is drawn: its buttons speak to the connection it belongs to.
    if let Some(mut form) = c.form.take() {
        if let Some(g) = c.played.take() {
            form.take_game(g);
        }
        form.plain = s.form.plain;
        if !form.plain {
            play_cup(ui, &s.cups, &s.tracks, &mut s.thumbs, &form, c);
        }
        change(ui, "remote", &mut form, pictures);
        save_button(ui, &form, c);
        server_tracks(ui, &form.settings, c);
        c.form.get_or_insert(form);
    }
    if !s.chosen.is_empty() && button(ui, S::SEND_TRACKS(), BtnSize::Regular, false, !c.is_busy()) {
        s.chosen.iter().for_each(|t| c.upload(t.clone()));
    }
    if leave {
        s.remote = None;
    }
}

// ---------------------------------------------------------------------------------------- pieces

/// A card with a question mark that opens a short explanation.
fn section(ui: &mut Ui, title: &str, help: &str, add: impl FnOnce(&mut Ui)) {
    crate::widgets::card(ui, |ui, _| {
        let id = ui.scope_id().with(("help", title));
        let mut open = ui.data(|d| d.get_temp(id)).unwrap_or(false);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(title).font(semi(ty::SECTION)).color(TEXT));
            if button(ui, "?", BtnSize::Compact, open, true) {
                open = !open;
                ui.data_mut(|d| d.insert_temp(id, open));
            }
        });
        if open {
            row(ui, |ui, _| text(ui, help, ty::CONTROL, TEXT));
        }
        ui.add_space(6.0);
        add(ui);
    });
}

/// `about`: shown at the top when it is open.
/// While `true` in the interface's memory, everything folded is open: for pictures.
pub const SHOW_FOLDS: &str = "show folds";

fn fold(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, title: &str, about: &str, add: impl FnOnce(&mut Ui)) {
    crate::widgets::card(ui, |ui, _| {
        let head = egui::RichText::new(title).font(semi(ty::BODY)).color(TEXT);
        let shown = ui.data(|d| d.get_temp(egui::Id::unique(SHOW_FOLDS))).filter(|on: &bool| *on);
        egui::CollapsingHeader::new(head).id_salt(id).open(shown).show_unindented(ui, |ui| {
            if !about.is_empty() {
                text(ui, about, ty::CONTROL, TEXT_DIM);
                ui.add_space(4.0);
            }
            add(ui);
        });
    });
}

fn switch(ui: &mut Ui, label: &str, hint: Option<&str>, value: Option<&mut bool>) {
    let Some(v) = value else { return };
    setting_row(ui, label, hint, false, |ui| _ = toggle(ui, v));
}

pub(super) fn number(ui: &mut Ui, v: &mut u32, least: u32, most: u32) -> bool {
    ui.add(egui::DragValue::new(v).range(least..=most).speed(0.1)).changed()
}

fn pick<T: PartialEq + Copy>(ui: &mut Ui, id: &str, names: &[(T, &'static str)], v: &mut T) {
    let shown = names.iter().find(|(x, _)| x == v).map_or("", |(_, n)| *n);
    combo(ui, id, shown, 280.0, names.iter().map(|(x, n)| (*x, n.to_string())), v);
}

/// For the pictures of the launcher: campaign tracks if the game is installed, else made-up ones.
pub fn sample(s: &mut ServersState) {
    let game = tmf_paths::campaigns_dir();
    s.tracks = Tracks::of(crate::tracks::installed(game.clone()));
    s.cups = Cups::new(None, Folders { game, ..Default::default() });
    s.cups.refresh(&s.tracks);
    s.load_cup(0);
    s.message = None;
    if s.chosen.is_empty() {
        s.chosen = ["Sample track 01", "Sample track 02"].map(|t| crate::servers::Chosen { title: t.into(), path: t.into(), ..Default::default() }).to_vec();
    }
    // One of the player's own, with a track that is gone.
    if let Some(l) = s.cups.list.get(1) {
        let mut cup = Cup { name: "Sample evening".into(), dir: Some("sample".into()), ..l.cup.clone() };
        cup.tracks[3].name = "Sample track".into();
        let files = l.files.iter().take(3).cloned().chain([None]).collect();
        s.cups.list.push(crate::cups::Listed { cup, files });
    }
}

struct SampleServer;

impl tmf_admin::Link for SampleServer {
    fn call(&mut self, r: &Request) -> Result<Reply, String> {
        Ok(match r {
            Request::Status => Reply::Status(Status { name: "Sample".into(), max_players: 8, phase: "lobby".into(), ..Default::default() }),
            Request::Settings => Reply::Settings { settings: Form::default().settings },
            _ => Reply::Done,
        })
    }

    fn upload(&mut self, _: &str, _: &[u8], _: &mut dyn FnMut(usize)) -> Result<Reply, String> {
        Ok(Reply::Done)
    }
}

/// The lights of a server that runs, with everything the router may say, for the same pictures.
pub fn sample_reach(ui: &mut Ui, s: &mut ServersState) {
    let outside = std::net::Ipv4Addr::new(93, 184, 215, 14);
    s.own = vec![tmf_mp::addresses::Address { ip: [192, 168, 178, 20].into(), adapter: String::new(), private_only: false, gateway: Some([192, 168, 178, 1].into()) }];
    s.firewall = Firewall::NoRule;
    let all = [(Port::Closed, outside), (Port::Open, outside), (Port::Silent, outside), (Port::Closed, [100, 64, 3, 4].into())];
    ui.columns(2, |ui| {
        for (i, (port, ip)) in all.into_iter().enumerate() {
            let mut r = Router::new(None, s.port);
            r.news = News { port, outside: Some(ip) };
            s.router = Some(r);
            ui[i % 2].push_id(i, |ui| reachable(ui, s));
        }
    });
    s.router = None;
}

/// A server that is managed, for the same pictures.
pub fn sample_remote(s: &mut ServersState) {
    s.tab = Tab::Remote;
    let mut c = Connection::new(Box::new(SampleServer));
    c.ask(Request::Settings);
    s.remote = Some(c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Page;

    fn walk(s: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
        match s {
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect().center())),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }

    /// Runs the page and says where each text is.
    struct Bench {
        ctx: egui::Context,
        st: LauncherState,
        width: f32,
    }

    impl Bench {
        fn new() -> Bench {
            let mut st = LauncherState::new(true);
            st.page = Page::Servers;
            st.servers.tracks = Tracks::of(crate::tracks::made_up(30));
            st.servers.set_edition(crate::edition::Edition::Mods);
            Bench { ctx: crate::theme::context(), st, width: 1000.0 }
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> Vec<(String, egui::Pos2)> {
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(self.width, 4000.0))), events, ..Default::default() };
            let mut out = self.ctx.run_ui(raw, |ui| show(ui, &mut self.st));
            out.textures_delta.clear();
            let mut texts = Vec::new();
            out.shapes.iter().for_each(|s| walk(&s.shape, &mut texts));
            texts
        }

        fn texts(&mut self) -> Vec<String> {
            // Until what unfolds has done so.
            (0..15).for_each(|_| _ = self.frame(Vec::new()));
            self.frame(Vec::new()).into_iter().map(|t| t.0).collect()
        }

        fn sees(&mut self, s: &str) -> bool {
            self.texts().iter().any(|t| t == s)
        }

        fn click(&mut self, s: &str) {
            self.texts();
            let pos = self.frame(Vec::new()).into_iter().find(|t| t.0 == s).unwrap_or_else(|| panic!("no \"{s}\" on the page")).1;
            let press = |pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            self.frame(vec![egui::Event::PointerMoved(pos)]);
            self.frame(vec![press(true)]);
            self.frame(vec![press(false)]);
        }
    }

    #[test]
    fn a_beginner_gets_from_a_template_to_the_start() {
        let mut b = Bench::new();
        b.click("Portal Race");
        assert!(b.st.servers.form.settings.game.modes.portal && !b.st.servers.form.settings.game.modes.items);
        b.click(S::NEXT_STEP());
        assert!(b.st.servers.step == Step::Tracks && b.sees("Track 00") && !b.sees("Portal Race"), "only one step is open");
        b.click(S::NEXT_STEP());
        assert!(b.st.servers.step == Step::People && b.sees(S::NAME()) && !b.sees(S::NEXT_STEP()));
        b.click(S::BACK());
        assert_eq!(b.st.servers.step, Step::Tracks);
        b.click(S::STEP_GAME());
        assert_eq!(b.st.servers.step, Step::Game);
        // Without data there is no server in a test: the click got as far as looking for tracks.
        b.click(S::START());
        assert!(b.st.servers.message.is_some());
    }

    #[test]
    fn the_way_on_stays_in_its_place_and_has_one_bright_button() {
        for width in [620.0, 1000.0] {
            let mut b = Bench::new();
            let place = |b: &mut Bench, s: &str| b.frame(Vec::new()).into_iter().find(|t| t.0 == s).map(|t| t.1);
            b.width = width;
            b.texts();
            let start = place(&mut b, S::START()).expect("always there");
            let next = place(&mut b, S::NEXT_STEP()).expect("a next step");
            assert_eq!(place(&mut b, S::BACK()), None, "nothing before the first step");
            assert!(next.x < start.x && (start.y - next.y).abs() < 0.5);
            let below = start.y > place(&mut b, S::STEP_GAME()).expect("steps").y + 20.0;
            assert_eq!(below, width < 700.0, "{width}");
            b.click(S::NEXT_STEP());
            b.texts();
            let back = place(&mut b, S::BACK());
            assert!(back.is_some_and(|b| b.x < next.x));
            assert_eq!((place(&mut b, S::NEXT_STEP()), place(&mut b, S::START())), (Some(next), Some(start)));
            b.click(S::NEXT_STEP());
            b.texts();
            assert_eq!((place(&mut b, S::BACK()), place(&mut b, S::NEXT_STEP()), place(&mut b, S::START())), (back, None, Some(start)));
        }
    }

    #[test]
    fn steps_can_be_reached_with_the_keyboard() {
        let mut b = Bench::new();
        b.texts();
        let key = |key| vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
        // Three tabs, then the steps.
        for _ in 0..5 {
            b.frame(key(egui::Key::Tab));
        }
        b.frame(key(egui::Key::Space));
        assert_eq!(b.st.servers.step, Step::Tracks);
    }

    #[test]
    fn the_original_half_offers_its_own_rules_only() {
        let mut b = Bench::new();
        b.st.servers.set_edition(crate::edition::Edition::Original);
        assert!(b.sees("Time Attack") && b.sees("Rounds") && !b.sees("Kart Cup") && !b.sees("Car Football"));
        b.click(S::CUSTOMIZE());
        assert!(b.sees(S::KIND()) && !b.sees(mode_name("items")));
        b.st.servers.step = Step::Tracks;
        assert!(b.sees("Track 00") && !b.sees(S::TRACKS_3D()) && !b.sees(S::CUPS()));
        b.st.servers.step = Step::People;
        b.click(S::ADVANCED());
        assert!(b.sees(S::PORT()) && !b.sees(S::SEC_MODES()) && !b.sees(S::TRACKS_3D()));
    }

    #[test]
    fn single_values_are_folded_away() {
        let mut b = Bench::new();
        assert!(!b.sees(S::KIND()) && !b.sees(mode_name("items")));
        b.click(S::CUSTOMIZE());
        assert!(b.sees(S::KIND()) && b.sees(mode_name("items")));
        b.st.servers.step = Step::People;
        assert!(b.sees(S::PASSWORD()) && !b.sees(S::PORT()) && !b.sees(S::MAX_PING()));
        b.click(S::ADVANCED());
        assert!(b.sees(S::PORT()) && b.sees(S::MAX_PING()) && b.sees(S::CHOICE()));
    }

    #[test]
    fn a_question_mark_explains_and_a_password_is_asked_for() {
        let mut b = Bench::new();
        assert!(!b.sees(S::HELP_GAME()));
        b.click("?");
        assert!(b.sees(S::HELP_GAME()));
        b.st.servers.form.needs_password = true;
        let chosen = b.st.servers.chosen.len();
        b.click(S::START());
        assert!(b.st.servers.message.is_none() && b.st.servers.chosen.len() == chosen, "the button is off and the reason beside it");
        assert!(b.texts().iter().any(|t| t.contains("password")));
    }

    #[test]
    fn the_router_leads_to_the_next_step() {
        let mut b = Bench::new();
        let ctx = b.ctx.clone();
        let mut texts = Vec::new();
        let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 3000.0))), ..Default::default() };
        let mut out = ctx.run_ui(raw, |ui| sample_reach(ui, &mut b.st.servers));
        out.textures_delta.clear();
        out.shapes.iter().for_each(|s| walk(&s.shape, &mut texts));
        let count = |s: &str| texts.iter().filter(|t| t.0 == s).count();
        assert_eq!((count(S::OPEN_PORT()), count(S::NET_SHARED()), count(S::NET_SHOULD())), (1, 1, 1));
        assert_eq!((count("http://192.168.178.1"), count("23600"), count("192.168.178.20")), (1, 1, 1));
        assert_eq!(count(S::COPY_NET()), 2, "not where nobody could get in");
        assert_eq!(count(S::COPY_HOME()), 4);
    }

    #[test]
    fn every_template_has_its_card() {
        let n = presets().len();
        assert_eq!(n, 9);
        for (i, p) in presets().iter().enumerate() {
            let (picture, what, _) = about_template(i);
            assert_ne!(what, S::T_OWN(), "{}", p.name);
            let m = p.game.modes;
            assert_eq!(picture.is_none(), m == Modes::default(), "{}", p.name);
            assert_eq!(what.to_lowercase().contains("item"), m.items, "{}", p.name);
        }
        assert_eq!(about_template(n).1, S::T_OWN());
    }
}
