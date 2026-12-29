// The host's menu shell: the big centred panel (tile grid of plugins, plugin pages, hotkeys, log,
// about) and the slim Horizon bar at the top edge. Pure Dear ImGui: no Direct3D, no game, no
// plugin calls of its own. The host fills a Model every frame and passes Actions to call back.
#pragma once

#include <functional>
#include <string>
#include <vector>

#include "ui_theme.h"

struct ImFont;
struct ImDrawList;
struct ImVec2;

// rpcndr.h (pulled in by shellapi.h / OLE headers) defines "small" as char.
#ifdef small
#undef small
#endif

namespace horizon {
namespace ui {

// The theme in use (Stadium, Exchange or Classic, ui_theme.h) for the running game. Stadium until setTheme is called.
const Tokens& tokens();
int theme();
// Picks the theme (kTheme*) and the game (HORIZON_GAME_* bit, for Exchange's accent). Returns true when the tokens
// changed: the caller then rebuilds fonts (reloadFonts), the style (applyStyle) and HorizonStyle, between frames.
bool setTheme(int theme, unsigned game);

// Seven fonts in a fixed order, the same count in both themes, so a theme switch rebuilds them inside the same
// ImFont objects (plugins keep the pointers from HorizonStyle).
struct Fonts {
    ImFont* body = nullptr;     // Stadium: Barlow 16 px; Exchange: Segoe UI 16 px
    ImFont* bodyBold = nullptr; // Barlow SemiBold / Segoe UI Semibold
    ImFont* title = nullptr;    // Barlow Condensed ExtraBold Italic ~30 px / Segoe UI Bold ~26 px
    ImFont* small = nullptr;    // Barlow Medium / Segoe UI ~13 px
    ImFont* mono = nullptr;     // Consolas ~14 px
    ImFont* label = nullptr;    // labels, tabs, buttons: Barlow Condensed Bold / Segoe UI Semibold
    ImFont* display = nullptr;  // big titles: Barlow Condensed ExtraBold Italic ~44 px / Segoe UI Bold ~30 px
};
// Adds the theme's fonts to the current context's atlas (call once, before the backend builds the atlas).
// scale: 1.0 at 1080p window height (host passes clamp(height/1080, 1, 2)). From scale 1.25 the glyphs get one sample
// per pixel instead of 2 x 2 (atlas at 2.5: 2048 x 4096 instead of 4096 x 8192); below that the atlas is as in 1.0.2.
void loadFonts(float scale);
// Builds the fonts again (a new scale or theme) between two frames. The ImFont objects stay the same (plugins keep
// the pointers from HorizonStyle); the caller drops the backend's font texture so it is made again.
void reloadFonts(float scale);
// Where the fonts come from (the platform layer; call before loadFonts):
// - bundled fonts (ui-core/fonts: the Barlow files and lucide-subset.ttf, asked for by file name) come from the reader
//   if one is set (Horizon: resources of host.dll), else from the font folder / icon font file below;
// - system fonts (segoeui.ttf, seguisb.ttf, segoeuib.ttf, bahnschrift.ttf, consola.ttf) come from the resolver, which
//   returns a full path or "" when the host has none. Default: %WINDIR%\Fonts\ on Windows, nothing elsewhere. A host
//   off Windows can map these names to substitutes (Selawik for Segoe UI, Inconsolata for Consolas).
// A slot whose fonts are all missing falls back to Dear ImGui's own font, so a host without any font still works.
using BundledFontReader = bool (*)(const char* file, const void** data, int* size); // bytes must outlive the atlas
using SystemFontResolver = std::string (*)(const char* file);
void setBundledFontReader(BundledFontReader reader);
void setSystemFontResolver(SystemFontResolver resolver);
// The icon font file (lucide-subset.ttf) when no reader has it (the previews). Call before loadFonts.
void setIconFontFile(const std::string& path);
// Folder with the bundled theme fonts (ui-core\fonts\) when no reader has them (the previews).
void setFontFolder(const std::string& path);
// The product name the menu shows in its logo slab, the title line (without the wordmark texture) and the section label.
// Drawn exactly as given, so pass it in capitals ("HORIZON", "OPENTMF"); the library does not convert. nullptr or ""
// brings back the default "HORIZON". The pointer is copied. Call before the first frame.
void setProductName(const char* name);
const char* productName();
// The product as the host's own name in running text: the footer "<label> <version>" and the first row of About. Written
// as it should read ("Horizon Client", "OpenTMF"); nullptr or "" brings back "Horizon Client". The version comes from
// Model::hostVersion. Call before the first frame.
void setProductLabel(const char* label);
const char* productLabel();
const Fonts& fonts();
float scale();
// Colours, rounding, spacing of the current context's ImGuiStyle from tokens(), scaled.
void applyStyle(float scale);
// The theme as a HorizonStyle (ABI 1.8): tokens, scaled radii, fonts. The host hands it to plugins; the menu draws
// its controls with the same ckui.h shapes from it.
void fillHorizonStyle(HorizonStyle& out);
const HorizonStyle* uiStyle();
// The tokens a theme would have for the running game (the first-start screen draws both).
Tokens previewTokens(int theme);
// General -> Display -> Background (kBackground*, ui_theme.h): the alpha of the tint over the game behind the menu, in
// tokens().menuTint and HorizonStyle.menu_tint. Applies at once.
int background();
void setBackground(int level);

// The blurred game behind the menu is the host's (Horizon: src/host/ui/ui_blur.h, Direct3D 9): it passes the texture
// in Model::blurTex and HorizonStyle.menu_blur.

enum class PluginStatus {
    On,            // loaded and running
    Off,           // switched off by the user (or not enabled in the profile)
    Failed,        // could not be loaded / Init failed (statusText says why)
    Blocked,       // gated: solo-only plugin while online, or Competition Patch run
    NeedsRestart,  // switched, takes effect after a restart (no live toggle)
    WrongGame      // not made for this game
};

// A panel of a plugin (ABI minor 2): a tab on its page, maybe popped out into its own window.
struct PanelView {
    std::string key;
    std::string label;        // tab text: icon (when the font has it) + title
    std::string title;
    unsigned icon = 0;        // codepoint, 0 = none
    bool detached = false;    // in its own window
    bool hud = false;         // a widget (HORIZON_PANEL_HUD): the page header gets a switch for it
    bool onScreen = false;    // the widget is on screen (or minimised to its edge icon)
    bool usable = true;       // its plugin runs, is on and not gated
    bool ownTabs = false;     // HORIZON_PANEL_OWN_TABS: the plugin navigates its pages itself (Stadium: no tab strip)
};

struct PluginView {
    std::string id, name, version, author, description;
    PluginStatus status = PluginStatus::Off;
    std::string statusText;   // short, e.g. "Init returned 3", "solo only: off while online"
    bool enabled = false;     // the switch position
    bool hasMenu = false;     // has a settings page (DrawMenu)
    bool liveToggle = false;  // switching applies now
    bool restartToSwitch = false; // moving the switch only takes effect after a restart
    std::string restartText;  // tooltip of the switch then, e.g. "Needs a restart: this module hooks the game at start."
    bool soloOnly = false;
    std::vector<PanelView> panels; // tabs after "Settings"
    float winX = -1, winY = -1, winW = 0, winH = 0; // remembered rect of its free window (px), winX < 0 = none
    float minW = 480, minH = 320, prefW = 820, prefH = 560; // plugin.json "ui": its own window, logical px at scale 1
};

struct HotkeyView {
    int handle = 0;           // > 0
    std::string ownerId;      // "host" or a plugin id
    std::string ownerName;    // "Horizon", "ESWC Autosave"
    std::string name;         // "Open menu", "Save replay now"
    std::string key;          // "Insert", "" = none
    std::string conflict;     // "" or e.g. "also TM Vibrant Shaders (F5-F8, F12)"
};

struct LogLine {
    int level = 1;            // 0 debug, 1 info, 2 warn, 3 error
    std::string text;         // "21:04:11.120  [eswc-autosave] SAVED ..."
};

// A mod in the game that is not a Horizon plugin (TMVS, TMInterface, CenterSpeed, Twinkie, another
// TMLoader mod, the chained dinput8.dll): shown under "Other mods" for orientation, no control.
// Several modules shown as one entry (modules.json "groups", e.g. Legacy Essentials): one row, one icon, one
// switch; its page has a switch per feature and the members' own pages as tabs. Members are not listed alone.
struct GroupFeatureView {
    std::string pluginId;     // a member module, "" for a host feature
    std::string hostFeature;  // "login-fix"
    std::string label;        // "Autosave"
    bool enabled = false;
    bool usable = true;       // false: cannot be switched now (status, safe mode)
    std::string statusText;
};
struct GroupView {
    std::string id, name, description; // icon: iconFor("group:" + id)
    std::vector<GroupFeatureView> features; // only those that apply to this game
    bool enabled = false;                    // any feature on
};

struct OtherModView {
    std::string name;     // "TM Vibrant Shaders"
    std::string version;  // "1.5.0" or ""
    std::string file;     // "d3d9.dll", "CenterSpeed.dll"
    std::string kind;     // "d3d9 proxy", "TMLoader mod", "dinput8 chain", "loaded DLL"
    std::string keys;     // its own hotkeys if known: "F5-F8, F12 (menu F8)"; "" unknown
    std::string note;     // one short line, e.g. "Keeps its own Direct3D hook."
};

struct Model {
    std::string hostVersion;  // "0.1.0"
    std::string gameName;     // "TrackMania Nations ESWC"
    std::string exeVersion;   // "0.1.7.9 (unofficial 1.80)"
    std::string profileName;  // from profile.json, "" none
    std::string menuKey;      // "Insert"
    std::string logPath;      // full path of this start's log
    bool safeMode = false;
    bool online = false;
    bool runGate = false;     // Competition Patch run in progress
    std::string gameState;    // "Main menu", "Solo race", ...
    std::vector<PluginView> plugins;
    std::vector<GroupView> groups;            // module groups (their members are in plugins too, not listed alone)
    std::vector<HotkeyView> hotkeys;
    const std::vector<LogLine>* log = nullptr; // newest last, at most ~500
    std::vector<std::string> notes;            // e.g. "Changes apply after a restart: Clips"
    std::vector<OtherModView> otherMods;       // "Other mods" section
    bool barEnabled = true;                    // General: the top-edge bar on/off
    int menuHotkey = 0;                        // handle of the menu key in hotkeys (for the key picker)
    std::vector<std::string> menuKeySuggestions; // quick picks for the menu key: "Insert", "F2", "#", "+", "Ctrl+Tab"
    int trackIndex = -1;                       // General: fast track lists (TMNF/TMUF), -1 = not this game, else host.json TrackIndex (next start)
    bool trackIndexBlocked = false;            // Competition Patch loaded: the switch is shown but cannot be used
    int browserSearch = -1;                    // General: search in the game's lists (TMNF/TMUF), -1 = not this game, 0 off, 1 on (now)
    int replaysNewest = 0;                     // General: replay list newest first (1) or by name (0)
    int tracksNewest = 0;                      // General: track list newest first (1) or by name (0)
    int onlineFix = -1;                        // General: online login fix (ESWC, Sunrise, Original), -1 = not this game, 0 off, 1 on (next start)
    // Notifications (toasts, ABI minor 3) and the TM Horizon bridge
    bool dnd = false;                          // do not disturb: toasts only go to the list below
    bool holdToasts = true;                    // keep toasts back while a run is going
    bool bridgeEnabled = true;                 // the connection to TM Horizon on this PC
    std::string bridgeText;                    // "Connected", "Waiting for Allow in TM Horizon", ...
    bool bridgePaired = false;                 // a key is stored (Forget is offered)
    struct Recent {
        std::string owner, title, text;
        unsigned kind = 0;
        bool missed = false;
    };
    std::vector<Recent> recentToasts;          // newest first
    int bridgeState = 0;                       // HORIZON_BRIDGE_*: the "Launcher connected" chip
    // Display (General): menu size in % of the screen and the content scale in %; *Setting 0 = Auto
    int menuSizePct = 85, menuSizeSetting = 0, menuSizeAuto = 85;
    int contentPct = 100, contentSetting = 0, contentAuto = 100;
    // Layout mode ("Edit layout")
    std::string layoutKey;                     // "Ctrl+Insert", "" none
    bool layoutAllowed = true;                 // false on TMNF/TMUF during a race
    std::string layoutWhy;                     // why not, short
    bool forever = false;                      // TMNF/TMUF: say that layout mode is only for the menus
    int widgetOpacity = 65;                    // widget background in % (host.json widgets.opacity)
    int menuOpacity = 94;                      // menu background in % (host.json menu.opacity, 50..100)
    int iconStyle = 0;                         // module icons: 0 Distinct (icon.png), 1 Saturn (icon-alt.png)
    int theme = kThemeStadium;                 // General -> Display: kTheme* (host.json ui.theme)
    int background = kBackgroundMedium;        // General -> Display -> Background: kBackground* (host.json ui.background)
    int menuModeSetting = kMenuByTheme;        // General -> Display -> Menu (host.json ui.menu_mode): kMenu*
    bool menuFullscreen = true;                // what that means now (menuFullscreen(setting, theme))
    bool blur = true;                          // General -> Display -> Blur (host.json ui.blur)
    unsigned long long blurTex = 0;            // the blurred game (ImTextureID), 0: none (plain tint)
    bool welcome = false;                      // the first-start screen instead of the menu
    std::string hostPage;                      // the host's own page before the mods (Actions::drawHostPage), "" none
    // Shared setup (General): one setup for every game install of this Windows user
    bool setupAvailable = false;               // false in the test program (no shared folder)
    bool setupShared = false;                  // the switch (applies after a restart)
    bool setupRestart = false;                 // switched, copied, reset or imported: restart to apply
    std::vector<std::string> setupFiles;       // exported setups (setups\*.json), newest first
};

// One toast on screen (ABI minor 3), see drawToasts.
struct ToastView {
    std::string owner, title, text;
    unsigned kind = 0;   // HORIZON_TOAST_*
    unsigned icon = 0;   // 0 = the kind's icon
    float alpha = 1.0f;  // fade
};
// The toast stack, top right (foreground draw list, no input).
// atBottom: from the bottom edge upwards, so that they do not cover the head of an open menu.
void drawToasts(const std::vector<ToastView>& toasts, bool atBottom = false);

struct Actions {
    std::function<void(const std::string& id, bool enabled)> setPluginEnabled;
    std::function<void(const std::string& id)> drawPluginPage;   // calls the plugin's DrawMenu (inside a child)
    std::function<void()> drawHostPage;                           // Model::hostPage (inside a child)
    std::function<void(int handle)> beginKeyCapture;              // next key combo pressed is for this hotkey
    std::function<bool(int handle, std::string& keyOut)> pollKeyCapture; // true once a key was taken ("" = cancelled)
    std::function<bool(int handle, const std::string& key)> rebindHotkey; // false: not a valid key / taken
    std::function<void()> openLogFolder;
    std::function<void()> openLauncher;                           // bring TM Horizon to the front
    std::function<void()> closeMenu;
    std::function<void(bool on)> setBarEnabled;
    std::function<void(bool on)> setOnlineFix;
    std::function<void(bool on)> setTrackIndex;
    std::function<void(bool on)> setBrowserSearch;
    std::function<void(bool replays, bool newest)> setListOrder;
    std::function<void(const std::string& groupId, bool on)> setGroupEnabled; // every feature of the group
    std::function<void(const std::string& pluginId, const std::string& key)> drawPanelTab; // body or window options
    std::function<void(bool on)> setDnd;
    std::function<void(bool on)> setHoldToasts;
    std::function<void(bool on)> setBridgeEnabled;
    std::function<void()> forgetBridge;
    std::function<void(const std::string& pluginId, float x, float y, float w, float h)> saveWindow; // free window moved/resized
    std::function<void(int pct)> setMenuSize;     // 0 = Auto, else 60/70/80/90
    std::function<void(int pct)> setContentScale; // 0 = Auto, else 80..125
    std::function<void()> toggleLayout;           // "Edit layout" (closes the menu)
    std::function<void(int pct)> setWidgetOpacity; // widget background 20..100 %
    std::function<void(int pct)> setMenuOpacity;   // menu background 50..100 %
    std::function<void(const std::string& pluginId, const std::string& key, bool show)> setWidgetShown; // header switch
    std::function<void(int style)> setIconStyle;  // 0 Distinct (icon.png), 1 Saturn (icon-alt.png)
    std::function<void(int theme)> setTheme;      // kTheme*, applied between frames
    std::function<void(int level)> setBackground; // kBackground*: the tint over the game behind the menu
    std::function<void(int mode)> setMenuMode;    // kMenuFullscreen / kMenuWindow
    std::function<void(bool on)> setBlur;         // the blurred game behind the menu
    std::function<void()> finishWelcome;          // the first-start screen's Start: theme and menu kept, never shown again
    std::function<void()> showWelcome;            // General -> Welcome: the first-start screen again
    std::function<void(bool on)> setSharedSetup;  // General > Shared setup
    std::function<void()> copySetupFromGame;      // this game's own setup becomes the shared one
    std::function<void()> resetSharedSetup;       // the shared setup back to the defaults
    std::function<void()> exportSetup;            // the setup in use into setups\setup-<time>.json
    std::function<void(const std::string& file)> importSetup; // a file from setups\ (name only)
    std::function<void()> openSetupFolder;        // Explorer on ...\Horizon Client\setups
};

// Where the last menu frame was: the window and the room inside a plugin page's card (for ui_metrics).
// pageW/pageH: the room of the container a plugin is being drawn in right now (PageRoom), else the menu page's.
struct MenuMetrics {
    float menuW = 0, menuH = 0, pageW = 0, pageH = 0;
    float headerBottom = 0; // screen y below the menu's header row in the last menu frame (0 = menu not drawn yet)
    int headerFrame = -10;  // ImGui frame of that menu frame (the header only counts while the menu is open)
    // the first-start screen in its last frame (for the tests): x, y, width, height of Start, the room of the cards
    // above it (it scrolls) and the last card
    float start[4] = {}, cards[4] = {}, lastCard[4] = {};
};
const MenuMetrics& menuMetrics();
// ui_metrics' page_w/page_h for one plugin draw call (menu page, pop-out, free window): set from the
// container's content region, restored afterwards. 0 x 0 = a widget that sizes itself (no fixed room).
class PageRoom {
public:
    PageRoom(float w, float h);
    ~PageRoom();
    PageRoom(const PageRoom&) = delete;
    PageRoom& operator=(const PageRoom&) = delete;
private:
    float w0_, h0_;
};

// A module's own window (pop-out, free window): where it opens and how small it may get.
struct WinRect {
    float x, y, w, h;
    float minW, minH; // for SetNextWindowSizeConstraints
};
// The first row such a window opens at: below the top bar and the menu's header, so both stay reachable.
float windowTop(float displayH);
// x/y < 0: not placed yet (centred, a bit above the middle, shifted by index). w/h: the wanted size (saved or
// preferred), minW/minH: the module's minimum, all in pixels. Clamped to the screen below windowTop().
WinRect fitWindow(float x, float y, float w, float h, float minW, float minH, float displayW, float displayH, int index);

// Fitting the menu into small windows (TMUF at 640x480 and the like).
constexpr float kMinUiScale = 0.8f;     // smallest UI scale the fit goes to (body text about 13 px); below it the menu scrolls
constexpr float kFitWidth = 880.0f;     // the menu's room at scale 1 (header, list and page side by side, footer)
constexpr float kFitHeight = 560.0f;
constexpr float kMinPageWidth = 440.0f; // page beside the list at scale 1; narrower: list or page, with a Back button
// The share of the window the menu frame takes: the player's menu size, nearly all of a small window.
float menuShare(int menuSizePct, float displayW, float displayH);
// The UI scale for this window: the player's scale (screen height x text size), made smaller so the menu fits,
// but not below kMinUiScale (or the player's own scale if that is lower). Steps of 0.05.
float fitScale(float userScale, float displayW, float displayH, int menuSizePct);

// Pictures the host made (ImTextureID values): plugin icons by plugin id, other mods by "other:<name>",
// the TM Horizon wordmark (with its width/height) and the round mark. 0 = none (initials / text).
void setIcon(const std::string& key, unsigned long long texture);
unsigned long long iconFor(const std::string& key);
void setLogo(unsigned long long wordmark, float wordmarkAspect, unsigned long long mark);
unsigned long long logoWordmark(float* aspect);
unsigned long long logoMark();
// The host's own mark (drawn into the square at p) with productName() beside it, in place of Horizon's logo and of the
// game's name under it, in every theme; footer: said before the version at the bottom of the menu. nullptr: neither.
using MarkFn = void (*)(ImDrawList* dl, ImVec2 p, float size);
void setBrand(MarkFn mark, const char* footer);
MarkFn brandMark();
const char* brandFooter();
// The host's word for one of the menu's own (tabs, state, footer); without one tr() gives the id back.
void setText(const char* id, const char* text);
const char* tr(const char* id);

// The big menu. Call every frame while it is open; sets *open = false when the user closes it.
void drawMenu(const Model& model, const Actions& actions, bool* open);
// Opens the menu on a plugin's page next time (bar: right-click / "Settings").
void showPluginPage(const std::string& id);
// True while the menu's current page is this plugin's page.
bool pluginPageShown(const std::string& id);
// The next draw of the plugin's page selects this panel tab once ("" = Settings), so a hotkey can
// land on a tab although the tab bar remembers the one the user left open.
void selectPanelTab(const std::string& pluginId, const std::string& key);
// Pages: "general", "hotkeys", "log", "about" (the Horizon section), "plugin:<id>", "other:<file>".
// "mods" opens the first plugin (or general when there is none).
void showPage(const char* page);

// Free plugin windows: a plugin's page (Settings + panels) in its own movable window, no menu frame.
// Opened from the bar (left click). Several can be open; they sit above the dim layer and the bar.
void togglePluginWindow(const std::string& pluginId);
bool pluginWindowOpen(const std::string& pluginId);
bool anyPluginWindowOpen();
// Draws the open windows (call every frame, after drawMenu). Returns true if one was drawn.
bool drawPluginWindows(const Model& model, const Actions& actions);

// The Horizon bar. mouseAtTop: the pointer touches the top edge of the game window. Call every
// frame (also while the menu is closed); it animates in/out on its own. Returns true while any part
// of the bar is visible. *openMenu is set when the user asks for the full menu.
bool drawBar(const Model& model, const Actions& actions, bool mouseAtTop, bool menuOpen, bool* openMenu);
// True while the bar is shown and the pointer is over it (the host keeps the mouse from the game).
bool barHovered();

} // namespace ui
} // namespace horizon
