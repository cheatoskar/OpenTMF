//! Network play (docs/netzspiel.md). The pages are the game's own: `FrameNetworkLan` (games of the network),
//! `FrameNetworkCreate` (open a game), `FrameDialogJoin` and `FrameDialogAskPassword`. The original goes from there
//! straight into a race; the lobby is an addition and uses the parts of `FrameNetworkLan`. No reference image of these
//! pages exists, their layout is that of the menu data except where noted.

use super::{Screen, ask_string, card, dialog, nav, pager, wait_message};
use crate::archive::Value;
use crate::model::Item;
use crate::scene;
use crate::set::MenuSet;

/// The lobby on the menu stack (a copy of `FrameNetworkLan`).
pub const LOBBY_FRAME: &str = "FrameNetworkLobby";
/// Added cards of `FrameNetworkLan`.
pub const ADDRESS_CARD: &str = "CardNetAddress";
pub const CLEAR_CARD: &str = "CardNetClear";
/// Added card of the page of the servers: the words behind the player's key.
pub const KEY_CARD: &str = "CardNetKey";
/// Favourite in the window of a server; the original has it in the menu of the race (`FrameDialogInGameMenu`).
pub const FAVOURITE_BUTTON: &str = "ButtonMakeFavourite";
/// Names and tracks on a page of `FrameDialogJoin`. The buttons of its two pagers end in `Players` and `Challenges`.
pub const JOIN_PLAYERS: usize = 8;
pub const JOIN_TRACKS: usize = 12;
/// Added cards of the lobby, above the two of the page.
pub const READY_CARD: &str = "CardNetReady";
pub const FETCH_CARD: &str = "CardNetFetch";
/// The page on which a game is put together (also a copy of `FrameNetworkLan`).
pub const GAME_FRAME: &str = "FrameNetworkGame";
/// Rows of `GridServers` and `GridPlayers`.
pub const SERVER_PAGE: usize = 10;
pub const PLAYER_PAGE: usize = 12;

/// The page of the servers (`FrameInternetLeague`), its tabs and what can be clicked besides them.
pub const ONLINE_FRAME: &str = "FrameInternetLeague";
/// Servers per page (`CardsGrid`).
pub const ONLINE_PAGE: usize = 8;
/// The cross on a favourite, behind the card's id.
pub const NOT_FAVOURITE: &str = "ButtonAskNotFavourite";

/// Own texts, added to the game's catalogue.
pub(crate) fn texts(lang: &str) -> &'static [(&'static str, &'static str)] {
    match lang {
        "de" => &[
            ("Games in your network", "Spiele in deinem Netzwerk"),
            ("Create a server, or enter an address.", "Erstelle einen Server oder gib eine Adresse ein."),
            ("Look under \"All\", or create a server.", "Schau unter \"Alle\" oder erstelle einen Server."),
            ("No server with players right now.", "Gerade fährt niemand auf einem passenden Server."),
            ("You have no favourites yet.", "Du hast noch keine Favoriten."),
            ("Click a server and add it to them.", "Klicke einen Server an und füge ihn hinzu."),
            ("No server fits this search.", "Kein Server passt zu dieser Suche."),
            ("Searching for servers...", "Server werden gesucht ..."),
            ("The list of servers on the internet does not answer.", "Die Serverliste im Internet antwortet nicht."),
            ("Favourites, your network and addresses work without it.", "Favoriten, dein Netzwerk und Adressen gehen auch so."),
            ("internet list silent", "Internetliste antwortet nicht"),
            ("Show publicly:", "Öffentlich zeigen:"),
            ("Show this game to everybody in the list of servers?\nYour internet address will be visible to all,\nand UDP port %1 has to be open in your router.", "Dieses Spiel allen in der Serverliste zeigen?\nDeine Internetadresse ist dann für alle sichtbar,\nund UDP-Port %1 muss im Router offen sein."),
            ("Public list:", "Serverliste:"),
            ("being checked", "wird geprüft"),
            ("shown there", "eingetragen"),
            ("not shown: UDP port %1 is closed", "nicht gezeigt: UDP-Port %1 ist zu"),
            ("not accepted there", "dort nicht angenommen"),
            ("it does not answer", "antwortet nicht"),
            ("The favourites could not be saved.", "Die Favoriten konnten nicht gespeichert werden."),
            ("This server does not tell strangers how it is doing.", "Dieser Server gibt vor dem Beitreten keine Auskunft."),
            ("Enter address", "Adresse eingeben"),
            ("Clear addresses", "Adressen löschen"),
            ("My key", "Mein Schlüssel"),
            ("You only need this to play as the same player on another computer:\ncopy your key there and you keep your name and points on servers.\nGive it to nobody, whoever has it can play as you.", "Das brauchst du nur, um an einem anderen Rechner derselbe Spieler zu sein:\nKopier deinen Schlüssel dorthin, dann behältst du Namen und Punkte auf Servern.\nGib ihn niemandem: Wer ihn hat, kann als du spielen."),
            ("Copy key", "Schlüssel kopieren"),
            ("Use another key", "Anderer Schlüssel"),
            ("Paste the key of the other computer (Ctrl+V):", "Schlüssel des anderen Rechners einfügen (Strg+V):"),
            ("This is not a complete key. Copy it again.", "Das ist kein vollständiger Schlüssel. Kopier ihn noch einmal."),
            ("Your key is copied.\nPaste it on the other computer under \"My key\".", "Dein Schlüssel ist kopiert.\nFüg ihn am anderen Rechner unter „Mein Schlüssel“ ein."),
            ("The key could not be read.", "Der Schlüssel konnte nicht gelesen werden."),
            ("This is your key now. The old one is kept beside it.", "Das ist jetzt dein Schlüssel. Der alte bleibt daneben liegen."),
            ("The key could not be saved.", "Der Schlüssel konnte nicht gespeichert werden."),
            ("The vote decides what is played", "Die Abstimmung entscheidet, was gespielt wird"),
            ("Starts when %1 players are ready", "Start, sobald %1 Spieler bereit sind"),
            ("The game starts by itself soon", "Das Spiel startet gleich von selbst"),
            ("Waiting for more players", "Es fehlen noch Mitspieler"),
            ("Last addresses", "Letzte Adressen"),
            ("Address of the game (address or address:port)", "Adresse des Spiels (Adresse oder Adresse:Port)"),
            ("This is not a valid address.", "Das ist keine gültige Adresse."),
            ("other version", "andere Version"),
            ("Port :", "Port:"),
            ("Track:", "Strecke:"),
            ("Waiting room", "Warteraum"),
            ("Connecting to the game...", "Verbindung zum Spiel wird aufgebaut ..."),
            ("Status:", "Stand:"),
            ("Waiting for the host to start", "Der Gastgeber hat noch nicht gestartet"),
            ("Everybody can join now. Press Start when all are here.", "Alle können jetzt beitreten. Start, wenn alle da sind."),
            ("The race is running", "Das Rennen läuft"),
            ("The connection is lost, trying again...", "Verbindung verloren, neuer Versuch ..."),
            ("You do not have this track.", "Diese Strecke hast du nicht."),
            ("Your file of this track is a different one.", "Deine Datei dieser Strecke ist eine andere."),
            ("In your network: %1", "In deinem Netzwerk: %1"),
            ("From the internet: open UDP port %1 in your router", "Aus dem Internet: UDP-Port %1 im Router für diesen"),
            ("for this computer. The address to give to others is", "Rechner freigeben. Die Adresse für die anderen"),
            ("shown in your router.", "zeigt dir dein Router an."),
            ("Drive", "Mitfahren"),
            ("lost", "getrennt"),
            ("Wrong password, try again", "Falsches Passwort, neuer Versuch"),
            ("The game is full.", "Das Spiel ist voll."),
            ("Your OpenTMF is older than the one of this game.\nUpdate it to join.", "Dein OpenTMF ist älter als das dieses Spiels.\nAktualisiere es, dann kannst du beitreten."),
            ("This game runs an older OpenTMF than yours.\nIts owner has to update it.", "Dieses Spiel läuft mit einem älteren OpenTMF als deinem.\nWer es betreibt, muss es aktualisieren."),
            ("Too many attempts. Wait a minute.", "Zu viele Versuche. Warte eine Minute."),
            ("The game was closed.", "Das Spiel wurde beendet."),
            ("No answer. Is the address right, the game open\nand the port open in the router?", "Keine Antwort. Stimmt die Adresse, ist das Spiel offen\nund der Port im Router freigegeben?"),
            ("The connection broke down.", "Die Verbindung ist abgebrochen."),
            ("Port %1 is already in use. Choose another one.", "Port %1 ist schon belegt. Nimm einen anderen."),
            ("The game could not be opened: %1", "Das Spiel konnte nicht geöffnet werden: %1"),
            ("None of these tracks can be played over the network.", "Keine dieser Strecken lässt sich im Netzwerk fahren."),
            ("End the game for all players?", "Das Spiel für alle beenden?"),
            ("Leave the game?", "Das Spiel verlassen?"),
            ("You are banned from this server.", "Du bist auf diesem Server gesperrt."),
            ("Only friends of the owner can join here.", "Hier kommen nur Freunde des Besitzers hinein."),
            ("You have joined from another computer.", "Du bist von einem anderen Rechner aus beigetreten."),
            ("You were removed from the game.", "Du wurdest aus dem Spiel entfernt."),
            ("Your connection to this server is too slow.", "Deine Verbindung zu diesem Server ist zu langsam."),
            ("This is not the server you know under this address.\nIt was set up anew, or somebody pretends to be it.\nAsk its owner. Join all the same?", "Das ist nicht der Server, den du unter dieser Adresse kennst.\nEr wurde neu eingerichtet, oder jemand gibt sich für ihn aus.\nFrag den Besitzer. Trotzdem beitreten?"),
            ("The server has no track yet.", "Der Server hat noch keine Strecke."),
            ("This game needs a newer version of OpenTMF.", "Dieses Spiel braucht eine neuere OpenTMF-Version."),
            ("This game needs OpenTMF with mods.", "Dieses Spiel braucht OpenTMF mit Mods."),
            ("This track needs OpenTMF with mods.", "Diese Strecke braucht OpenTMF mit Mods."),
            ("The game data for 3D tracks is missing.", "Die Spieldaten für 3D-Strecken fehlen."),
            ("Kart Cup", "Kart-Cup"),
            ("Kart Cup without collisions", "Kart-Cup ohne Kollisionen"),
            ("Cup with collisions", "Cup mit Kollisionen"),
            ("Kart and Portals", "Kart und Portale"),
            ("Portal Race", "Portal-Rennen"),
            ("Portal Co-op", "Portal-Koop"),
            ("Cup", "Cup"),
            ("Co-op", "Koop"),
            ("Kart Items", "Kart-Items"),
            ("Collisions", "Kollisionen"),
            ("Portals", "Portale"),
            ("Game:", "Spiel:"),
            ("Session:", "Ablauf:"),
            ("Settings:", "Einstellungen:"),
            ("as usual", "wie immer"),
            ("changed", "geändert"),
            ("Race:", "Rennen:"),
            ("Races:", "Rennen:"),
            ("Laps:", "Runden:"),
            ("Tracks:", "Strecken:"),
            ("Time limit:", "Zeitlimit:"),
            ("3D tracks:", "3D-Strecken:"),
            ("3D model:", "3D-Modell:"),
            ("Pass tracks on:", "Strecken weitergeben:"),
            ("none", "keine"),
            ("in turn", "der Reihe nach"),
            ("random", "zufällig"),
            ("by hand", "von Hand"),
            ("as in the track", "wie in der Strecke"),
            ("Choose the game", "Spiel wählen"),
            ("Propose a game", "Spiel vorschlagen"),
            ("Ready", "Bereit"),
            ("Not ready yet", "Noch nicht bereit"),
            ("Get the track", "Strecke holen"),
            ("ready", "bereit"),
            ("Proposals, click to vote:", "Vorschläge, zum Abstimmen anklicken:"),
            ("Tracks of the server", "Strecken des Servers"),
            ("Get this track from the server (%1 MB)?\nIt goes into your OpenTMF folder.", "Diese Strecke vom Server holen (%1 MB)?\nSie kommt in deinen OpenTMF-Ordner."),
            ("Give your tracks to players who lack them?", "Deine Strecken an Spieler weitergeben, denen sie fehlen?"),
            ("These 3D models are by others, check their licence:", "Diese 3D-Modelle sind von anderen, prüfe ihre Lizenz:"),
            ("Loading the track: %1 %", "Strecke wird geladen: %1 %"),
            ("this server does not offer the session type", "dieser Server bietet diesen Ablauf nicht an"),
            ("gates that need several cars at once do not go with points against each other", "Tore für mehrere Autos passen nicht zu Punkten gegeneinander"),
            ("gates that need several cars at once do not go with time attack, where everybody starts at another time", "Tore für mehrere Autos passen nicht zum Zeitfahren, bei dem jeder zu einer anderen Zeit startet"),
            ("3D model tracks are not allowed on this server", "3D-Strecken sind auf diesem Server nicht erlaubt"),
            ("'%1' is not allowed on this server", "%1 ist auf diesem Server nicht erlaubt"),
            ("'%1' is not possible over the network yet", "%1 geht im Netzwerk noch nicht"),
            ("%1 tracks are not ranked by time and cannot be played over the network yet", "Strecken der Art %1 zählen nicht nach Zeit und gehen im Netzwerk noch nicht"),
            ("%1 tracks are the most", "Mehr als %1 Strecken gehen nicht"),
            ("%1: %2 is not between %3 and %4", "%1: %2 liegt nicht zwischen %3 und %4"),
            ("name: 1 to %1 bytes of visible characters", "Name: 1 bis %1 Bytes aus sichtbaren Zeichen"),
            ("not allowed with this role", "das darfst du auf diesem Server nicht"),
            ("no such player", "diesen Spieler gibt es nicht mehr"),
            ("no such track", "diese Strecke gibt es nicht mehr"),
            ("no such proposal", "diesen Vorschlag gibt es nicht mehr"),
            ("only for players", "nur für Spieler"),
            ("wrong or used up code", "der Code ist falsch oder verbraucht"),
            ("not against somebody with the same role", "nicht gegen jemanden mit derselben Rolle"),
            ("the track belongs to the game that is on or comes next", "die Strecke gehört zum laufenden oder nächsten Spiel"),
            ("there is no vote on this server", "auf diesem Server wird nicht abgestimmt"),
            ("the game is on already", "das Spiel läuft schon"),
            ("there is no track for this game yet", "für dieses Spiel gibt es noch keine Strecke"),
            ("there is no track on this server yet", "auf diesem Server gibt es noch keine Strecke"),
            ("a track of the list is not on this server", "eine Strecke der Liste ist nicht auf diesem Server"),
            ("there is no race", "es läuft kein Rennen"),
            ("enough proposals; vote for one of them", "es gibt genug Vorschläge, stimme für einen davon"),
            ("too many requests", "zu viele Anfragen, warte einen Moment"),
            ("the answer is too long", "die Antwort ist zu lang"),
            ("the server does not run", "der Server läuft nicht"),
            ("too large for a track", "zu groß für eine Strecke"),
            ("all tracks together may have %1 MB", "alle Strecken zusammen dürfen höchstens %1 MB haben"),
            ("other tracks are being read; try again in a moment", "es werden gerade andere Strecken gelesen; versuch es gleich noch einmal"),
            ("the last owner cannot be removed", "der letzte Besitzer lässt sich nicht entfernen"),
            ("the list is full", "die Liste ist voll"),
            ("Choose at least one track.", "Wähle mindestens eine Strecke."),
            ("Invitation:", "Einladung:"),
            ("Address:", "Adresse:"),
            ("In your VPN: %1", "In deinem VPN: %1"),
            ("click to copy", "zum Kopieren anklicken"),
            ("copied", "kopiert"),
            ("on", "an"),
            ("off", "aus"),
            ("|Net|Final standings", "Endstand"),
            ("|Net|Race", "Rennen"),
            ("|Net|Total", "Gesamt"),
            ("Tracks of the cup", "Strecken des Cups"),
            ("Cup:", "Cup:"),
            ("Start order:", "Startplätze:"),
            ("last one first", "Letzter vorn"),
            ("leader first", "Führender vorn"),
            ("by player number", "nach Nummer"),
            ("Points:", "Punkte:"),
            ("as in the game (10, 6, 4 ...)", "wie das Spiel (10, 6, 4 ...)"),
            ("Kart (15, 12, 10 ...)", "Kart (15, 12, 10 ...)"),
            ("after each race", "nach jedem Rennen"),
            ("End the cup?", "Den Cup beenden?"),
            ("own choice", "eigene Auswahl"),
            ("Not here:", "Nicht vorhanden:"),
            ("Starter Cup", "Einsteiger-Cup"),
            ("Expert Cup", "Profi-Cup"),
            ("Night Cup", "Nacht-Cup"),
            ("Five Lap Cup", "Fünf-Runden-Cup"),
            ("Choose the tracks", "Strecken wählen"),
            ("List:", "Liste:"),
            ("My tracks", "Meine Strecken"),
            ("3D tracks", "3D-Strecken"),
            ("There are no tracks to choose from.", "Es gibt keine Strecken zur Auswahl."),
            ("|Net|Team", "Team"),
            ("|Net|Waiting for the others", "Warten auf die anderen"),
            ("|Net|You drive in the next race", "Du fährst ab dem nächsten Rennen"),
            ("|Net|You play in the next match", "Du bist in der nächsten Partie dabei"),
            ("|Net|You are only watching: /afk", "Du schaust nur zu: /afk"),
            ("|Net|You are only watching: press any key", "Du schaust nur zu: Taste drücken"),
        ],
        _ => &[],
    }
}

/// One game of the list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ServerRow {
    pub name: String,
    pub players: usize,
    pub locked: bool,
    /// Icon of the kind of game.
    pub mode: &'static str,
    /// Another version: greyed.
    pub foreign: bool,
}

/// The two lists of the page have headers with the same ids: the right one gets its own.
fn own_player_header(s: &mut Screen) {
    if let Some(h) = s.root.find_mut("FramePlayers").and_then(|p| p.find_mut("FrameHeader")) {
        for (from, to) in [("LabelTitle", "LabelTitleRight"), ("EntryCount", "EntryCountRight")] {
            if let Some(i) = h.find_mut(from) {
                i.id = Some(to.into());
            }
        }
    }
}

/// A copy of card `of`, `dy` higher.
pub(super) fn copy_card(s: &mut Screen, of: &str, id: &str, dy: f32) {
    let Some(mut c) = s.root.find(of).cloned() else { return };
    c.translate(0.0, dy);
    c.id = Some(id.into());
    if let Some(p) = s.root.find_mut("FrameContent") {
        p.children.push(c);
    }
}

/// Games of the network (`FrameNetworkLan`): `rows` of page `page.0` (1-based) of `page.1`, `total` games. The right
/// list (players in the original, which a search does not tell) holds the addresses joined last, as targets
/// (`GridPlayers#<i>`). Added: a card for an address typed by hand, one that clears the addresses.
pub fn network_lan(set: &MenuSet, rows: &[ServerRow], total: usize, page: (u32, u32), addresses: &[String]) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameNetworkLan")?;
    own_player_header(&mut s);
    nav(&mut s, ("On a local network", "Games in your network", "Lan"), "Back");
    card(&mut s, "CardRefresh", "Refresh", "Lan");
    card(&mut s, "CardCreate", "Create", "Create");
    let y = |s: &Screen, id: &str| s.root.find(id).map_or(0.0, |c| c.pos[1]);
    let pitch = y(&s, "CardRefresh") - y(&s, "CardCreate");
    copy_card(&mut s, "CardRefresh", ADDRESS_CARD, pitch);
    card(&mut s, ADDRESS_CARD, "Enter address", "Browse");
    if !addresses.is_empty() {
        copy_card(&mut s, "CardRefresh", CLEAR_CARD, 2.0 * pitch);
        card(&mut s, CLEAR_CARD, "Clear addresses", "Browse");
    }
    s.runtime.set("/EntryCount", &total.to_string());
    for (id, r) in s.fill_rows("GridServers", &vec![Some("Server"); rows.len()]).iter().zip(rows) {
        let name = if r.foreign { format!("{} ({})", r.name, set.assets.catalog.tr("other version")) } else { r.name.clone() };
        s.runtime.set_literal(&format!("{id}/EntryPureServerName"), &name);
        s.runtime.set(&format!("{id}/EntryPlayersCount"), &r.players.to_string());
        s.runtime.set(&format!("{id}/EnumRaceType"), if r.mode.is_empty() { "RT_TimeAttack" } else { r.mode });
        if r.locked {
            s.runtime.set(&format!("{id}/EnumIsPrivate"), "StatePrivate");
        }
        // Ladder, difficulty, favourites and the environment do not exist here.
        for part in ["EntryLadderServerLimitMax", "LabelLadderMin-Max", "EntryLadderServerLimitMin", "QuadIconLadderPoints", "EnumLevel", "ButtonBannerEnv", "ButtonAskNotFavourite"] {
            s.runtime.hide(&format!("{id}/{part}"));
        }
        if r.foreign {
            s.runtime.disabled.insert(id.clone());
        }
    }
    if page.1 > 1 {
        pager(&mut s, page);
    } else {
        s.hide(&["PagerGridServers"]);
    }
    s.hide(&["PagerGridPlayers"]);
    if addresses.is_empty() {
        s.hide(&["FramePlayers"]);
        return Some(s);
    }
    s.runtime.set("/LabelTitleRight", "Last addresses");
    let ids = s.fill_rows("GridPlayers", &vec![Some("Player"); addresses.len()]);
    for (id, a) in ids.iter().zip(addresses) {
        s.runtime.set_literal(&format!("{id}/EntryHostName"), a);
        s.runtime.clickable.insert(format!("{id}/EntryHostName"));
    }
    Some(s)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnlineTab {
    Suggested,
    Favourites,
    #[default]
    All,
}

/// How far away a server is, as the traffic light of its card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Light {
    Green,
    Yellow,
    Red,
}

/// One server of the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OnlineRow {
    /// With colour codes.
    pub name: String,
    /// `None`: it has not answered.
    pub players: Option<usize>,
    pub locked: bool,
    /// Icon of the kind of game.
    pub mode: Option<&'static str>,
    pub light: Option<Light>,
    /// Another version: greyed.
    pub foreign: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OnlineValues {
    pub tab: OnlineTab,
    /// Servers of this page and of all pages.
    pub rows: Vec<OnlineRow>,
    pub total: usize,
    pub page: (u32, u32),
    /// Instead of rows, msgids.
    pub notes: Vec<&'static str>,
    /// Kind of game shown (msgid) and the words searched for.
    pub filter: &'static str,
    pub search: String,
    /// The public list was asked and does not answer.
    pub without_list: bool,
}

/// The original lines the controls of `GridModeEnviroName` up while it runs: kind of game, (banner), name, from the
/// edge of the players' field to the light.
fn lay_out_card(card: &mut Item) -> Option<()> {
    let (left, right) = {
        let (field, light) = (scene::geometry(card.find("QuadBgHandle")?)?, scene::geometry(card.find("EnumLevel")?)?);
        (field.0[0] - field.1[0], light.0[0] + light.1[0])
    };
    let icon = card.find_mut("EnumRaceType")?;
    let (c, half) = scene::geometry(icon)?;
    put(icon, Some(left), None, c[1]);
    let left = left - 2.0 * half[0] - GAP / 2.0;
    let name = card.find_mut("EntryPureServerName")?;
    put(name, Some(left), None, c[1]);
    name.set_field("text_max_width", Value::F32(left - right - GAP / 2.0));
    Some(())
}

/// Takes the control `id` out of the tree.
fn take(it: &mut Item, id: &str) -> Option<Item> {
    match it.children.iter().position(|c| c.id.as_deref() == Some(id)) {
        Some(i) => Some(it.children.remove(i)),
        None => it.children.iter_mut().find_map(|c| take(c, id)),
    }
}

fn rename(it: &mut Item, from: &str, to: &str) {
    if let Some(c) = it.find_mut(from) {
        c.id = Some(to.into());
    }
}

/// The servers (`FrameInternetLeague`): "Suggested" and "Favorites" in its window `FrameServersSimple`, "All" in
/// `FrameServersAll` with search and filter. Ladder, zones, player lists and the news of the zones do not exist here:
/// their frames are left out, the server column of "All" stands in the middle of a window as wide as itself. The
/// address card takes the place of "Rankings". The light, in the original the fit to the own ladder points, is the ping.
pub fn network_online(set: &MenuSet, v: &OnlineValues) -> Option<Screen> {
    let mut s = Screen::new(set, ONLINE_FRAME)?;
    nav(&mut s, ("Play Online", "Choose a Server", "Multiplayer"), "Back");
    let all = v.tab == OnlineTab::All;
    let rows = s.root.find("FrameServersAll")?.find("CardsGrid")?.grid;
    for id in ["FrameScores", "FrameLadder", "FrameZonesLadder", "FramePlayersLadder", if all { "FrameServersSimple" } else { "FrameServersAll" }] {
        take(&mut s.root, id);
    }
    rename(&mut s.root, "CardRankings", ADDRESS_CARD);
    for (id, text, icon) in [("CardSuggested", "Suggested", "ServersSuggested"), ("CardFavorites", "Favorites", "ServersFavorites"), ("CardAll", "All", "ServersAll"), (ADDRESS_CARD, "Enter address", "Browse"), ("CardCreate", "Create", "Create")] {
        card(&mut s, id, text, icon);
    }
    let tab = match v.tab {
        OnlineTab::Suggested => "CardSuggested",
        OnlineTab::Favourites => "CardFavorites",
        OnlineTab::All => "CardAll",
    };
    s.runtime.selected.insert(tab.into());
    let y = |s: &Screen, id: &str| s.root.find(id).map_or(0.0, |c| c.pos[1]);
    let pitch = y(&s, ADDRESS_CARD) - y(&s, "CardCreate");
    copy_card(&mut s, ADDRESS_CARD, KEY_CARD, pitch);
    card(&mut s, KEY_CARD, "My key", "Profile");
    let tr = |m: &str| set.assets.catalog.tr(m).to_string();
    if all {
        let w = s.root.find_mut("FrameServersAll")?;
        let middle = w.find("QuadBg").and_then(scene::geometry)?.0[0];
        let mut path = take(w, "FramePath")?;
        for id in ["FrameZones", "FramePlayers", "FrameCurrentZoneDescription", "ButtonLogo", "FrameFilterGameType"] {
            take(w, id);
        }
        let column = w.find_mut("FrameServers")?;
        for id in ["FrameButtonServers", "FrameButtonPlayers"] {
            take(column, id);
        }
        let (c, half) = scene::geometry(column.find("QuadBgCardList")?)?;
        let dx = middle - c[0];
        for id in ["FrameServers", "ButtonRefresh", "GridButtons"] {
            w.find_mut(id)?.translate(dx, 0.0);
        }
        let from = path.find("QuadBgPath").and_then(scene::geometry)?.0[0];
        path.translate(middle - from, 0.0);
        w.children.push(path);
        // The edges of the window stand off the list as in `FrameServersSimple`.
        for (id, edge) in [("FrameServersAll>QuadBg", ("QuadBg", 0.031)), ("FrameTitle>QuadHeader", ("QuadHeader", 0.015))] {
            let old = w.find(edge.0).and_then(scene::geometry)?.1[0];
            s.runtime.widen.insert(id.into(), 2.0 * (half[0] + edge.1 - old));
        }
        let kind = format!("{} [{}]", tr("Filter game mode"), tr(v.filter));
        s.runtime.set_literal("ButtonFilterGameMode/EntryStrInt1", &kind);
        let head = match (v.search.is_empty(), v.without_list && !v.rows.is_empty()) {
            (false, _) => format!("{} {}", tr("Search filter:"), v.search),
            (true, true) => format!("{} {} ({})", v.total, tr("Servers"), tr("internet list silent")),
            (true, false) => format!("{} {}", v.total, tr("Servers")),
        };
        s.runtime.set_literal("/EntryCurrentLeague", &head);
        if v.search.is_empty() {
            s.hide(&["ButtonUp"]);
        }
    } else {
        s.texts(&[("CardRefresh/EntryStrInt1", "Refresh")]);
        s.runtime.set("/EnumIcon", if v.tab == OnlineTab::Suggested { "StateSuggested" } else { "StateFavourite" });
        rename(&mut s.root, "EntryCount", "EntryCountOnline");
        s.runtime.set("/EntryCountOnline", &v.total.to_string());
    }
    // Dialogs over the page have a title of their own.
    rename(&mut s.root, "LabelTitle", "LabelTitleOnline");
    s.runtime.set(
        "/LabelTitleOnline",
        match v.tab {
            OnlineTab::Suggested => "Suggested Servers",
            OnlineTab::Favourites => "Favorite Servers",
            OnlineTab::All => "Servers",
        },
    );
    s.runtime.inner_buttons.insert(NOT_FAVOURITE.into());
    // The grid of the short lists has no height of its own.
    s.root.find_mut("CardsGrid")?.grid = rows;
    for (id, r) in s.fill_rows("CardsGrid", &vec![Some("ClassicServer"); v.rows.len()]).iter().zip(&v.rows) {
        let name = if r.foreign { format!("{} ({})", r.name, tr("other version")) } else { r.name.clone() };
        lay_out_card(s.root.find_mut(id)?);
        s.runtime.set_literal(&format!("{id}/EntryPureServerName"), &name);
        s.runtime.coded.insert(format!("{id}/EntryPureServerName"));
        s.runtime.set_literal(&format!("{id}/EntryPlayersCount"), &r.players.map_or(String::new(), |n| n.to_string()));
        match r.mode {
            Some(m) => s.runtime.set(&format!("{id}/EnumRaceType"), m),
            None => s.runtime.hide(&format!("{id}/EnumRaceType")),
        }
        match r.light {
            Some(Light::Green) => s.runtime.set(&format!("{id}/EnumLevel"), "LvlGreen"),
            Some(Light::Yellow) => s.runtime.set(&format!("{id}/EnumLevel"), "LvlYellow"),
            Some(Light::Red) => s.runtime.set(&format!("{id}/EnumLevel"), "LvlRed"),
            None => s.runtime.hide(&format!("{id}/EnumLevel")),
        }
        if r.locked {
            s.runtime.set(&format!("{id}/EnumIsPrivate"), "StatePrivate");
        }
        for part in ["EntryLadderServerLimitMax", "LabelLadderMin-Max", "EntryLadderServerLimitMin", "QuadIconLadderPoints", "ButtonBannerEnv"] {
            s.runtime.hide(&format!("{id}/{part}"));
        }
        if v.tab != OnlineTab::Favourites {
            s.runtime.hide(&format!("{id}/{NOT_FAVOURITE}"));
        }
        if r.foreign {
            s.runtime.disabled.insert(id.clone());
        }
    }
    if v.page.1 > 1 {
        pager(&mut s, v.page);
    } else {
        s.hide(&["PagerCardsGrid"]);
    }
    let line = set.frame("FrameDialogJoin")?.find("EntryServerName")?.clone();
    let z = s.root.find("CardsGrid")?.pos[2];
    let (c, half) = s.root.find("QuadBgCardList").and_then(scene::geometry)?;
    let window = if all { "FrameServersAll" } else { "FrameServersSimple" };
    for (n, note) in v.notes.iter().enumerate() {
        let mut l = line.clone();
        put(&mut l, Some(c[0] + half[0] - GAP), None, c[1] + half[1] - (n + 1) as f32 * CREATE_PITCH);
        l.shift_z(z - l.pos[2]);
        l.id = Some(format!("EntryOnlineNote{n}"));
        s.root.find_mut(window)?.children.push(l);
        s.runtime.set(&format!("/EntryOnlineNote{n}"), note);
    }
    Some(s)
}

/// Words to search servers for (`FrameAskString`; the text is the one of the original's search window).
pub fn network_search(base: Screen, set: &MenuSet, text: &str) -> Option<Screen> {
    ask_string(Some(base), set, "Search filter:", text)
}

/// Values of the create page, as shown.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreateValues {
    pub name: String,
    /// The game, shown as it is.
    pub game: String,
    /// Which limit the game has, and what it is ("5:00", points).
    pub limit: Limit,
    /// 3D tracks to play instead of the game's own; `None`: there are none in this program.
    pub models: Option<String>,
    pub players: String,
    pub password: String,
    pub port: String,
    /// Whether the game is put on the public list; `None`: there is no list, or the game is one for the own network.
    pub public: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Limit {
    #[default]
    None,
    Time(String),
    Points(String),
}

/// Rows of the create page: label, entry.
const CREATE_ROWS: [(&str, &str); 9] = [
    ("LabelServerName", "EntryServerName"),
    ("LabelGameMode", "EnumGameMode"),
    ("LabelTimeAttackLimit", "EntryTimeAttackLimit"),
    ("LabelRoundPoints", "EntryRoundPoints"),
    ("LabelMaxPlayers", "EntryMaxPlayers"),
    ("LabelPassword", "EntryPassword"),
    ("LabelNetPort", "EntryNetPort"),
    ("LabelNetModels", "EntryNetModels"),
    ("LabelNetPublic", "EntryNetPublic"),
];
/// Two rows of the data's grid (0.03125): with the fields we do not have gone the page has room.
const CREATE_PITCH: f32 = 0.0625;
/// Gap between a label and its value.
const GAP: f32 = 0.02;

/// Moves `it` so that its box is centred at height `y` and starts (`left`) or ends (`right`) at the given x; menu x is
/// mirrored, the left edge is the larger one.
fn put(it: &mut Item, left: Option<f32>, right: Option<f32>, y: f32) {
    let Some((c, half)) = scene::geometry(it) else { return };
    let dx = match (left, right) {
        (Some(x), _) => x - (c[0] + half[0]),
        (None, Some(x)) => x - (c[0] - half[0]),
        (None, None) => 0.0,
    };
    it.translate(dx, y - c[1]);
}

/// Open a game (`FrameNetworkCreate`). Of its fields those with a meaning here stay, moved together; the rows for port
/// and 3D tracks are added as copies of the player count's. The entries are targets, `CardOk` goes on to the track choice.
pub fn network_create(set: &MenuSet, v: &CreateValues) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameNetworkCreate")?;
    nav(&mut s, ("On a local network", "Create a server", "Lan"), "Back");
    s.hide(&["CardLoadSettings", "CardAdvanced"]);
    s.texts(&[("CardOk/EntryStrInt1", "Ok")]);
    let grid = s.root.find_mut("Grid")?;
    for (label, entry) in [("LabelNetPort", "EntryNetPort"), ("LabelNetModels", "EntryNetModels"), ("LabelNetPublic", "EntryNetPublic")] {
        for (of, id) in [("LabelMaxPlayers", label), ("EntryMaxPlayers", entry)] {
            let mut c = grid.find(of)?.clone();
            c.id = Some(id.into());
            grid.children.push(c);
        }
    }
    let unused: &[&str] = match v.limit {
        Limit::None => &["EntryTimeAttackLimit", "EntryRoundPoints"],
        Limit::Time(_) => &["EntryRoundPoints"],
        Limit::Points(_) => &["EntryTimeAttackLimit"],
    };
    let rows: Vec<(&str, &str)> = CREATE_ROWS.into_iter().filter(|(_, e)| !unused.contains(e) && (v.public.is_some() || *e != "EntryNetPublic") && (v.models.is_some() || *e != "EntryNetModels")).collect();
    grid.children.retain(|c| c.id.as_deref().is_some_and(|id| rows.iter().any(|(l, e)| id == *l || id == *e)));
    let (c, half) = scene::geometry(grid.find("EntryServerName")?)?;
    let (left, top) = (c[0] + half[0], c[1]);
    for (n, (label, entry)) in rows.iter().enumerate() {
        let y = top - n as f32 * CREATE_PITCH;
        if let Some(l) = grid.find_mut(label) {
            put(l, None, Some(left + GAP), y);
        }
        if let Some(e) = grid.find_mut(entry) {
            put(e, Some(left), None, y);
        }
    }
    s.runtime.set("/LabelNetPort", "Port :");
    s.runtime.set_literal("/EntryServerName", &v.name);
    s.runtime.set_literal("/EnumGameMode", &v.game);
    match &v.limit {
        Limit::None => {}
        Limit::Time(t) => s.runtime.set_literal("/EntryTimeAttackLimit", t),
        Limit::Points(t) => s.runtime.set_literal("/EntryRoundPoints", t),
    }
    if let Some(m) = &v.models {
        s.runtime.set("/LabelNetModels", "3D tracks:");
        s.runtime.set_literal("/EntryNetModels", m);
    }
    s.runtime.set_literal("/EntryMaxPlayers", &v.players);
    s.runtime.set_literal("/EntryPassword", &v.password);
    s.runtime.set_literal("/EntryNetPort", &v.port);
    if let Some(p) = &v.public {
        s.runtime.set("/LabelNetPublic", "Show publicly:");
        s.runtime.set_literal("/EntryNetPublic", p);
    }
    for (_, e) in rows {
        s.runtime.clickable.insert(format!("/{e}"));
        s.runtime.editable.insert(format!("/{e}"));
    }
    Some(s)
}

/// A track in the window of a server.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JoinTrack {
    pub name: String,
    /// "0:25.00", empty = unknown.
    pub gold: String,
    /// Picture of its environment.
    pub banner: Option<usize>,
}

/// What is known of a game before joining it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct JoinValues {
    /// With format codes, like the comment.
    pub name: String,
    pub comment: String,
    /// The game, shown as it is.
    pub game: String,
    pub limit: Limit,
    pub players: (usize, usize),
    /// Names of page `.1.0` (1-based) of `.1.1`; `None`: not known, the number stands in the head.
    pub names: Option<(Vec<String>, (u32, u32))>,
    /// Whether more than its name is known, from itself or the public list.
    pub said: bool,
    /// `None`: it has not answered this computer.
    pub ping_ms: Option<u32>,
    pub tracks: Vec<JoinTrack>,
    /// All tracks and the page shown; `None`: only the one played now is known.
    pub tracks_total: Option<(usize, (u32, u32))>,
    /// Whether it is one of the favourites; `None`: that is not asked here.
    pub favourite: Option<bool>,
}

/// The two pagers of the window have the ids of any other pager, also of the page under it.
fn join_pager(d: &mut Screen, grid: &str, page: Option<(u32, u32)>) -> Option<()> {
    let own = grid.strip_prefix("Grid")?;
    let p = d.root.find_mut(&format!("PagerGrid{own}"))?;
    let mut part = |id: &str| {
        let own = format!("{id}{own}");
        rename(p, id, &own);
        own
    };
    let back = ["ButtonPrevPage", "ButtonFastPrevPage", "ButtonFirstPage"].map(&mut part);
    let on = ["ButtonNextPage", "ButtonFastNextPage", "ButtonLastPage"].map(&mut part);
    let counter = part("LabelPageCounter");
    let Some((at, of)) = page.filter(|p| p.1 > 1) else {
        d.runtime.hide(&format!("PagerGrid{own}"));
        return Some(());
    };
    d.runtime.set_literal(&format!("/{counter}"), &format!("{at} / {of}"));
    if of < super::PAGER_FAST_FROM {
        back[1..].iter().chain(&on[1..]).for_each(|b| d.runtime.hide(b));
    }
    if at <= 1 {
        d.runtime.disabled.extend(back);
    }
    if at >= of {
        d.runtime.disabled.extend(on);
    }
    Some(())
}

/// A game picked from the list (`FrameDialogJoin`, reference: a picture of the original). The rows about the ladder
/// and the ranks are left out: there is none. Nobody can watch yet, so "Spectator" is there and disabled.
pub fn network_join(base: Screen, set: &MenuSet, v: &JoinValues) -> Option<Screen> {
    let mut d = dialog(set, "FrameDialogJoin")?;
    let tr = |m: &str| set.assets.catalog.tr(m).to_string();
    d.hide(&["FrameLevel", "FrameTeam", "FrameLaps"]);
    d.texts(&[("ButtonJoin/EntryStrInt1", "Join"), ("ButtonSpectator/EntryStrInt1", "Spectator"), ("ButtonCancel/EntryStrInt1", "Cancel")]);
    d.runtime.disabled.insert("ButtonSpectator".into());
    if let Some(kept) = v.favourite {
        let mut b = d.root.find("ButtonCancel")?.clone();
        // Between "Cancel" and the list of the tracks.
        b.translate(-0.394, 0.0);
        b.id = Some(FAVOURITE_BUTTON.into());
        if let Some(t) = b.find_mut("EntryStrInt1") {
            t.set_field("text_max_width", crate::archive::Value::F32(0.335));
        }
        d.root.find_mut("FrameButtons")?.children.push(b);
        for part in ["QuadBg", "ButtonSelection"] {
            d.runtime.widen.insert(format!("{FAVOURITE_BUTTON}>{part}"), -0.044);
        }
        d.runtime.set(&format!("{FAVOURITE_BUTTON}/EntryStrInt1"), if kept { "Remove server from favourite" } else { "Add server to favourite" });
    }
    d.runtime.set_literal("/EntryServerName", &v.name);
    d.runtime.set_literal("/EntryComment", &v.comment);
    if v.comment.is_empty() {
        d.hide(&["FrameComment"]);
    }
    match v.ping_ms {
        Some(ping) => d.runtime.set_literal("/EntryPing", &ping.to_string()),
        None => d.hide(&["FramePing"]),
    }
    if !v.said {
        d.hide(&["FrameMode"]);
    }
    d.runtime.set_literal("/EnumGameMode", &v.game);
    match &v.limit {
        Limit::None => d.hide(&["FrameLimits"]),
        Limit::Time(t) => {
            d.hide(&["FrameRound"]);
            d.runtime.set_literal("/EntryTimeLimit", t);
        }
        Limit::Points(p) => {
            d.hide(&["FrameTimeAttack"]);
            d.runtime.set_literal("/EntryRoundPoints", p);
        }
    }
    if v.said && v.names.is_none() {
        d.runtime.set_literal("/LabelTitlePlayers", &format!("{} {} / {}", tr("Players"), v.players.0, v.players.1));
    } else {
        d.runtime.set("/LabelTitlePlayers", "Players");
    }
    let names = v.names.as_ref().map_or(&[][..], |n| &n.0);
    let mut coded = vec!["/EntryServerName".to_string(), "/EntryComment".into()];
    for (id, name) in d.fill_rows("GridPlayers", &vec![Some("Player"); names.len()]).iter().zip(names) {
        d.runtime.set_literal(&format!("{id}/EntryStrInt1"), name);
        coded.push(format!("{id}/EntryStrInt1"));
        for part in ["EntryStrInt2", "QuadIconRanking"] {
            d.runtime.hide(&format!("{id}/{part}"));
        }
    }
    join_pager(&mut d, "GridPlayers", v.names.as_ref().map(|n| n.1));
    for (id, t) in d.fill_rows("GridChallenges", &vec![Some("Challenge"); v.tracks.len()]).iter().zip(&v.tracks) {
        d.runtime.set_literal(&format!("{id}/EntryName"), &t.name);
        coded.push(format!("{id}/EntryName"));
        d.runtime.set_literal(&format!("{id}/EntryGoldTime"), &t.gold);
        match t.banner {
            Some(b) => {
                d.runtime.images.insert(format!("{id}/ButtonBanner"), b);
            }
            None => d.runtime.hide(&format!("{id}/ButtonBanner")),
        }
        for part in ["QuadIconMedal", "ButtonBannerGrey", "ButtonRemove", "EntryCopperString"] {
            d.runtime.hide(&format!("{id}/{part}"));
        }
    }
    match v.tracks_total {
        Some((n, _)) => d.runtime.set_literal("/EntryNbChallenge", &n.to_string()),
        None => d.hide(&["EntryNbChallenge"]),
    }
    join_pager(&mut d, "GridChallenges", v.tracks_total.map(|t| t.1));
    let mut s = base;
    s.overlay_screen(d);
    s.runtime.coded.extend(coded);
    Some(s)
}

/// What the player's key is for (`FrameAskYesNo`), not in the original: `ButtonYes` copies it, `ButtonNo` leads to pasting
/// that of another computer. The key itself is not shown, so that no picture of the screen has it.
pub fn network_key(mut base: Screen, set: &MenuSet) -> Option<Screen> {
    let mut d = super::ask_yes_no(set, "You only need this to play as the same player on another computer:\ncopy your key there and you keep your name and points on servers.\nGive it to nobody, whoever has it can play as you.")?;
    d.texts(&[("ButtonYes/EntryStrInt1", "Copy key"), ("ButtonNo/EntryStrInt1", "Use another key")]);
    base.overlay_screen(d);
    Some(base)
}

/// Pasting a key (`FrameAskString`), as stars.
pub fn network_other_key(base: Screen, set: &MenuSet, typed: usize, wrong: bool) -> Option<Screen> {
    let message = if wrong { "This is not a complete key. Copy it again." } else { "Paste the key of the other computer (Ctrl+V):" };
    ask_string(Some(base), set, message, &format!("{}_", "*".repeat(typed.min(32))))
}

/// Password of a game (`FrameDialogAskPassword`): the text is shown as stars; `again` after a wrong one.
pub fn network_password(base: Screen, set: &MenuSet, typed: usize, again: bool) -> Option<Screen> {
    let mut d = dialog(set, "FrameDialogAskPassword")?;
    // The page under the dialog has a `LabelTitle` of its own.
    d.retitle("FrameDialogAskPassword", if again { "Wrong password, try again" } else { "Password" });
    d.runtime.set_literal("/EntryPassword", &format!("{}_", "*".repeat(typed)));
    d.texts(&[("ButtonOk/EntryStrInt1", "Ok"), ("ButtonCancel/EntryStrInt1", "Cancel")]);
    let mut s = base;
    s.overlay_screen(d);
    // Not taken over from an overlay.
    s.runtime.editable.insert("/EntryPassword".into());
    Some(s)
}

/// An address typed by hand (`FrameAskString`).
pub fn network_address(base: Screen, set: &MenuSet, text: &str) -> Option<Screen> {
    ask_string(Some(base), set, "Address of the game (address or address:port)", text)
}

/// Until the game has answered (`FrameWaitMessage`, `ButtonAbort`).
pub fn network_connecting(base: Screen, set: &MenuSet) -> Option<Screen> {
    wait_message(Some(base), set, "Connecting to the game...", None, true)
}

/// Values of the lobby.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LobbyValues {
    /// Heads of the page (msgid) and of its right list (msgid).
    pub title: &'static str,
    pub list: &'static str,
    pub server: String,
    /// Label (msgid) and value (shown as it is).
    pub rows: Vec<(&'static str, String)>,
    /// Lines under the rows, shown as they are.
    pub notes: Vec<String>,
    /// Players of this page and of all pages.
    pub players: Vec<String>,
    pub total: usize,
    pub page: (u32, u32),
    /// Text (msgid) and icon of the two cards above "Quit"; `None` hides one.
    pub cards: [Option<(&'static str, &'static str)>; 2],
    /// Added cards above them: id, text (msgid), icon.
    pub more: Vec<(&'static str, &'static str, &'static str)>,
    /// Text (msgid) of the card at the bottom.
    pub back: &'static str,
    /// Rows, notes and lines of the list that can be clicked: `EntryLobby<n>`, `EntryLobbyNote<n>`, `GridPlayers#<n>`.
    pub targets: (Vec<usize>, Vec<usize>, bool),
}

/// The lobby: `FrameNetworkLan` with the game's data in the left window (rows of `FrameDialogJoin`), the players in the
/// right one, and its cards `CardRefresh` and `CardCreate` with other texts. An addition, see the module comment.
pub fn network_lobby(set: &MenuSet, v: &LobbyValues) -> Option<Screen> {
    let mut s = Screen::new(set, "FrameNetworkLan")?;
    own_player_header(&mut s);
    nav(&mut s, (v.title, "", "Lan"), v.back);
    s.runtime.set_literal("CardHeader/EntryStrInt2", &v.server);
    for (id, c) in ["CardRefresh", "CardCreate"].into_iter().zip(v.cards) {
        match c {
            Some((text, icon)) => card(&mut s, id, text, icon),
            None => s.hide(&[id]),
        }
    }
    let y = |s: &Screen, id: &str| s.root.find(id).map_or(0.0, |c| c.pos[1]);
    let pitch = y(&s, "CardRefresh") - y(&s, "CardCreate");
    for (n, (id, text, icon)) in v.more.iter().enumerate() {
        copy_card(&mut s, "CardRefresh", id, (n + 1) as f32 * pitch);
        card(&mut s, id, text, icon);
    }
    s.runtime.set("/LabelTitle", "Server Parameters");
    s.hide(&["EntryCount", "PagerGridServers"]);
    let join = set.frame("FrameDialogJoin")?;
    let (label, entry) = (join.find("LabelServerName")?.clone(), join.find("EntryServerName")?.clone());
    let z = s.root.find("GridServers")?.pos[2];
    let window = s.root.find("FrameServers")?.find("QuadBgCardList").and_then(scene::geometry)?;
    let (left, top) = (window.0[0] + window.1[0] - GAP, window.0[1] + window.1[1] - CREATE_PITCH * 0.5 - GAP);
    // The label column is as wide as the label's box.
    let column = left - 2.0 * scene::geometry(&label)?.1[0];
    let add = |s: &mut Screen, of: &Item, id: String, x: (Option<f32>, Option<f32>), y: f32| {
        let mut c = of.clone();
        put(&mut c, x.0, x.1, y);
        c.shift_z(z - c.pos[2]);
        c.id = Some(id);
        if let Some(p) = s.root.find_mut("FrameServers") {
            p.children.push(c);
        }
    };
    for (n, (text, value)) in v.rows.iter().enumerate() {
        let y = top - n as f32 * CREATE_PITCH;
        add(&mut s, &label, format!("LabelLobby{n}"), (None, Some(column)), y);
        add(&mut s, &entry, format!("EntryLobby{n}"), (Some(column - GAP), None), y);
        s.runtime.set(&format!("/LabelLobby{n}"), text);
        s.runtime.set_literal(&format!("/EntryLobby{n}"), value);
        if v.targets.0.contains(&n) {
            s.runtime.clickable.insert(format!("/EntryLobby{n}"));
        }
    }
    for (n, line) in v.notes.iter().enumerate() {
        let y = top - (v.rows.len() as f32 + 0.5) * CREATE_PITCH - n as f32 * CREATE_PITCH * 0.75;
        add(&mut s, &entry, format!("EntryLobbyNote{n}"), (Some(left), None), y);
        s.runtime.set_literal(&format!("/EntryLobbyNote{n}"), line);
        if v.targets.1.contains(&n) {
            s.runtime.clickable.insert(format!("/EntryLobbyNote{n}"));
        }
    }
    s.runtime.set("/LabelTitleRight", v.list);
    s.runtime.set("/EntryCountRight", &v.total.to_string());
    for (id, name) in s.fill_rows("GridPlayers", &vec![Some("Player"); v.players.len()]).iter().zip(&v.players) {
        s.runtime.set_literal(&format!("{id}/EntryHostName"), name);
        if v.targets.2 {
            s.runtime.clickable.insert(format!("{id}/EntryHostName"));
        }
    }
    if v.page.1 > 1 {
        pager(&mut s, v.page);
    } else {
        s.hide(&["PagerGridPlayers"]);
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_keep_their_placeholders() {
        for (k, v) in texts("de") {
            assert_eq!(k.matches("%1").count(), v.matches("%1").count(), "{k}");
            assert_eq!(k.lines().count(), v.lines().count(), "{k}");
        }
    }

    #[test]
    fn notes_fit_the_window() {
        for (k, v) in texts("de").iter().filter(|(k, _)| k.contains("router") || k.contains("address to give")) {
            assert!(k.lines().chain(v.lines()).all(|l| l.chars().count() <= 60), "{k}");
        }
    }
}
