//! Race menu of a network race (`FrameDialogInGameMenu`) and its second page (`FrameDialogInGameMenuAdvanced`), filled
//! by `DialogInGameMenu`. Its analysis of the original executable takes "hidden" and then "greyed" for every button.
//!
//! No picture of the original shows these two: the order is that of the data, the place of the rows is a draft.

use super::{Screen, dialog, popup_list, race_help};
use crate::set::MenuSet;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetMenuValues {
    /// Whether the server is a favourite; `None` on the own one, which the original does not offer.
    pub favourite: Option<bool>,
    /// The player may run the server.
    pub admin: bool,
    /// The own server: leaving ends the race for all.
    pub host: bool,
    /// The session has a lobby to go back to.
    pub lobby: bool,
    /// An invitation can be copied; `true`: it was.
    pub invitation: Option<bool>,
    /// The players may call a vote; one is on.
    pub ballots: bool,
    pub ballot: bool,
    /// The server shows panels at the edge of the screen; `true`: the player wants them.
    pub panels: Option<bool>,
    /// Matches of two teams, which one can stay out of; `true`: the player does.
    pub sits: Option<bool>,
}

const GREY: [f32; 4] = [0.72, 0.72, 0.72, 1.0];

/// First page. Team is for the team mode only and hidden else; Spectator is greyed where nobody can stay out. Own
/// rows, copies of its cards: `ButtonInvitation`, `ButtonManage` and `ButtonLobby`.
pub fn net_race_menu(set: &MenuSet, v: &NetMenuValues) -> Option<Screen> {
    const ROWS: [&str; 9] = [
        "ButtonHelp",
        "ButtonTeam",
        "ButtonMakeFavourite",
        "ButtonInvitation",
        "CheckSpectator",
        "ButtonSpectator",
        "ButtonAdvanced",
        "ButtonManage",
        "ButtonLobby",
    ];
    let mut s = dialog(set, "FrameDialogInGameMenu")?;
    s.runtime.backdrops.insert("FrameDialogInGameMenu>QuadBg".into());
    let grid = s.root.find_mut("GridButtons")?;
    let card = grid.children.iter().find(|c| c.id.as_deref() == Some("ButtonAdvanced"))?.clone();
    for id in ["ButtonInvitation", "ButtonManage", "ButtonLobby"] {
        let mut own = card.clone();
        own.id = Some(id.into());
        grid.children.push(own);
    }
    let favourite = if v.favourite == Some(true) { "Remove server from favourite" } else { "Add server to favourite" };
    buttons(
        &mut s,
        &[
            ("ButtonHelp", "Help"),
            ("ButtonMakeFavourite", favourite),
            ("ButtonSpectator", if v.sits == Some(true) { "Play again" } else { "Spectator" }),
            ("ButtonAdvanced", "Advanced"),
            ("ButtonResume", "Resume"),
            ("ButtonExit", if v.host { "Stop server" } else { "Leave server" }),
            ("ButtonInvitation", if v.invitation == Some(true) { "Invitation copied" } else { "Copy the invitation" }),
            ("ButtonManage", "Manage the server"),
            ("ButtonLobby", "Back to the lobby"),
        ],
    );
    for (id, there) in [("ButtonInvitation", v.invitation.is_some()), ("ButtonManage", v.admin), ("ButtonLobby", v.lobby)] {
        if !there {
            s.hide(&[id]);
        }
    }
    s.hide(&["ButtonTeam", "CheckSpectator"]);
    if v.favourite.is_none() {
        s.hide(&["ButtonMakeFavourite"]);
    }
    if v.sits.is_none() {
        grey(&mut s, "ButtonSpectator");
    }
    s.pack_rows("GridButtons", false, &ROWS);
    Some(s)
}

/// Own row of the second page.
pub const PANELS_BUTTON: &str = "ButtonServerPanels";

/// "Advanced". Restart and Next work at once for who runs the server; Next calls a vote for the others; Vote is hidden with votes
/// switched off and greyed without one. What has no function here is greyed.
pub fn net_race_menu_advanced(set: &MenuSet, v: &NetMenuValues) -> Option<Screen> {
    const ROWS: [&str; 16] = [
        "ButtonRestart",
        "ButtonNext",
        "ButtonVote",
        PANELS_BUTTON,
        "LabelSep1",
        "ButtonLadderRankings",
        "ButtonPlayerProfile",
        "ButtonReferee",
        "ButtonInputSettings",
        "ButtonStereoscopySettings",
        "LabelSep2",
        "ButtonSaveChallenge",
        "ButtonSaveReplay",
        "ButtonSavePrevReplay",
        "LabelSep3",
        "ButtonCancel",
    ];
    let mut s = dialog(set, "FrameDialogInGameMenuAdvanced")?;
    s.runtime.backdrops.insert("FrameDialogInGameMenuAdvanced>QuadBg".into());
    if let Some(on) = v.panels {
        let grid = s.root.find_mut("Grid")?;
        let mut own = grid.children.iter().find(|c| c.id.as_deref() == Some("ButtonInputSettings"))?.clone();
        own.id = Some(PANELS_BUTTON.into());
        grid.children.push(own);
        buttons(&mut s, &[(PANELS_BUTTON, if on { "Hide the server's panels" } else { "Show the server's panels" })]);
    }
    buttons(
        &mut s,
        &[
            ("ButtonRestart", "Restart"),
            ("ButtonNext", if v.admin { "Next challenge" } else { "Callvote next challenge" }),
            ("ButtonVote", "Vote"),
            ("ButtonPlayerProfile", "Player profile"),
            ("ButtonReferee", "Become referee"),
            ("ButtonInputSettings", "Input Settings"),
            ("ButtonStereoscopySettings", "3D Glasses Settings"),
            ("ButtonSaveChallenge", "Save challenge"),
            ("ButtonSaveReplay", "Save replay"),
            ("ButtonSavePrevReplay", "Save previous replay"),
            ("ButtonCancel", "Cancel"),
        ],
    );
    s.hide(&["ButtonLadderRankings"]);
    if !v.admin {
        s.hide(&["ButtonRestart"]);
    }
    if !v.admin && !v.ballots {
        s.hide(&["ButtonNext"]);
    }
    if !v.ballots {
        s.hide(&["ButtonVote"]);
    } else if !v.ballot {
        grey(&mut s, "ButtonVote");
    }
    for id in ["ButtonPlayerProfile", "ButtonReferee", "ButtonSaveChallenge", "ButtonSaveReplay", "ButtonSavePrevReplay"] {
        grey(&mut s, id);
    }
    // The original's dividers are the text "------".
    for id in ["LabelSep1", "LabelSep2", "LabelSep3"] {
        s.runtime.set_literal(&format!("/{id}"), "");
    }
    s.pack_rows("Grid", true, &ROWS);
    s.center_x("ButtonCancel", 0.0);
    Some(s)
}

/// "Help": the original's explanation of the mode (`frame`), or with `rules` (title and text) those of the server in
/// its place. The small button, in the original for the help at the start of a race, goes to the other one.
pub fn net_race_help(set: &MenuSet, frame: Option<&str>, rules: Option<(&str, &str)>) -> Option<Screen> {
    let mut s = race_help(None, set, frame.unwrap_or("FrameRounds"), false)?;
    if let Some((title, text)) = rules {
        s.runtime.set_literal("/LabelRaceTypeDlg", title);
        s.runtime.set_literal("/LabelExplainationDlg", text);
    }
    s.runtime.set("ButtonIsDisplayRaceHelp/EntryStrInt1", if rules.is_some() { "Rules of the mode" } else { "Rules of this server" });
    if frame.is_none() {
        s.hide(&["ButtonIsDisplayRaceHelp"]);
    }
    Some(s)
}

/// `FrameDialogVote`: yes or no to `what`, ready to show.
pub fn net_race_vote(set: &MenuSet, what: &str) -> Option<Screen> {
    let mut s = dialog(set, "FrameDialogVote")?;
    buttons(&mut s, &[("ButtonVoteYes", "Vote Yes"), ("ButtonVoteNo", "Vote No"), ("ButtonCancel", "Cancel")]);
    s.runtime.set_literal("/LabelCallVoteCmd", what);
    Some(s)
}

/// Rows to click (`GridContainer#<i>`) in the original's list window; the texts are ready to show.
pub fn net_race_list(set: &MenuSet, title: &str, rows: &[String]) -> Option<Screen> {
    let mut s = popup_list(set, title, &rows.iter().map(String::as_str).collect::<Vec<_>>(), (1, 1))?;
    s.hide(&["LabelCurPage"]);
    for (i, text) in rows.iter().enumerate() {
        s.runtime.set_literal(&format!("GridContainer#{i}/EntryStrInt1"), text);
    }
    Some(s)
}

/// Own texts of these pages.
pub fn texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    match lang {
        "de" => &[
            ("Copy the invitation", "Einladung kopieren"),
            ("Invitation copied", "Einladung kopiert"),
            ("Manage the server", "Server verwalten"),
            ("Back to the lobby", "Zurück in die Lobby"),
            ("Play again", "Wieder mitspielen"),
            ("Rules of this server", "Regeln dieses Servers"),
            ("Rules of the mode", "Regeln des Spielmodus"),
            ("End the race", "Rennen beenden"),
            ("Remove a player", "Spieler entfernen"),
            ("Server settings", "Servereinstellungen"),
            ("Nobody else is here.", "Sonst ist niemand hier."),
            ("Kick from the server", "Vom Server entfernen"),
            ("Ban from the server", "Auf dem Server sperren"),
            ("Leave server", "Server verlassen"),
            ("Stop server", "Server beenden"),
            ("Stop the server? The other players are disconnected.", "Server beenden? Die anderen Spieler werden getrennt."),
            ("End the race for all players?", "Das Rennen für alle beenden?"),
            ("Ban %1 from this server?", "%1 auf diesem Server sperren?"),
            ("The settings are being fetched...", "Einstellungen werden geholt ..."),
            ("Players at most: %1", "Höchstens Spieler: %1"),
            ("Visible in the network: %1", "Im Netzwerk sichtbar: %1"),
            ("Only friends may join: %1", "Nur Freunde: %1"),
            ("Who chooses the game: %1", "Spielwahl: %1"),
            ("the operator", "Betreiber"),
            ("all by vote", "Abstimmung"),
            ("nobody, always the same", "immer gleich"),
            ("Time to vote: %1 s", "Zeit zum Abstimmen: %1 s"),
            ("Start when ready: %1", "Start, wenn bereit: %1"),
            ("Start after: %1", "Start nach: %1"),
            ("Longest delay: %1", "Höchster Ping: %1"),
            ("no limit", "ohne Grenze"),
            ("Chat: %1", "Chat: %1"),
            ("Votes in the race: %1", "Abstimmen im Rennen: %1"),
            ("Stop the vote", "Abstimmung abbrechen"),
            ("Hide the server's panels", "Anzeigen des Servers aus"),
            ("Show the server's panels", "Anzeigen des Servers ein"),
            ("Live ranking", "Rangliste"),
            ("Server records", "Serverrekorde"),
            ("Track", "Strecke"),
            ("Next track", "Nächste Strecke"),
            ("Author time", "Autorenzeit"),
            ("Vote for the next track", "Nächste Strecke abstimmen"),
            ("$<%1$> asks: %2 ?", "$<%1$> fragt: %2?"),
            ("there is no vote on", "Es läuft keine Abstimmung"),
            ("only one vote in three minutes", "Nur eine Abstimmung in drei Minuten"),
            ("the last vote has only just ended", "Die letzte Abstimmung ist gerade erst vorbei"),
            ("there is no chat on this server", "Auf diesem Server gibt es keinen Chat"),
            ("too many lines, wait a moment", "Zu viele Zeilen, warte kurz"),
            ("a line has 1 to 120 visible characters", "Eine Zeile hat 1 bis 120 sichtbare Zeichen"),
            ("A match lasts %1 minutes. After a draw the next goal wins.", "Eine Partie dauert %1 Minuten. Bei Unentschieden gewinnt das nächste Tor."),
            ("Every track lasts %1 minutes.", "Jede Strecke dauert %1 Minuten."),
            ("The track ends at %1 points.", "Die Strecke endet bei %1 Punkten."),
            ("Laps on every track: %1", "Runden auf jeder Strecke: %1"),
            ("Race %1 of %2", "Rennen %1 von %2"),
            ("Extensions:", "Erweiterungen:"),
            ("No extensions: the race is as in the original.", "Keine Erweiterungen: Das Rennen läuft wie im Original."),
            ("Boxes on the track give items for and against the others.", "Kisten auf der Strecke geben Items für dich und gegen andere."),
            ("Push the big ball into the goal of the others.", "Schiebt den großen Ball ins Tor der anderen."),
            ("Cars touch and push each other.", "Die Wagen berühren und schieben sich."),
            ("In at one portal, out at the other at full speed.", "In ein Portal hinein, mit vollem Tempo aus dem anderen."),
            ("Some ways only open when all help.", "Manche Wege öffnen sich nur, wenn alle mithelfen."),
            ("Moving Parts", "Bewegliche Teile"),
            ("Gates and platforms of the track move.", "Tore und Plattformen der Strecke bewegen sich."),
        ],
        _ => &[],
    }
}

fn buttons(s: &mut Screen, list: &[(&str, &str)]) {
    for (id, text) in list {
        s.runtime.set(&format!("{id}/EntryStrInt1"), text);
    }
}

/// The disabled text colour of the style is dark blue: unreadable on the grey button.
fn grey(s: &mut Screen, id: &str) {
    s.runtime.disabled.insert(id.to_string());
    s.runtime.colors.insert(format!("{id}/EntryStrInt1"), GREY);
}

impl Screen {
    /// One row per control of `ids` that is shown. The box of a grid fits its content and lies at its position by the
    /// grid's own alignment: `top` below it, else around it (as measured on `FrameDialogQuitRace`).
    fn pack_rows(&mut self, grid: &str, top: bool, ids: &[&str]) {
        let shown: Vec<&str> = ids.iter().copied().filter(|id| !self.runtime.hidden.contains(*id)).collect();
        let Some(g) = self.root.find_mut(grid) else { return };
        let (Some((c, half)), Some(cell)) = (crate::scene::geometry(g), g.grid.map(|g| g.cell[1])) else { return };
        let first = g.pos[1] + if top { -0.5 } else { (shown.len() as f32 - 1.0) * 0.5 } * cell;
        for (k, id) in shown.iter().enumerate() {
            let Some(it) = g.children.iter_mut().find(|x| x.id.as_deref() == Some(*id)) else { continue };
            // The middle of a card without a box of its own is its position.
            let own = crate::scene::geometry(it).filter(|(_, h)| h[1] > 0.0).map_or(it.pos[1], |(m, _)| m[1]);
            let left = if id.starts_with("Label") { it.pos[0] } else { c[0] + half[0] };
            let (dx, dy) = (left - it.pos[0], first - k as f32 * cell - own);
            it.translate(dx, dy);
        }
    }

    fn center_x(&mut self, id: &str, x: f32) {
        if let Some(it) = self.root.find_mut(id) {
            let Some(e) = it.extent() else { return };
            it.translate(x - (e[0] + e[2]) * 0.5, 0.0);
        }
    }
}
