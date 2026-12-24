// The three looks of the Horizon menu and its widgets, picked by the player (General -> Display -> Theme):
//   Stadium   dark ground, green accent, square corners, slanted buttons and tabs (Trackmania 2020 direction)
//   Exchange  grey cards, the game's colour as accent, rounded corners (the TMX-style website)
//   Classic   the first look (up to 0.3): blue-black, orange accent, rounded, Segoe UI and Bahnschrift
// Exchange and Classic share the layout (a card with the sidebar); Stadium has its own (round tabs, bars).
// Pure data, no Dear ImGui: the unit tests check the selection per theme and per game.
#pragma once

#include <cstdint>

#include "horizon_plugin.h" // HORIZON_GAME_*, HORIZON_THEME_*

namespace horizon {
namespace ui {

// RGBA 0..1.
struct Rgba {
    float r, g, b, a;
};

enum Theme : int { kThemeStadium = 0, kThemeExchange = 1, kThemeClassic = 2, kThemeHost = 3 };

struct Tokens {
    int theme = kThemeStadium;
    // accent family
    Rgba accent{};       // lines, dots, toggles, underlines
    Rgba accent2{};      // accent when hovered
    Rgba accent3{};      // lighter still (plot hover, drop target)
    Rgba accentDeep{};   // filled buttons, chips, the picked segment and tab
    Rgba accentInk{};    // text on accentDeep
    Rgba accentGround{}; // a selected row: the accent at 16 %
    Rgba ok{}, warn{}, bad{};
    // grounds
    Rgba bg{};           // the menu window (its alpha is the player's menu opacity)
    Rgba bg2{};          // opaque raised ground: popups, tooltips, toasts
    Rgba bar{};          // the top-edge bar
    Rgba sidebar{};      // the list on the left
    Rgba card{};         // page cards (may be translucent)
    Rgba surface{};      // the card colour, opaque (plugins, HorizonStyle.surface)
    Rgba surface2{};     // table header, tab strip
    Rgba surface3{};     // hover
    Rgba header{};       // the menu's header bar (alpha 0: none)
    Rgba headerBand{};   // behind big page headings (alpha 0: none)
    Rgba field{}, fieldBorder{}; // text fields, sliders, combos
    Rgba well{};         // sunken boxes (the log)
    Rgba line{};         // hairlines, dividers
    Rgba row{}, rowHover{}, rowSelected{}; // list rows
    Rgba button{}, buttonHover{}, buttonActive{};
    Rgba text{}, text2{}, muted{};
    // in-race widgets (WR Hunter, splits, toasts, the checkpoint box)
    Rgba widgetBg{};     // the box behind a widget
    Rgba widgetGhost{};  // the row of the ghost I race
    Rgba widgetYou{};    // my own row
    Rgba ahead{}, behind{}; // split colours: faster / slower
    Rgba menuTint{};     // over the (blurred) game behind the menu
    // shape, logical px at scale 1
    float radiusSm = 0, radius = 0, radiusLg = 0, radiusPill = 0, radiusWidget = 0;
    float skew = 0.0f;       // slant of buttons, segments and the active tab: x shift per px of height (0 = upright)
    bool upperLabels = false; // section labels, tabs and buttons in capitals
};

// The host's own look (kThemeHost) as data, set before the first frame: Exchange's shapes with these colours and
// fonts. Plugins see it as Exchange, so an older one needs not know it. Without a name there is no such theme.
struct HostTheme {
    const char* name = nullptr; // static texts
    Tokens tokens;
    const char* font = nullptr; // bundled font files (setBundledFontReader)
    const char* fontBold = nullptr;
};
inline HostTheme& hostTheme() {
    static HostTheme t;
    return t;
}

inline Rgba hexRgba(std::uint32_t v, float a = 1.0f) {
    return Rgba{static_cast<float>((v >> 16) & 255u) / 255.0f, static_cast<float>((v >> 8) & 255u) / 255.0f,
                static_cast<float>(v & 255u) / 255.0f, a};
}
inline Rgba withAlpha(Rgba c, float a) {
    c.a = a;
    return c;
}
inline Rgba mixRgba(const Rgba& a, const Rgba& b, float t) {
    return Rgba{a.r + (b.r - a.r) * t, a.g + (b.g - a.g) * t, a.b + (b.b - a.b) * t, a.a + (b.a - a.a) * t};
}

// Exchange: each game has its own colour, as on the website. bright for lines, dots and toggles, deep for filled
// buttons with white text. An unknown game gets the TMNF colours.
struct GameAccent {
    Rgba bright, deep;
};
inline GameAccent exchangeAccent(std::uint32_t game) {
    switch (game) {
    case HORIZON_GAME_TMUF: return {hexRgba(0x3987e5), hexRgba(0x1d5f96)};
    case HORIZON_GAME_ESWC: return {hexRgba(0xc98500), hexRgba(0x8a5c00)};
    case HORIZON_GAME_SUNRISE: return {hexRgba(0xd95926), hexRgba(0xa03d16)};
    case HORIZON_GAME_ORIGINAL: return {hexRgba(0x9085e9), hexRgba(0x5d4fc2)};
    case HORIZON_GAME_TMNF:
    default: return {hexRgba(0xd92828), hexRgba(0xaa1c1c)};
    }
}

constexpr float kStadiumSkew = 0.2493f; // tan(14 deg)

// The tokens of a theme for a game (HORIZON_GAME_* bit; only Exchange depends on it). Unknown theme: Stadium.
inline Tokens themeTokens(int theme, std::uint32_t game) {
    Tokens t;
    if (theme == kThemeHost && hostTheme().name) {
        t = hostTheme().tokens;
        t.theme = kThemeHost;
        return t;
    }
    const Rgba white{1.0f, 1.0f, 1.0f, 1.0f};
    t.ok = hexRgba(0x3ddc84);
    t.warn = hexRgba(0xf2c14e);
    t.bad = hexRgba(0xff5d5d);
    if (theme == kThemeClassic) {
        // the tokens of 0.3 (tm-hub-mono packages/shared/src/tokens.ts) and the colours its menu drew by hand
        t.theme = kThemeClassic;
        t.accent = hexRgba(0xff6b1a);
        t.accent2 = hexRgba(0xff8a45);
        t.accent3 = hexRgba(0xffb15e);
        t.accentDeep = t.accent;
        t.accentInk = hexRgba(0x1a0b02);
        t.accentGround = withAlpha(t.accent, 0.16f);
        t.bg = hexRgba(0x0a0c11, 0.97f);
        t.bg2 = hexRgba(0x10131a);
        t.bar = hexRgba(0x10131a, 0.96f);
        t.sidebar = hexRgba(0x10131a);
        t.surface = hexRgba(0x1b1e24);
        t.card = withAlpha(t.surface, 0.55f);
        t.surface2 = mixRgba(t.surface, white, 0.06f);
        t.surface3 = mixRgba(t.surface, white, 0.12f);
        t.header = Rgba{0.0f, 0.0f, 0.0f, 0.0f};
        t.headerBand = Rgba{0.0f, 0.0f, 0.0f, 0.0f};
        t.field = Rgba{1.0f, 1.0f, 1.0f, 0.07f};
        t.fieldBorder = Rgba{1.0f, 1.0f, 1.0f, 0.0f};
        t.well = Rgba{0.035f, 0.043f, 0.059f, 0.9f};
        t.line = Rgba{1.0f, 1.0f, 1.0f, 0.08f};
        t.row = Rgba{0.0f, 0.0f, 0.0f, 0.0f};
        t.rowHover = Rgba{1.0f, 1.0f, 1.0f, 0.06f};
        t.rowSelected = t.accentGround;
        t.button = hexRgba(0x2a2f38);
        t.buttonHover = hexRgba(0x373c47);
        t.buttonActive = hexRgba(0x424854);
        t.text = hexRgba(0xeef0f3);
        t.text2 = hexRgba(0xc3c9d1);
        t.muted = hexRgba(0x8e97a3);
        t.widgetBg = Rgba{6.0f / 255.0f, 8.0f / 255.0f, 12.0f / 255.0f, 150.0f / 255.0f};
        t.widgetGhost = Rgba{0.30f, 0.60f, 1.0f, 0.20f};
        t.widgetYou = withAlpha(t.accent, 0.30f);
        t.ahead = Rgba{0.30f, 0.60f, 1.0f, 1.0f};
        t.behind = t.bad;
        t.menuTint = Rgba{10.0f / 255.0f, 12.0f / 255.0f, 17.0f / 255.0f, 0.62f};
        t.radiusSm = 10.0f;
        t.radius = 14.0f;
        t.radiusLg = 20.0f;
        t.radiusPill = 100.0f; // pills: half their height
        t.radiusWidget = 0.0f;
        t.skew = 0.0f;
        t.upperLabels = false;
        return t;
    }
    if (theme == kThemeExchange) {
        const GameAccent ga = exchangeAccent(game);
        t.theme = kThemeExchange;
        t.accent = ga.bright;
        t.accent2 = mixRgba(ga.bright, white, 0.18f);
        t.accent3 = mixRgba(ga.bright, white, 0.40f);
        t.accentDeep = ga.deep;
        t.accentInk = white;
        t.accentGround = withAlpha(ga.bright, 0.16f);
        t.bg = hexRgba(0x303030, 0.97f);
        t.bg2 = hexRgba(0x3e3e3e);
        t.bar = hexRgba(0x222222, 0.97f);
        t.sidebar = hexRgba(0x3e3e3e);
        t.card = hexRgba(0x3e3e3e);
        t.surface = hexRgba(0x3e3e3e);
        t.surface2 = hexRgba(0x494949);
        t.surface3 = hexRgba(0x525252);
        t.header = hexRgba(0x222222);
        t.headerBand = Rgba{0.0f, 0.0f, 0.0f, 0.0f};
        t.field = hexRgba(0x2a2a2a);
        t.fieldBorder = hexRgba(0x585858);
        t.well = hexRgba(0x2a2a2a);
        t.line = Rgba{1.0f, 1.0f, 1.0f, 0.08f};
        t.row = Rgba{0.0f, 0.0f, 0.0f, 0.0f};
        t.rowHover = hexRgba(0x525252);
        t.rowSelected = t.accentGround;
        t.button = hexRgba(0x4a4a4a);
        t.buttonHover = hexRgba(0x555555);
        t.buttonActive = hexRgba(0x5e5e5e);
        t.text = hexRgba(0xeeeeee);
        t.text2 = hexRgba(0xdddddd);
        t.muted = hexRgba(0xa8aaae);
        t.widgetBg = Rgba{0.0f, 0.0f, 0.0f, 0.66f};
        t.widgetGhost = Rgba{1.0f, 1.0f, 1.0f, 0.12f};
        t.widgetYou = withAlpha(ga.bright, 0.45f);
        t.ahead = hexRgba(0x7ab8ff);
        t.behind = hexRgba(0xff8a7a);
        t.menuTint = Rgba{20.0f / 255.0f, 20.0f / 255.0f, 20.0f / 255.0f, 0.60f};
        t.radiusSm = 6.0f;
        t.radius = 10.0f;
        t.radiusLg = 10.0f;
        t.radiusPill = 15.0f;
        t.radiusWidget = 4.0f;
        t.skew = 0.0f;
        t.upperLabels = false;
        return t;
    }
    t.theme = kThemeStadium;
    t.accent = hexRgba(0x40e894);
    t.accent2 = hexRgba(0x74f0b2);
    t.accent3 = hexRgba(0xa6f6ce);
    t.accentDeep = t.accent;
    t.accentInk = hexRgba(0x06120d);
    t.accentGround = withAlpha(t.accent, 0.16f);
    t.bg = hexRgba(0x081013, 0.97f);
    t.bg2 = hexRgba(0x151d20);
    t.bar = hexRgba(0x081013, 0.96f);
    t.sidebar = Rgba{1.0f, 1.0f, 1.0f, 0.0f}; // no panel: each row is its own bar (row)
    t.card = Rgba{1.0f, 1.0f, 1.0f, 0.055f};
    t.surface = hexRgba(0x151d20);
    t.surface2 = hexRgba(0x1b2427);
    t.surface3 = hexRgba(0x222c2f);
    t.header = Rgba{0.0f, 0.0f, 0.0f, 0.0f};
    t.headerBand = hexRgba(0x0d2148);
    t.field = Rgba{1.0f, 1.0f, 1.0f, 0.07f};
    t.fieldBorder = Rgba{1.0f, 1.0f, 1.0f, 0.0f};
    t.well = Rgba{0.0f, 0.0f, 0.0f, 0.35f};
    t.line = Rgba{1.0f, 1.0f, 1.0f, 0.08f};
    t.row = Rgba{1.0f, 1.0f, 1.0f, 0.055f};
    t.rowHover = Rgba{1.0f, 1.0f, 1.0f, 0.09f};
    t.rowSelected = Rgba{1.0f, 1.0f, 1.0f, 0.14f};
    t.button = Rgba{1.0f, 1.0f, 1.0f, 0.10f};
    t.buttonHover = Rgba{1.0f, 1.0f, 1.0f, 0.16f};
    t.buttonActive = Rgba{1.0f, 1.0f, 1.0f, 0.22f};
    t.text = hexRgba(0xeef6f2);
    t.text2 = hexRgba(0xcfdcd6);
    t.muted = hexRgba(0xa9bdb5);
    // the light see-through look of the page cards over the game (2026-11-27), times the player's widget background
    t.widgetBg = Rgba{21.0f / 255.0f, 29.0f / 255.0f, 32.0f / 255.0f, 0.45f};
    t.widgetGhost = Rgba{57.0f / 255.0f, 135.0f / 255.0f, 229.0f / 255.0f, 0.35f};
    t.widgetYou = Rgba{230.0f / 255.0f, 110.0f / 255.0f, 40.0f / 255.0f, 0.45f};
    t.ahead = hexRgba(0x7ab8ff);
    t.behind = hexRgba(0xff7a6b);
    t.menuTint = Rgba{6.0f / 255.0f, 12.0f / 255.0f, 16.0f / 255.0f, 0.62f};
    t.radiusSm = 0.0f;
    t.radius = 0.0f;
    t.radiusLg = 0.0f;
    t.radiusPill = 0.0f;
    t.radiusWidget = 0.0f;
    t.skew = kStadiumSkew;
    t.upperLabels = true;
    return t;
}

// host.json "ui.theme": 1 Exchange, 2 Classic, 3 the host's own where it has one, anything else Stadium (the default).
inline int themeFromSetting(int v) {
    return v == kThemeExchange || v == kThemeClassic || (v == kThemeHost && hostTheme().name) ? v : kThemeStadium;
}
inline bool exchangeShapes(int theme) { return theme == kThemeExchange || theme == kThemeHost; }
inline const char* themeName(int theme) {
    const int t = themeFromSetting(theme);
    return t == kThemeHost ? hostTheme().name : t == kThemeExchange ? "Exchange" : t == kThemeClassic ? "Classic" : "Stadium";
}
// Exchange and Classic: the menu is a card with the sidebar, rounded (Stadium: round tabs, bars, square).
inline bool cardLayout(int theme) { return themeFromSetting(theme) != kThemeStadium; }

// host.json "ui.background": how dark the tint over the (blurred) game behind the menu is, in every theme and both menu
// modes. 0 Light, 1 Medium (the default), 2 Dark; the tint's alpha (HorizonStyle.menu_tint.a) follows it.
enum Background : int { kBackgroundLight = 0, kBackgroundMedium = 1, kBackgroundDark = 2 };
inline int backgroundFromSetting(int v) { return v == kBackgroundLight || v == kBackgroundDark ? v : kBackgroundMedium; }
inline float backgroundAlpha(int level) {
    const int l = backgroundFromSetting(level);
    return l == kBackgroundLight ? 0.40f : l == kBackgroundDark ? 0.80f : 0.62f;
}

// host.json "ui.menu_mode": 1 fullscreen, 2 a centred window, anything else (0, not set) the theme's own until the
// player picks one: Stadium fullscreen, Exchange and Classic a window.
enum MenuMode : int { kMenuByTheme = 0, kMenuFullscreen = 1, kMenuWindow = 2 };
inline bool menuFullscreen(int setting, int theme) {
    if (setting == kMenuFullscreen) return true;
    if (setting == kMenuWindow) return false;
    return themeFromSetting(theme) == kThemeStadium;
}

// The first-start screen (theme and menu cards) on the first menu open: not once it was done (ui.welcomeDone), and
// not on an install that already has a host.json with display settings (ui.* keys: the player knows the menu).
inline bool welcomeWanted(bool welcomeDone, bool hostJsonExisted, bool anyUiKey) {
    return !welcomeDone && !(hostJsonExisted && anyUiKey);
}
// host.json "ui.welcomeVersion": the first-start screen comes once more when this grows (2: host 0.3.4, new themes for
// everyone, also players who update). Its cards start on the player's current theme and menu, so Start keeps the look.
constexpr int kWelcomeVersion = 2;

// HORIZON_PANEL_ON_MAP (a HUD widget only while a map runs): hidden when the game is not in a race, its end screen or a
// replay, also with the Horizon menu open (2026-11-27: "only when I'm on a map"); layout mode shows it to be placed. The same for a widget kept in its own window, minimised to an
// edge icon or shown above the menu: every draw path asks this. flags: HorizonPanelDef.flags; state: HorizonGameState.
inline bool onMapState(int state) {
    return state == HORIZON_STATE_SOLO_RACE || state == HORIZON_STATE_END_RACE || state == HORIZON_STATE_NET_RACE || state == HORIZON_STATE_REPLAY;
}
inline bool panelHiddenOffMap(uint32_t flags, bool menuOpen, bool layout, int state) {
    (void)menuOpen;
    if (!(flags & HORIZON_PANEL_HUD) || !(flags & HORIZON_PANEL_ON_MAP) || layout) return false;
    // HORIZON_PANEL_IN_RACE: a widget of the player's own run, still in a replay a ghost drives (TMO 2026-12-07:
    // checkpoints and respawns "don't update when the ghost passes them")
    if ((flags & HORIZON_PANEL_IN_RACE) && state == HORIZON_STATE_REPLAY) return true;
    return !onMapState(state);
}
// HORIZON_PANEL_VIDEO (ABI 1.13): "Show in videos" for a player who never set it: the plugin's VIDEO_ON, or on when the
// player had switched "Hide in photos and videos" off before 1.13 (the widget stayed in his captures).
inline bool panelVideoDefault(uint32_t flags, bool shownInCapturesBefore) {
    if (!(flags & HORIZON_PANEL_VIDEO)) return false;
    return (flags & HORIZON_PANEL_VIDEO_ON) != 0 || shownInCapturesBefore;
}
// Whether a panel goes into a video frame / photo (kind HORIZON_VIDEO_*): a HUD panel that can (VIDEO), chosen for that kind,
// on screen as a widget (popped out, kept open, not minimised). Being usable, not suspended and on a map is checked as on screen.
inline bool panelInVideo(uint32_t flags, uint32_t kind, bool inVideo, bool inPhoto, bool widget, bool minimized) {
    if (!(flags & HORIZON_PANEL_HUD) || !(flags & HORIZON_PANEL_VIDEO) || !widget || minimized) return false;
    if (kind == HORIZON_VIDEO_EXPORT) return inVideo;
    if (kind == HORIZON_VIDEO_PHOTO) return inPhoto;
    return false;
}
inline bool welcomeWantedVersion(int seenVersion) { return seenVersion < kWelcomeVersion; }

} // namespace ui
} // namespace horizon
