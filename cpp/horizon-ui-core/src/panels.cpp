// Panels (ABI minor 2): pieces of a plugin's UI that the host places. Each panel is a tab on its
// plugin's page in the menu and can be popped out into its own window, which can stay on screen with
// the menu closed (a widget). The host owns the windows and their options and saves them per plugin id +
// panel key in host.json ("panel.<plugin>.<key>"). Same model as TM Vibrant Shaders' detached menu pages.
//
// Widgets (HUD panels and every window kept on screen) get a fixed slot at a screen edge the first time,
// snap to the screen edges and to each other when moved, and have a layout mode (panelsDrawLayout): a frame
// per widget to move, resize, minimise to an edge icon and hide.
//
// The host side (who owns a panel, settings, game state, log, the guarded call into the plugin) comes through
// PanelHost (panels.h); a missing hook does the harmless thing (no settings, state "unknown", draw called directly).
// MSVC: sscanf/fopen/getenv are fine here (no _s variants: the library builds with gcc and clang too)
#if defined(_MSC_VER) && !defined(_CRT_SECURE_NO_WARNINGS)
#define _CRT_SECURE_NO_WARNINGS
#endif
#include "horizon_ui/panels.h"

#include <cmath>
#include <cstdarg>
#include <cstddef>
#include <cstdio>
#include <cstring>
#include <memory>
#include <string>
#include <vector>

#include "horizon_ui/anchor.h"
#include "horizon_ui/ui_theme.h" // panelHiddenOffMap
#include "horizon_ui/ui_common.h" // themed buttons
#include "imgui.h"
#include "imgui_internal.h" // MovingWindow: snapping while a window is dragged
#include "horizon_imgui.h"  // HZ_ICON_* (after imgui.h)

namespace horizon {
namespace ui {
namespace {

PanelHost g_host;

PanelOwnerState ownerState(const PanelOwner* o) { return g_host.ownerState ? g_host.ownerState(o) : PanelOwnerState{true, true, false}; }
const HorizonStyle* hostStyle() { return g_host.style ? g_host.style() : nullptr; }
bool layoutModeOn() { return g_host.layoutMode && g_host.layoutMode(); }
std::string hostSetting(const std::string& k, const std::string& fb) { return g_host.getString ? g_host.getString(k, fb) : fb; }
int hostSettingInt(const std::string& k, int fb) { return g_host.getInt ? g_host.getInt(k, fb) : fb; }
void hostSetSetting(const std::string& k, const std::string& v) {
    if (g_host.setString) g_host.setString(k, v);
}
void hostSetSettingInt(const std::string& k, int v) {
    if (g_host.setInt) g_host.setInt(k, v);
}
#if defined(__GNUC__) || defined(__clang__)
__attribute__((format(printf, 3, 4)))
#endif
void logLine(int level, const char* owner, const char* fmt, ...) {
    if (!g_host.log) return;
    char buf[1024];
    va_list ap;
    va_start(ap, fmt);
    std::vsnprintf(buf, sizeof(buf), fmt, ap);
    va_end(ap);
    g_host.log(level, owner, buf);
}
#define HLOG(...) logLine(HORIZON_LOG_INFO, "host", __VA_ARGS__)

struct HostPanel {
    PanelOwner* plugin = nullptr;
    std::string ownerId, ownerName;         // PanelHost::ownerInfo, read at register
    float minW = 480, minH = 320, prefW = 820, prefH = 560;
    std::string key, title;
    uint32_t icon = 0, flags = 0;
    HorizonPanelDrawFn draw = nullptr;
    void* user = nullptr;
    float dx = 0, dy = 0, dw = 0, dh = 0; // default rect, fractions of the screen
    // layout, saved
    bool detached = false;
    bool keepOpen = false;
    bool locked = false;
    bool clickThrough = false;
    bool hideInCapture = true;
    // HORIZON_PANEL_VIDEO (ABI 1.13): drawn into a video's frames / into photos (HorizonHost_DrawVideoWidgets). For such a
    // panel hideInCapture follows inVideo: shown in videos = left on screen while a capture reads the screen.
    bool inVideo = false, inPhoto = false;
    float videoW = 0, videoH = 0;   // its window's size in the last video frame (per session)
    int opacity = 100;              // percent, 30..100
    int bg = -1;                    // this widget's own background (0..100 like General's slider); -1: the global one
    int defaultBg = -1;             // HorizonPanelDef.default_bg: bg for players who never set it (-1: none)
    int offMapLogged = 0;           // HORIZON_PANEL_ON_MAP: last logged state (0 none, 1 hidden, 2 shown)
    float x = -1, y = -1, w = 0, h = 0; // pixels; x < 0 = not placed yet
    bool minimized = false;         // shown as a small icon at the nearest screen edge
    float scale = 1.0f;             // widgets that fit their content: resized = scaled (0.5..2.5)
    // The place as a share of the screen from the nearest edge (common/setup.h), saved with x/y: the widget
    // keeps its edge at any window size and in every game of the shared setup. x/y are where it is now.
    Anchor anchor;
    // per session
    bool placeNext = true;          // apply x/y/w/h when the window is drawn next
    int slotFrames = 0;             // > 0: being put into its slot (the size is known after a frame or two)
    int anchorFrames = 0;           // > 0: placed from its anchor (again once its size is known)
    float placedW = 0, placedH = 0; // the size it was placed from its anchor with
    bool overMenu = false;          // popped out while the menu is open: stays above it until the menu closes
    bool userDrag = false;          // the player holds the mouse on it (menu open): moves and sizes are saved
    float lastW = 0, lastH = 0;     // size drawn last frame
    bool shown = false, shownLast = false;
    // panelsSetHudRects: a widget at its default place moves off the game's own display. x/y and the anchor stay its
    // default place (that is what is saved); asideX/asideY are where it is drawn meanwhile.
    bool autoPlaced = false;        // put into its slot, not moved by the player since (saved as ".auto")
    bool aside = false;
    float asideX = 0, asideY = 0, asideW = 0, asideH = 0;
    bool asideApply = false;        // give its window the changed place
    bool asideFresh = true;         // just placed: moves aside at once, later only after a moment
    float blockedFor = 0, freeFor = 0; // seconds
};

std::vector<std::unique_ptr<HostPanel>> g_panels;
ImVec2 g_screen(0, 0);
std::vector<HudRect> g_hudRects;
bool g_hudRectsUsed = false; // the host reports them (panelsSetHudRects)

// suspend_widgets (ABI minor 5): widgets another plugin hides for a while. Per start only, never saved.
struct Suspension {
    PanelOwner* by = nullptr;
    std::string byId, byName;
    std::string pluginId, prefix;
};
std::vector<Suspension> g_suspensions;

float uiScale() {
    const HorizonStyle* st = hostStyle();
    return st && st->scale > 0.0f ? st->scale : 1.0f;
}

std::string settingKey(const HostPanel& q) { return "panel." + q.ownerId + "." + q.key; }

// The anchor from where the widget is now (the player or its slot put it there).
void reanchor(HostPanel& q) {
    const float w = q.lastW > 0.0f ? q.lastW : q.w, h = q.lastH > 0.0f ? q.lastH : q.h;
    if (q.x < 0.0f) q.anchor = Anchor{};
    else if (g_screen.x > 0.0f && g_screen.y > 0.0f && w > 0.0f) q.anchor = anchorOf(q.x, q.y, w, h, g_screen.x, g_screen.y);
}

void save(HostPanel& q) {
    // an entry from before 0.3.1 (pixels only) gets its anchor the first time it is saved
    if (q.x < 0.0f || !q.anchor.valid) reanchor(q);
    char buf[240];
    int n = snprintf(buf, sizeof(buf), "%d,%d,%d,%d,%d,%d,%.0f,%.0f,%.0f,%.0f,%d,%.2f", q.detached ? 1 : 0, q.keepOpen ? 1 : 0, q.locked ? 1 : 0,
                     q.clickThrough ? 1 : 0, q.hideInCapture ? 1 : 0, q.opacity, q.x, q.y, q.w, q.h, q.minimized ? 1 : 0, q.scale);
    if (q.anchor.valid && n > 0 && n < static_cast<int>(sizeof(buf)))
        snprintf(buf + n, sizeof(buf) - static_cast<size_t>(n), ",%d,%d,%.5f,%.5f", static_cast<int>(q.anchor.ax * 2.0f + 0.5f),
                 static_cast<int>(q.anchor.ay * 2.0f + 0.5f), q.anchor.ox, q.anchor.oy);
    hostSetSetting(settingKey(q), buf);
    hostSetSettingInt(settingKey(q) + ".bg", q.bg);
    if (q.flags & HORIZON_PANEL_VIDEO) {
        hostSetSettingInt(settingKey(q) + ".video", q.inVideo ? 1 : 0);
        hostSetSettingInt(settingKey(q) + ".photo", q.inPhoto ? 1 : 0);
    }
    if (g_hudRectsUsed) hostSetSettingInt(settingKey(q) + ".auto", q.autoPlaced ? 1 : 0);
}

// HORIZON_PANEL_VIDEO: the player's choices, else the plugin's default (VIDEO_ON). A player who had switched "Hide in photos
// and videos" off before 1.13 (hideInCapture false) keeps the widget in videos.
void loadVideo(HostPanel& q, bool savedEntry) {
    if (!(q.flags & HORIZON_PANEL_VIDEO)) return;
    const int v = hostSettingInt(settingKey(q) + ".video", -1), ph = hostSettingInt(settingKey(q) + ".photo", -1);
    q.inVideo = v >= 0 ? v != 0 : ui::panelVideoDefault(q.flags, savedEntry && !q.hideInCapture);
    q.inPhoto = ph > 0;
    q.hideInCapture = !q.inVideo;
}

// A widget split into several: a new part without a saved place gets the old widget's entry (shown or not, size,
// opacity, background), stacked under the parts before it (splitEntry). WR Hunter's "run" (0.4.x test
// builds) became Checkpoints, Respawns and No respawns.
void migrateSplit(const HostPanel& q) {
    struct Split {
        const char* plugin;
        const char* from;
        const char* to;
        int index, parts;
    };
    static const Split kSplits[] = {{"wr-hunter", "run", "run-cp", 0, 3}, {"wr-hunter", "run", "run-respawns", 1, 3}, {"wr-hunter", "run", "run-clean", 2, 3}};
    for (const Split& m : kSplits) {
        if (q.ownerId != m.plugin || q.key != m.to) continue;
        const std::string old = hostSetting("panel." + q.ownerId + "." + m.from, "");
        const std::string entry = splitEntry(old, m.index, m.parts);
        if (entry.empty()) return;
        hostSetSetting(settingKey(q), entry);
        const int bg = hostSettingInt("panel." + q.ownerId + "." + m.from + ".bg", -2);
        if (bg != -2) hostSetSettingInt(settingKey(q) + ".bg", bg);
        HLOG("panels: %s.%s takes the place of %s (part %d of %d)", q.ownerId.c_str(), m.to, m.from, m.index + 1, m.parts);
        return;
    }
}

bool load(HostPanel& q) {
    if (hostSetting(settingKey(q), "").empty()) migrateSplit(q);
    const std::string v = hostSetting(settingKey(q), "");
    int d = 0, k = 0, l = 0, c = 0, hc = 1, o = 100, mn = 0, ax = -1, ay = -1;
    float x = -1, y = -1, w = 0, h = 0, sc = 1.0f, ox = 0, oy = 0;
    const int got = v.empty() ? 0
                              : std::sscanf(v.c_str(), "%d,%d,%d,%d,%d,%d,%f,%f,%f,%f,%d,%f,%d,%d,%f,%f", &d, &k, &l, &c, &hc, &o, &x, &y, &w, &h,
                                         &mn, &sc, &ax, &ay, &ox, &oy);
    if (got < 6) return false;
    q.anchor = Anchor{};
    if (got >= 16 && ax >= 0 && ax <= 2 && ay >= 0 && ay <= 2 && ox > -1.0f && ox < 1.0f && oy > -1.0f && oy < 1.0f && x >= 0.0f) {
        q.anchor.ax = static_cast<float>(ax) * 0.5f;
        q.anchor.ay = static_cast<float>(ay) * 0.5f;
        q.anchor.ox = ox;
        q.anchor.oy = oy;
        q.anchor.valid = true;
    }
    q.detached = d != 0;
    q.keepOpen = k != 0;
    q.locked = l != 0;
    q.clickThrough = c != 0;
    q.hideInCapture = hc != 0;
    q.opacity = o < 30 ? 30 : o > 100 ? 100 : o;
    q.x = x;
    q.y = y;
    q.w = w;
    q.h = h;
    q.minimized = mn != 0;
    q.scale = sc < 0.5f ? 0.5f : sc > 2.5f ? 2.5f : sc;
    const int bg = hostSettingInt(settingKey(q) + ".bg", -2); // -2: never saved, the plugin's default
    q.bg = bg == -2 ? q.defaultBg : bg < 0 ? -1 : bg > 100 ? 100 : bg;
    q.autoPlaced = hostSettingInt(settingKey(q) + ".auto", 0) == 1; // an entry without it counts as moved by the player
    return true;
}

HostPanel* find(const PanelOwner* p, const std::string& key) {
    for (auto& q : g_panels)
        if (q->plugin == p && q->key == key) return q.get();
    return nullptr;
}
HostPanel* findById(const std::string& pluginId, const std::string& key) {
    for (auto& q : g_panels)
        if (q->ownerId == pluginId && q->key == key) return q.get();
    return nullptr;
}

bool validKey(const char* k) {
    if (!k || !*k || strlen(k) > 40) return false;
    for (const char* c = k; *c; c++)
        if (!((*c >= 'a' && *c <= 'z') || (*c >= '0' && *c <= '9') || *c == '-')) return false;
    return true;
}

// The host's guarded call (Horizon: SEH + ImGui stack repair); without one the draw function is called directly.
bool sehDraw(const HostPanel& q) {
    if (g_host.callDraw) return g_host.callDraw(q.plugin, q.draw, q.user);
    q.draw(q.user);
    return true;
}
void crashed(HostPanel& q, const char* where) {
    if (g_host.crashed) g_host.crashed(q.plugin, where);
}

bool usable(const HostPanel& q) {
    const PanelOwnerState s = ownerState(q.plugin);
    return s.running && s.enabled && !s.gated;
}
// The plugin that hides this widget right now (suspend_widgets), nullptr none. A request counts only while
// its plugin runs and is on: switched off or crashed, the widgets are back at once.
const Suspension* suspendedBy(const HostPanel& q) {
    for (const Suspension& s : g_suspensions) {
        if (s.pluginId != q.ownerId || q.key.compare(0, s.prefix.size(), s.prefix) != 0) continue;
        const PanelOwnerState st = ownerState(s.by);
        if (st.running && st.enabled) return &s;
    }
    return nullptr;
}
bool suspended(const HostPanel& q) { return !g_suspensions.empty() && suspendedBy(q) != nullptr; }
bool bare(const HostPanel& q) { return (q.flags & HORIZON_PANEL_HUD) && (q.flags & HORIZON_PANEL_NO_BACKGROUND); }
bool autoSized(const HostPanel& q) { return q.w <= 0.0f && q.dw <= 0.0f; }
bool isWidget(const HostPanel& q) { return q.detached && q.keepOpen; }   // on screen with the menu closed
bool capturing() { return g_host.hostFlags && (g_host.hostFlags() & HORIZON_HOST_FLAG_CAPTURE) != 0; }
// HORIZON_PANEL_ON_MAP: a map runs (race, its end screen, a replay); menus, the editor and loading do not count.
// Logged once per change for each such widget ("tmx-top hidden: not on a map").
bool offMap(HostPanel& q, bool menuOpen, bool layout, bool log = false) {
    if (!(q.flags & HORIZON_PANEL_ON_MAP)) return false;
    const int state = g_host.gameState ? g_host.gameState() : static_cast<int>(HORIZON_STATE_UNKNOWN);
    const bool hidden = ui::panelHiddenOffMap(q.flags, menuOpen, layout, state);
    if (!log) return hidden;
    const int was = q.offMapLogged;
    q.offMapLogged = hidden ? 1 : 2;
    if (was != q.offMapLogged)
        logLine(HORIZON_LOG_INFO, q.ownerId.c_str(), "%s %s (game state %d, menu %s%s)", q.key.c_str(), hidden ? "hidden: not on a map" : "shown",
                state, menuOpen ? "open" : "closed", layout ? ", layout mode" : "");
    return hidden;
}
int widgetOpacity() {
    const int v = hostSettingInt("widgets.opacity", 65);
    return v < 20 ? 20 : v > 100 ? 100 : v;
}

void drawBody(HostPanel& q, bool scaled) {
    q.shown = true;
    ImGui::PushID(q.key.c_str());
    // a widget that fits its content is resized by scaling it: the plugin reads style()->scale while drawing
    HorizonStyle* st = const_cast<HorizonStyle*>(hostStyle());
    const float before = st ? st->scale : 1.0f;
    if (scaled && q.scale != 1.0f) {
        if (st) st->scale = before * q.scale;
        ImGui::SetWindowFontScale(q.scale);
    }
    bool ok;
    {
        // ui_metrics: the room of this window or tab; 0 x 0 for a widget that fits its content
        const ImVec2 room = scaled ? ImVec2(0.0f, 0.0f) : ImGui::GetContentRegionAvail();
        const ui::PageRoom r(room.x, room.y);
        ok = sehDraw(q);
    }
    if (scaled && q.scale != 1.0f) {
        if (st) st->scale = before;
        ImGui::SetWindowFontScale(1.0f);
    }
    if (!ok) crashed(q, "a panel");
    ImGui::PopID();
}

// The window options, in the menu tab of a detached panel and in the window's right-click menu.
void drawOptions(HostPanel& q) {
    bool dirty = false;
    dirty |= ImGui::Checkbox("Keep open", &q.keepOpen);
    if (ImGui::IsItemHovered()) ImGui::SetTooltip("Stays on screen with the menu closed.");
    dirty |= ImGui::Checkbox("Lock layout", &q.locked);
    if (ImGui::IsItemHovered()) ImGui::SetTooltip("No moving or resizing.");
    dirty |= ImGui::Checkbox("Click-through", &q.clickThrough);
    if (ImGui::IsItemHovered()) ImGui::SetTooltip("Clicks reach the game while the menu is closed.");
    if (q.flags & HORIZON_PANEL_VIDEO) {
        // drawn into the video's frames and photos themselves (TMVS), not read from the screen
        if (ImGui::Checkbox("Show in videos", &q.inVideo)) {
            q.hideInCapture = !q.inVideo;
            dirty = true;
        }
        if (ImGui::IsItemHovered()) ImGui::SetTooltip("Drawn into exported videos.");
        dirty |= ImGui::Checkbox("Show in photos", &q.inPhoto);
        if (ImGui::IsItemHovered()) ImGui::SetTooltip("Drawn into photos.");
    } else {
        dirty |= ImGui::Checkbox("Hide in photos and videos", &q.hideInCapture);
    }
    ImGui::SetNextItemWidth(220.0f * ImGui::GetFontSize() / 16.0f);
    dirty |= ImGui::SliderInt("Opacity", &q.opacity, 30, 100, "%d%%");
    if (q.flags & HORIZON_PANEL_HUD) {
        // the widget's own background instead of General's slider (e.g. a lighter Records strip)
        bool own = q.bg >= 0;
        if (ImGui::Checkbox("Own background", &own)) {
            q.bg = own ? widgetOpacity() : -1;
            dirty = true;
        }
        if (ImGui::IsItemHovered()) ImGui::SetTooltip("Off: the widget background from General.");
        if (own) {
            ImGui::SetNextItemWidth(220.0f * ImGui::GetFontSize() / 16.0f);
            dirty |= ImGui::SliderInt("Background", &q.bg, 0, 100, "%d%%");
        }
    }
    if (dirty) save(q);
}

void attach(HostPanel& q) {
    q.detached = false;
    save(q);
}

void detach(HostPanel& q) {
    q.detached = true;
    q.placeNext = true;
    save(q);
}

// Shows a hidden widget again (layout mode bar): in its own window, kept open, full size.
void showWidget(HostPanel& q) {
    q.detached = true;
    q.keepOpen = true;
    q.minimized = false;
    q.placeNext = true;
    save(q);
}

std::string iconUtf8(uint32_t cp, bool space = true) {
    std::string s;
    if (!cp || !ImGui::GetFont() || !ImGui::GetFont()->FindGlyphNoFallback(static_cast<ImWchar>(cp))) return s;
    if (cp < 0x80) s += static_cast<char>(cp);
    else if (cp < 0x800) {
        s += static_cast<char>(0xC0 | (cp >> 6));
        s += static_cast<char>(0x80 | (cp & 0x3F));
    } else {
        s += static_cast<char>(0xE0 | (cp >> 12));
        s += static_cast<char>(0x80 | ((cp >> 6) & 0x3F));
        s += static_cast<char>(0x80 | (cp & 0x3F));
    }
    return space ? s + " " : s;
}

// ---- slots and snapping ------------------------------------------------------------------------------

float margin() { return 16.0f * uiScale(); }
float gap() { return 8.0f * uiScale(); }

// 0 / 0.5 / 1 per axis (left, centre, right; top, middle, bottom) from the plugin's default place.
ImVec2 slotOf(const HostPanel& q) {
    const float x = q.dx > 0.0f ? q.dx : 0.05f, y = q.dy > 0.0f ? q.dy : 0.15f;
    return ImVec2(x < 0.34f ? 0.0f : x > 0.6f ? 1.0f : 0.5f, y < 0.34f ? 0.0f : y > 0.6f ? 1.0f : 0.5f);
}

struct Rect {
    float x, y, w, h;
    bool overlaps(const Rect& o, float pad) const {
        return x < o.x + o.w + pad && o.x < x + w + pad && y < o.y + o.h + pad && o.y < y + h + pad;
    }
};

// Where a widget is drawn: its place, or beside the game's own display.
ImVec2 placeNow(const HostPanel& q) { return q.aside ? ImVec2(q.asideX, q.asideY) : ImVec2(q.x, q.y); }
// The player moved it: from now on it stays there.
void movedByPlayer(HostPanel& q) { q.autoPlaced = q.aside = false; }

// Widgets on screen now (placed, drawn last frame, not minimised), except self.
std::vector<Rect> otherWidgets(const HostPanel* self) {
    std::vector<Rect> out;
    for (auto& up : g_panels) {
        const HostPanel& o = *up;
        if (&o == self || !isWidget(o) || o.minimized || !usable(o) || suspended(o) || o.x < 0.0f || !o.shownLast || o.lastW <= 0.0f) continue;
        if (o.slotFrames > 0) continue;
        const ImVec2 p = placeNow(o);
        out.push_back(Rect{p.x, p.y, o.lastW, o.lastH});
    }
    return out;
}

// The place of a widget in its slot with this size: at the edge, below/above the widgets already there.
ImVec2 slotPlace(const HostPanel& q, float w, float h) {
    const ImVec2 a = slotOf(q);
    const float m = margin(), W = g_screen.x, H = g_screen.y;
    Rect r{a.x == 0.0f ? m : a.x == 1.0f ? W - m - w : std::floor((W - w) * 0.5f),
           a.y == 0.0f ? m : a.y == 1.0f ? H - m - h : std::floor((H - h) * 0.5f), w, h};
    const std::vector<Rect> others = otherWidgets(&q);
    for (int tries = 0; tries < 12; tries++) {
        const Rect* hit = nullptr;
        for (const Rect& o : others)
            if (r.overlaps(o, 0.0f)) hit = &o;
        if (!hit) break;
        if (a.y == 1.0f) r.y = hit->y - gap() - h; // bottom slots grow upwards
        else r.y = hit->y + hit->h + gap();         // top and middle slots grow downwards
    }
    r.x = std::fmax(0.0f, std::fmin(r.x, W - w));
    r.y = std::fmax(0.0f, std::fmin(r.y, H - h));
    return ImVec2(r.x, r.y);
}

// Widgets at their default place that lie over the game's own display (g_hudRects): aside, and back again.
void avoidHud(float dt) {
    const float s = uiScale(), g = gap();
    const float backAfter = g_hudRects.empty() ? 5.0f : 1.0f; // none at all: perhaps only a pause
    for (auto& up : g_panels) {
        HostPanel& q = *up;
        if (!(q.flags & HORIZON_PANEL_HUD) || !q.autoPlaced || !isWidget(q) || q.minimized || !usable(q) || suspended(q)) continue;
        if (q.placeNext || q.slotFrames > 0 || q.anchorFrames > 0 || q.userDrag || !q.shownLast || q.x < 0.0f || q.lastW <= 0.0f) continue;
        std::vector<HudRect> others;
        for (const Rect& o : otherWidgets(&q)) others.push_back(HudRect{o.x, o.y, o.w, o.h});
        const HudRect home{q.x, q.y, q.lastW, q.lastH};
        if (q.aside && (std::fabs(q.asideW - q.lastW) > 0.5f || std::fabs(q.asideH - q.lastH) > 0.5f)) {
            // its content grew or shrank: the edge it is near stays
            placeAt(anchorOf(q.asideX, q.asideY, q.asideW, q.asideH, g_screen.x, g_screen.y), q.lastW, q.lastH, g_screen.x, g_screen.y, q.asideX,
                    q.asideY);
            q.asideW = q.lastW;
            q.asideH = q.lastH;
            q.asideApply = true;
        }
        const ImVec2 p = placeNow(q);
        // aside: more than 2 px of overlap for 0.3 s; home: only once it has the full gap for a second. An area that
        // changes a little or flickers moves nothing.
        const bool blocked = hudOverlapAny(HudRect{p.x, p.y, q.lastW, q.lastH}, g_hudRects, -2.0f * s);
        q.blockedFor = blocked ? q.blockedFor + dt : 0.0f;
        const bool homeFree = q.aside && !hudOverlapAny(home, g_hudRects, g - 0.5f) && !hudOverlapAny(home, others, 0.0f);
        q.freeFor = homeFree ? q.freeFor + dt : 0.0f;
        if (q.freeFor >= backAfter) {
            q.aside = false;
            q.asideApply = true;
            q.blockedFor = q.freeFor = 0.0f;
        } else if (blocked && (q.asideFresh || q.blockedFor >= 0.3f)) {
            q.blockedFor = 0.0f;
            float x = q.x, y = q.y;
            const bool room = placeOffHud(home, g_screen.x, g_screen.y, margin(), g, others, g_hudRects, x, y);
            if (room || q.aside) q.asideApply = true;
            q.aside = room;
            q.asideX = x;
            q.asideY = y;
            q.asideW = q.lastW;
            q.asideH = q.lastH;
        }
        if (!g_hudRects.empty()) q.asideFresh = false;
    }
}

// Snaps a window's top-left corner to the screen edges (at the slot margin), the centre lines and the edges
// of other widgets, each within a few pixels.
ImVec2 snap(const HostPanel* self, ImVec2 p, ImVec2 sz) {
    const float th = 12.0f * uiScale(), m = margin(), g = gap(), W = g_screen.x, H = g_screen.y;
    float bestX = th, bestY = th;
    ImVec2 out = p;
    auto tryX = [&](float x) {
        if (std::fabs(x - p.x) < bestX) {
            bestX = std::fabs(x - p.x);
            out.x = x;
        }
    };
    auto tryY = [&](float y) {
        if (std::fabs(y - p.y) < bestY) {
            bestY = std::fabs(y - p.y);
            out.y = y;
        }
    };
    tryX(m);
    tryX(W - m - sz.x);
    tryX(std::floor((W - sz.x) * 0.5f));
    tryX(0.0f);
    tryX(W - sz.x);
    tryY(m);
    tryY(H - m - sz.y);
    tryY(std::floor((H - sz.y) * 0.5f));
    tryY(0.0f);
    tryY(H - sz.y);
    for (const Rect& o : otherWidgets(self)) {
        tryX(o.x + o.w + g);    // right of it
        tryX(o.x - g - sz.x);   // left of it
        tryX(o.x);              // left edges aligned
        tryX(o.x + o.w - sz.x); // right edges aligned
        tryY(o.y + o.h + g);
        tryY(o.y - g - sz.y);
        tryY(o.y);
        tryY(o.y + o.h - sz.y);
    }
    out.x = std::fmax(0.0f, std::fmin(out.x, W - sz.x));
    out.y = std::fmax(0.0f, std::fmin(out.y, H - sz.y));
    return out;
}

// ---- minimised widgets: an icon at the nearest screen edge ---------------------------------------------

float iconSize() { return 40.0f * uiScale(); }

ImVec2 iconPlace(const HostPanel& q, size_t index) {
    const float d = iconSize(), inset = 6.0f * uiScale(), W = g_screen.x, H = g_screen.y;
    const float w = q.lastW > 0.0f ? q.lastW : d, h = q.lastH > 0.0f ? q.lastH : d;
    const float cx = (q.x >= 0.0f ? q.x : W * 0.5f) + w * 0.5f, cy = (q.y >= 0.0f ? q.y : H * 0.5f) + h * 0.5f;
    const float dl = cx, dr = W - cx, dt = cy, db = H - cy;
    const float best = std::fmin(std::fmin(dl, dr), std::fmin(dt, db));
    ImVec2 p;
    if (best == dl) p = ImVec2(inset, cy - d * 0.5f);
    else if (best == dr) p = ImVec2(W - inset - d, cy - d * 0.5f);
    else if (best == dt) p = ImVec2(cx - d * 0.5f, inset);
    else p = ImVec2(cx - d * 0.5f, H - inset - d);
    // two icons at the same spot: the later one moves along the edge
    (void)index;
    p.x = std::fmax(0.0f, std::fmin(p.x, W - d));
    p.y = std::fmax(0.0f, std::fmin(p.y, H - d));
    return p;
}

void drawIconBadge(ImDrawList* dl, ImVec2 p, float d, const HostPanel& q, bool hovered) {
    const HorizonStyle* st = hostStyle();
    const ImVec2 c(p.x + d * 0.5f, p.y + d * 0.5f);
    dl->AddCircleFilled(c, d * 0.5f, ImGui::GetColorU32(ImVec4(st->bg2.r, st->bg2.g, st->bg2.b, 0.92f)), 32);
    dl->AddCircle(c, d * 0.5f, hovered ? ImGui::GetColorU32(ImVec4(st->accent.r, st->accent.g, st->accent.b, 1.0f))
                                       : ImGui::GetColorU32(ImVec4(1, 1, 1, 0.18f)),
                  32, 1.5f * uiScale());
    const unsigned long long tex = ui::iconFor(q.ownerId);
    const float r = d * 0.30f;
    if (tex) {
        dl->AddImageRounded(static_cast<ImTextureID>(tex), ImVec2(c.x - r, c.y - r), ImVec2(c.x + r, c.y + r), ImVec2(0, 0), ImVec2(1, 1),
                            IM_COL32_WHITE, r * 0.45f);
    } else {
        const std::string g = iconUtf8(q.icon ? q.icon : HZ_ICON_LAYOUT_GRID, false);
        const ImVec2 ts = ImGui::CalcTextSize(g.c_str());
        dl->AddText(ImVec2(c.x - ts.x * 0.5f, c.y - ts.y * 0.5f), ImGui::GetColorU32(ImVec4(st->text.r, st->text.g, st->text.b, 1.0f)), g.c_str());
    }
}

// The edge icons of minimised widgets. Clicking one brings the widget back.
bool drawMinimisedIcons(bool clickable) {
    bool any = false;
    size_t index = 0;
    for (auto& up : g_panels) {
        HostPanel& q = *up;
        if (!isWidget(q) || !q.minimized || !usable(q) || suspended(q)) continue;
        if (capturing() && q.hideInCapture) continue;
        if (offMap(q, false, layoutModeOn())) continue;
        const float d = iconSize();
        const ImVec2 p = iconPlace(q, index++);
        ImGui::SetNextWindowPos(p, ImGuiCond_Always);
        ImGui::SetNextWindowSize(ImVec2(d, d), ImGuiCond_Always);
        ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(0, 0));
        ImGui::PushStyleVar(ImGuiStyleVar_WindowBorderSize, 0.0f);
        ImGuiWindowFlags flags = ImGuiWindowFlags_NoDecoration | ImGuiWindowFlags_NoBackground | ImGuiWindowFlags_NoSavedSettings |
                                 ImGuiWindowFlags_NoFocusOnAppearing | ImGuiWindowFlags_NoNav | ImGuiWindowFlags_NoMove;
        if (!clickable) flags |= ImGuiWindowFlags_NoInputs;
        const std::string name = "###hzmin." + q.ownerId + "." + q.key;
        if (ImGui::Begin(name.c_str(), nullptr, flags)) {
            // above the menu and the layout mode's full-screen window, which were made later
            ImGui::BringWindowToDisplayFront(ImGui::GetCurrentWindow());
            ImGui::SetCursorScreenPos(p);
            const bool clicked = ImGui::InvisibleButton("##restore", ImVec2(d, d));
            const bool hov = ImGui::IsItemHovered();
            drawIconBadge(ImGui::GetWindowDrawList(), p, d, q, hov);
            if (hov) {
                ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
                ImGui::SetTooltip("%s: click to show", q.title.c_str());
            }
            if (clicked) {
                q.minimized = false;
                q.placeNext = true;
                save(q);
            }
            any = true;
        }
        ImGui::End();
        ImGui::PopStyleVar(2);
    }
    return any;
}

} // namespace

void setPanelHost(const PanelHost& host) { g_host = host; }

HorizonResult panelRegister(PanelOwner* p, const HorizonPanelDef* def) {
    if (!p || !def || def->size < offsetof(HorizonPanelDef, default_x) || !validKey(def->key) || !def->title || !*def->title ||
        !def->draw)
        return HORIZON_ERR_INVALID_ARG;
    HostPanel* q = find(p, def->key);
    const bool fresh = q == nullptr;
    if (fresh) {
        g_panels.push_back(std::make_unique<HostPanel>());
        q = g_panels.back().get();
        q->plugin = p;
        q->key = def->key;
        if (g_host.ownerInfo) {
            const PanelOwnerInfo info = g_host.ownerInfo(p);
            q->ownerId = info.id;
            q->ownerName = info.name;
            q->minW = info.minW;
            q->minH = info.minH;
            q->prefW = info.prefW;
            q->prefH = info.prefH;
        }
    }
    q->title = def->title;
    q->icon = def->icon;
    q->flags = def->flags ? def->flags : HORIZON_PANEL_MENU_PAGE;
    q->draw = def->draw;
    q->user = def->user;
    if (def->size >= offsetof(HorizonPanelDef, default_h) + sizeof(float)) {
        q->dx = def->default_x;
        q->dy = def->default_y;
        q->dw = def->default_w;
        q->dh = def->default_h;
    }
    if (def->size >= offsetof(HorizonPanelDef, default_bg) + sizeof(int32_t) && def->default_bg > 0)
        q->defaultBg = def->default_bg > 100 ? 100 : def->default_bg;
    if (fresh) q->bg = q->defaultBg; // load() below replaces it with the player's own choice, if any
    const bool saved = fresh && load(*q);
    if (fresh && !saved && (q->flags & HORIZON_PANEL_HUD) && !(q->flags & HORIZON_PANEL_START_HIDDEN)) {
        q->detached = true; // a HUD panel starts in its own window, on screen with the menu closed
        q->keepOpen = true;
    }
    if (fresh) loadVideo(*q, saved);
    // START_HIDDEN: stays a tab (listed as hidden in layout mode) until the player shows it
    logLine(HORIZON_LOG_INFO, q->ownerId.c_str(), "panel \"%s\" (%s)%s", q->key.c_str(), q->title.c_str(), q->detached ? ", in its own window" : "");
    return HORIZON_OK;
}

void panelUnregister(PanelOwner* p, const char* key) {
    for (size_t i = 0; i < g_panels.size(); i++) {
        if (g_panels[i]->plugin == p && key && g_panels[i]->key == key) {
            g_panels.erase(g_panels.begin() + static_cast<std::ptrdiff_t>(i));
            return;
        }
    }
}

void panelsRemoveOwner(PanelOwner* p) {
    for (size_t i = g_panels.size(); i-- > 0;)
        if (g_panels[i]->plugin == p) g_panels.erase(g_panels.begin() + static_cast<std::ptrdiff_t>(i));
    for (size_t i = g_suspensions.size(); i-- > 0;)
        if (g_suspensions[i].by == p) g_suspensions.erase(g_suspensions.begin() + static_cast<std::ptrdiff_t>(i));
}

void panelsSuspend(PanelOwner* by, const std::string& pluginId, const std::string& keyPrefix, bool on) {
    PanelOwnerInfo info;
    if (g_host.ownerInfo) info = g_host.ownerInfo(by);
    for (size_t i = 0; i < g_suspensions.size(); i++) {
        const Suspension& s = g_suspensions[i];
        if (s.by != by || s.pluginId != pluginId || s.prefix != keyPrefix) continue;
        if (!on) {
            g_suspensions.erase(g_suspensions.begin() + static_cast<std::ptrdiff_t>(i));
            logLine(HORIZON_LOG_INFO, info.id.c_str(), "widgets of %s%s%s shown again", pluginId.c_str(), keyPrefix.empty() ? "" : " ",
                    keyPrefix.c_str());
        }
        return;
    }
    if (!on) return;
    g_suspensions.push_back(Suspension{by, info.id, info.name, pluginId, keyPrefix});
    logLine(HORIZON_LOG_INFO, info.id.c_str(), "widgets of %s%s%s hidden for now", pluginId.c_str(), keyPrefix.empty() ? "" : " ", keyPrefix.c_str());
}

int32_t panelVisible(PanelOwner* p, const char* key) {
    const HostPanel* q = key ? find(p, key) : nullptr;
    return q && q->shownLast ? 1 : 0;
}

std::vector<PanelView> panelViews(const std::string& pluginId) {
    std::vector<PanelView> out;
    for (auto& q : g_panels) {
        if (q->ownerId != pluginId) continue;
        PanelView v;
        v.key = q->key;
        v.title = q->title;
        v.icon = q->icon;
        v.detached = q->detached;
        v.hud = (q->flags & HORIZON_PANEL_HUD) != 0;
        v.ownTabs = (q->flags & HORIZON_PANEL_OWN_TABS) != 0;
        v.onScreen = isWidget(*q);
        v.usable = usable(*q);
        out.push_back(v);
    }
    return out;
}

void panelSetWidgetShown(const std::string& pluginId, const std::string& key, bool show) {
    HostPanel* q = findById(pluginId, key);
    if (!q || !usable(*q)) return;
    if (show) showWidget(*q);
    else attach(*q);
    logLine(HORIZON_LOG_INFO, pluginId.c_str(), "widget \"%s\" %s (page header)", key.c_str(), show ? "shown" : "hidden");
}

void panelsSetHudRects(const HudRect* rects, int count) {
    g_hudRectsUsed = true;
    g_hudRects.clear();
    for (int i = 0; rects && i < count; i++)
        if (rects[i].w > 0.0f && rects[i].h > 0.0f) g_hudRects.push_back(rects[i]);
}

void panelsBeginFrame() {
    for (auto& q : g_panels) {
        q->shownLast = q->shown;
        q->shown = false;
    }
}

bool panelsWantFrame(bool menuOpen) {
    const bool capture = capturing();
    for (auto& q : g_panels)
        if (q->detached && usable(*q) && !suspended(*q) && (menuOpen || q->keepOpen) && !(capture && q->hideInCapture) &&
            !offMap(*q, menuOpen, layoutModeOn()))
            return true;
    return false;
}

// The tab of a panel on its plugin's page in the menu.
void panelDrawTab(const std::string& pluginId, const std::string& key) {
    HostPanel* q = findById(pluginId, key);
    if (!q) return;
    const PanelOwnerState os = ownerState(q->plugin);
    if (!os.running) {
        ImGui::TextDisabled("This mod is not running.");
        return;
    }
    if (!os.enabled) {
        ImGui::TextDisabled("This mod is off.");
        return;
    }
    if (os.gated) {
        ImGui::TextDisabled("Not available online.");
        return;
    }
    if (q->detached) {
        if (const Suspension* by = suspendedBy(*q)) {
            ImGui::TextWrapped("Hidden while %s runs.", by->byName.empty() ? by->byId.c_str() : by->byName.c_str());
        } else if (q->minimized && q->keepOpen) {
            ImGui::TextWrapped("%s is minimised to an icon at the screen edge.", q->title.c_str());
            if (ui::detail::button("Show")) {
                q->minimized = false;
                q->placeNext = true;
                save(*q);
            }
        } else {
            ImGui::TextWrapped("%s is in its own window.", q->title.c_str());
        }
        ImGui::Spacing();
        drawOptions(*q);
        ImGui::Spacing();
        if (ui::detail::button((q->flags & HORIZON_PANEL_HUD) ? "Hide" : "Dock")) attach(*q);
        return;
    }
    // a widget that is not on screen: one click shows it at its place
    if (q->flags & HORIZON_PANEL_HUD) {
        if (ui::detail::button("Show")) showWidget(*q);
        if (ImGui::IsItemHovered()) ImGui::SetTooltip("Show on screen.");
    }
    // the pop-out button: a square icon button the size of a normal button, top right of every panel tab
    const float side = ImGui::GetFrameHeight();
    const ImVec2 start = ImGui::GetCursorScreenPos();
    const float right = start.x + ImGui::GetContentRegionAvail().x;
    ImGui::SetCursorScreenPos(ImVec2(right - side, start.y));
    ImGui::PushStyleVar(ImGuiStyleVar_FramePadding, ImVec2(0.0f, 0.0f));
    const std::string glyph = iconUtf8(HZ_ICON_SQUARE_ARROW_OUT_UP_RIGHT, false);
    const std::string popLabel = (glyph.empty() ? std::string("^") : glyph) + "##popout";
    if (ui::detail::button(popLabel.c_str(), ImVec2(side, side))) detach(*q);
    ImGui::PopStyleVar();
    if (ImGui::IsItemHovered()) {
        ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
        ImGui::SetTooltip("Pop out: its own window that can stay on screen.");
    }
    ImGui::SetCursorScreenPos(ImVec2(start.x, ImGui::GetCursorScreenPos().y)); // the body starts below the button
    drawBody(*q, false);
}

std::string panelTabLabel(const ui::PanelView& v) { return iconUtf8(v.icon) + v.title; }

bool panelsDrawWindows(const PanelsFrame& f) {
    const bool capture = capturing();
    const ImVec2 screen = ImGui::GetIO().DisplaySize;
    // no size (minimised, Alt+Tab): nothing to place; the widgets keep their places for when it is back
    if (screen.x < 1.0f || screen.y < 1.0f) return false;
    if (screen.x != g_screen.x || screen.y != g_screen.y) {
        // first frame or a new display size (Reset): place every window again, clamped to the screen
        g_screen = screen;
        for (auto& q : g_panels) q->placeNext = true;
    }
    const bool menuOpen = f.menuOpen;
    if (g_hudRectsUsed && !menuOpen && !f.layout) avoidHud(ImGui::GetIO().DeltaTime);
    bool any = false;
    for (size_t i = 0; i < g_panels.size(); i++) {
        HostPanel& q = *g_panels[i];
        if (!q.detached || !usable(q) || suspended(q)) continue;
        if (!menuOpen && !q.keepOpen) continue;
        if (capture && q.hideInCapture) continue;
        if (offMap(q, menuOpen, f.layout, true)) continue; // a race widget outside a map
        if (q.keepOpen && q.minimized) continue; // drawn as an edge icon
        const bool widget = isWidget(q);
        if (!menuOpen) q.overMenu = false;
        else if (!widget) q.overMenu = true; // Keep open ticked on it: it does not vanish under the menu that moment
        const bool hud = widget && (q.flags & HORIZON_PANEL_HUD);
        // No title bar in either state: with one only while the menu is open, every widget grew by the bar's
        // height and its content jumped down when the menu opened. With the menu open it moves by dragging
        // its body and resizes at its edges; the right-click menu has "Back to the menu".
        ImGuiWindowFlags flags = ImGuiWindowFlags_NoCollapse | ImGuiWindowFlags_NoSavedSettings | ImGuiWindowFlags_NoTitleBar;
        // a widget without background (HORIZON_PANEL_NO_BACKGROUND): only its own drawing, also with the menu open
        // (2026-11-27: no box around the input display at all); layout mode draws its own frame around it to move it
        const bool noFrame = hud && bare(q);
        const bool noInputFrame = noFrame && !menuOpen && !f.layout; // with the menu open it can still be dragged
        if (!menuOpen) {
            flags |= ImGuiWindowFlags_NoMove | ImGuiWindowFlags_NoResize | ImGuiWindowFlags_NoFocusOnAppearing |
                     ImGuiWindowFlags_NoBringToFrontOnFocus;
            if (q.clickThrough || f.layout || noInputFrame) flags |= ImGuiWindowFlags_NoInputs; // layout mode: the frames take the mouse
        }
        if (noFrame) flags |= ImGuiWindowFlags_NoBackground;
        if (q.locked) flags |= ImGuiWindowFlags_NoMove | ImGuiWindowFlags_NoResize;
        const bool autoSize = autoSized(q);
        if (autoSize) flags |= ImGuiWindowFlags_AlwaysAutoResize;
        else flags |= ImGuiWindowFlags_HorizontalScrollbar; // smaller than its content: scrolls instead of clipping
        // a pop-out with a size (not a widget kept on screen): opens at its saved or default size, at least the
        // plugin's minimum (plugin.json "ui", scaled), clamped below the top bar and the menu's header
        const bool popout = !autoSize && !widget;
        ui::WinRect fit{};
        if (popout) {
            const float s = uiScale();
            const float w0 = q.w > 0.0f ? q.w : q.dw * screen.x;
            const float h0 = q.h > 0.0f ? q.h : (q.dh > 0.0f ? q.dh * screen.y : q.prefH * s);
            fit = ui::fitWindow(q.x, q.y, w0, h0, q.minW * s, q.minH * s, screen.x, screen.y, 0);
            ImGui::SetNextWindowSizeConstraints(ImVec2(fit.minW, fit.minH), ImVec2(FLT_MAX, FLT_MAX));
        }
        // a widget that fits its content and sits at the right or bottom edge (or the centre): when its content
        // grows or shrinks, the anchored edge stays where the player put it
        if (widget && autoSize && q.anchor.valid && (q.anchor.ax != 0.0f || q.anchor.ay != 0.0f) && !q.placeNext && !q.userDrag && !f.layout &&
            q.slotFrames == 0 && q.anchorFrames == 0 && q.lastW > 0.0f &&
            (std::fabs(q.lastW - q.placedW) > 0.5f || std::fabs(q.lastH - q.placedH) > 0.5f))
            q.anchorFrames = 1;
        if (q.placeNext) {
            q.placeNext = false;
            q.aside = q.asideApply = false; // from its default place again (panelsSetHudRects)
            q.asideFresh = true;
            if (popout) {
                ImGui::SetNextWindowPos(ImVec2(fit.x, fit.y), ImGuiCond_Always);
                ImGui::SetNextWindowSize(ImVec2(fit.w, fit.h), ImGuiCond_Always);
            } else if (q.x < 0.0f && hud) {
                q.slotFrames = 3; // a new widget: into its slot once its size is known
            } else if (q.anchor.valid && q.x >= 0.0f) {
                // its edge on this screen; once more when its size is known (a widget that fits its content)
                q.anchorFrames = autoSize && q.lastW <= 0.0f ? 3 : 1;
                if (!autoSize) {
                    const float w = q.w > 0.0f ? q.w : q.dw * screen.x;
                    const float h = q.h > 0.0f ? q.h : (q.dh > 0.0f ? q.dh * screen.y : 0.0f);
                    ImGui::SetNextWindowSize(ImVec2(std::fmin(w, screen.x), std::fmin(h, screen.y)), ImGuiCond_Always);
                }
            } else {
                const float w = q.w > 0.0f ? q.w : q.dw * screen.x;
                const float h = q.h > 0.0f ? q.h : (q.dh > 0.0f ? q.dh * screen.y : 0.0f);
                float x = q.x >= 0.0f ? q.x : (q.dx > 0.0f ? q.dx : 0.05f) * screen.x;
                float y = q.y >= 0.0f ? q.y : (q.dy > 0.0f ? q.dy : 0.15f) * screen.y;
                const float cw = autoSize ? (q.lastW > 0.0f ? q.lastW : 0.0f) : w;
                const float ch = autoSize ? (q.lastH > 0.0f ? q.lastH : 0.0f) : h;
                x = std::fmax(0.0f, std::fmin(x, screen.x - std::fmin(cw > 0.0f ? cw : 40.0f, screen.x)));
                y = std::fmax(0.0f, std::fmin(y, screen.y - std::fmin(ch > 0.0f ? ch : 40.0f, screen.y)));
                ImGui::SetNextWindowPos(ImVec2(x, y), ImGuiCond_Always);
                if (!autoSize) ImGui::SetNextWindowSize(ImVec2(std::fmin(w, screen.x), std::fmin(h, screen.y)), ImGuiCond_Always);
            }
        }
        if (q.slotFrames > 0) {
            const ImVec2 p = slotPlace(q, q.lastW, q.lastH);
            ImGui::SetNextWindowPos(p, ImGuiCond_Always);
            if (!autoSize) {
                const float w = q.w > 0.0f ? q.w : q.dw * screen.x;
                const float h = q.h > 0.0f ? q.h : (q.dh > 0.0f ? q.dh * screen.y : 0.0f);
                ImGui::SetNextWindowSize(ImVec2(w, h), ImGuiCond_Always);
            }
        } else if (q.anchorFrames > 0) {
            const float w = autoSize ? q.lastW : (q.w > 0.0f ? q.w : q.dw * screen.x);
            const float h = autoSize ? q.lastH : (q.h > 0.0f ? q.h : (q.dh > 0.0f ? q.dh * screen.y : 0.0f));
            placeAt(q.anchor, std::fmin(w, screen.x), std::fmin(h, screen.y), screen.x, screen.y, q.x, q.y);
            ImGui::SetNextWindowPos(ImVec2(q.x, q.y), ImGuiCond_Always);
            q.placedW = w;
            q.placedH = h;
        } else if (f.layout && widget && q.x >= 0.0f) {
            // layout mode moves and sizes the window from the frame; the frame starts where the window is seen
            // (a place kept from a larger window is pulled onto this one)
            if (q.lastW > 0.0f) q.x = std::fmax(0.0f, std::fmin(q.x, screen.x - std::fmin(q.lastW, screen.x)));
            if (q.lastH > 0.0f) q.y = std::fmax(0.0f, std::fmin(q.y, screen.y - std::fmin(q.lastH, screen.y)));
            ImGui::SetNextWindowPos(ImVec2(q.x, q.y), ImGuiCond_Always);
            if (!autoSize && q.w > 0.0f) ImGui::SetNextWindowSize(ImVec2(q.w, q.h), ImGuiCond_Always);
        }
        if (q.asideApply || (q.aside && (q.anchorFrames > 0 || f.layout))) ImGui::SetNextWindowPos(placeNow(q), ImGuiCond_Always);
        q.asideApply = false;
        // widgets: the theme's widget box (Stadium rgba(6,10,12,.78), Exchange rgba(0,0,0,.66)) at the player's widget
        // background (General, the default 65 % gives the theme's alpha) times the panel's own opacity
        const HorizonStyle* hs = hostStyle();
        const bool themedBox = widget && HORIZON_STYLE_HAS(hs, widget_bg);
        if (themedBox) {
            const int wo = q.bg >= 0 ? q.bg : widgetOpacity(); // its own background, else General's
            const float a = std::fmin(1.0f, hs->widget_bg.a * static_cast<float>(wo) / 65.0f);
            ImGui::PushStyleColor(ImGuiCol_WindowBg, ImVec4(hs->widget_bg.r, hs->widget_bg.g, hs->widget_bg.b, 1.0f));
            ImGui::SetNextWindowBgAlpha(a * (static_cast<float>(q.opacity) / 100.0f));
        } else {
            const float widgetBg = widget ? static_cast<float>(q.bg >= 0 ? q.bg : widgetOpacity()) / 100.0f : 1.0f;
            ImGui::SetNextWindowBgAlpha(ImGui::GetStyle().Colors[ImGuiCol_WindowBg].w * widgetBg * (static_cast<float>(q.opacity) / 100.0f));
        }
        const std::string name = q.title + "###hzpanel." + q.ownerId + "." + q.key;
        bool open = true;
        // a bare widget keeps a small padding in every state (its content must not jump when the frame shows)
        // HORIZON_PANEL_SQUARE: the theme's widget corners (Stadium square, Exchange 4 px) instead of the rounded card, no
        // border; the background stays the host's. Every widget box gets the theme's widget corners.
        const bool square = hud && (q.flags & HORIZON_PANEL_SQUARE);
        const float widgetRound = HORIZON_STYLE_HAS(hs, radius_widget) ? hs->radius_widget : 0.0f;
        ImGui::PushStyleVar(ImGuiStyleVar_WindowRounding, square || widget ? widgetRound : ImGui::GetStyle().WindowRounding);
        if (square) ImGui::PushStyleVar(ImGuiStyleVar_WindowBorderSize, 0.0f);
        if (hud && bare(q)) {
            ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(6.0f * uiScale(), 6.0f * uiScale()));
            ImGui::PushStyleVar(ImGuiStyleVar_WindowBorderSize, noFrame ? 0.0f : ImGui::GetStyle().WindowBorderSize);
        }
        const bool begun = ImGui::Begin(name.c_str(), menuOpen ? &open : nullptr, flags);
        if (hud && bare(q)) ImGui::PopStyleVar(2);
        ImGui::PopStyleVar(square ? 2 : 1);
        if (themedBox) ImGui::PopStyleColor();
        if (menuOpen && widget && !q.overMenu) ui::detail::widgetUnderMenu(ImGui::GetCurrentWindow());
        if (begun) {
            drawBody(q, autoSize);
            if (menuOpen && ImGui::BeginPopupContextWindow("##panel_options")) {
                drawOptions(q);
                if (ImGui::Selectable("Dock")) open = false;
                ImGui::EndPopup();
            }
            if (menuOpen && ImGui::IsWindowHovered(ImGuiHoveredFlags_RootAndChildWindows) && !ImGui::IsAnyItemHovered())
                ImGui::SetTooltip("Right-click: options");
            ImVec2 pos = ImGui::GetWindowPos();
            const ImVec2 size = ImGui::GetWindowSize();
            // dragged by its title bar (menu open): snap to the edges and the other widgets
            ImGuiContext& g = *ImGui::GetCurrentContext();
            if (menuOpen && g.MovingWindow && g.MovingWindow->RootWindow == ImGui::GetCurrentWindow()) {
                const ImVec2 snapped = snap(&q, pos, size);
                if (snapped.x != pos.x || snapped.y != pos.y) {
                    ImGui::SetWindowPos(snapped);
                    pos = snapped;
                }
            }
            q.lastW = size.x;
            q.lastH = size.y;
            if (q.slotFrames > 0) {
                // stays in the slot until the size settled, then the place is saved like a move
                if (--q.slotFrames == 0) {
                    q.x = pos.x;
                    q.y = pos.y;
                    q.autoPlaced = true;
                    reanchor(q);
                    save(q);
                    logLine(HORIZON_LOG_INFO, q.ownerId.c_str(), "widget \"%s\" placed in its slot at %.0f,%.0f", q.key.c_str(), pos.x, pos.y);
                }
            } else if (q.anchorFrames > 0) {
                q.anchorFrames--; // placed from its anchor: nothing to save
            } else {
                // Remember where the player put it: only what the mouse did to this window with the menu open
                // (drag, edges). A window that moved for another reason (kept on a smaller screen by Dear ImGui, a
                // Reset, a loading screen) keeps its saved place, so it comes back there.
                if (q.x < 0.0f) {
                    // first time on screen at its default place: known from now on (layout mode, snapping), saved
                    // once the player moves it
                    q.x = pos.x;
                    q.y = pos.y;
                }
                ImGuiWindow* self = ImGui::GetCurrentWindow();
                const bool grabbed = (g.MovingWindow && g.MovingWindow->RootWindow == self) ||
                                     (g.ActiveIdWindow && g.ActiveIdWindow->RootWindow == self);
                if (menuOpen && !f.layout && ImGui::IsMouseDown(ImGuiMouseButton_Left) && grabbed) q.userDrag = true;
                const ImVec2 was = placeNow(q);
                const bool moved = std::fabs(pos.x - was.x) > 0.5f || std::fabs(pos.y - was.y) > 0.5f;
                const bool resized = !autoSize && (std::fabs(size.x - q.w) > 0.5f || std::fabs(size.y - q.h) > 0.5f);
                if (q.userDrag && (moved || resized)) {
                    movedByPlayer(q);
                    q.x = pos.x;
                    q.y = pos.y;
                    if (!autoSize) {
                        q.w = size.x;
                        q.h = size.y;
                    }
                }
                if (q.userDrag && !ImGui::IsMouseDown(ImGuiMouseButton_Left)) { // once the drag is over
                    q.userDrag = false;
                    reanchor(q);
                    save(q);
                }
            }
            any = true;
        }
        ImGui::End();
        if (!open) attach(q);
    }
    any = drawMinimisedIcons(f.iconsClickable || f.menuOpen || f.layout) || any;
    return any;
}

// ---- layout mode -----------------------------------------------------------------------------------------

namespace {
struct Drag {
    HostPanel* panel = nullptr;
    int what = 0;           // 1 move, 2 resize
    ImVec2 startPos, startSize;
    float startScale = 1.0f;
} g_drag;

ImU32 tok(const HorizonColor& c, float a = -1.0f) { return ImGui::GetColorU32(ImVec4(c.r, c.g, c.b, a >= 0.0f ? a : c.a)); }

// Small round button with a glyph; true when clicked.
bool roundButton(ImDrawList* dl, const char* id, ImVec2 c, float r, const char* glyph, const char* tip) {
    const HorizonStyle* st = hostStyle();
    ImGui::SetCursorScreenPos(ImVec2(c.x - r, c.y - r));
    const bool clicked = ImGui::InvisibleButton(id, ImVec2(r * 2.0f, r * 2.0f));
    const bool hov = ImGui::IsItemHovered();
    dl->AddCircleFilled(c, r, hov ? tok(st->accent) : tok(st->bg2, 0.95f), 24);
    dl->AddCircle(c, r, ImGui::GetColorU32(ImVec4(1, 1, 1, 0.25f)), 24, 1.0f);
    const ImVec2 ts = ImGui::CalcTextSize(glyph);
    dl->AddText(ImVec2(c.x - ts.x * 0.5f, c.y - ts.y * 0.5f), hov ? tok(st->accent_ink) : tok(st->text), glyph);
    if (hov) {
        ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
        ImGui::SetTooltip("%s", tip);
    }
    return clicked;
}

// A pill button for the layout bar; true when clicked.
// The theme's slant (Stadium) and pill corners (Exchange) for the layout bar's buttons.
float pillSkew() { return HORIZON_STYLE_HAS(hostStyle(), skew) ? hostStyle()->skew : 0.0f; }
bool pill(ImDrawList* dl, const char* id, ImVec2 p, float h, const std::string& label, bool primary) {
    const HorizonStyle* st = hostStyle();
    const float w = ImGui::CalcTextSize(label.c_str()).x + 28.0f * uiScale() + h * pillSkew();
    ImGui::SetCursorScreenPos(p);
    const bool clicked = ImGui::InvisibleButton(id, ImVec2(w, h));
    const bool hov = ImGui::IsItemHovered();
    const bool themed = HORIZON_STYLE_HAS(st, radius_pill);
    const HorizonColor& fillC = themed ? st->accent_deep : st->accent;
    const ImU32 fill = primary ? (hov ? tok(st->accent2) : tok(fillC)) : ImGui::GetColorU32(ImVec4(1, 1, 1, hov ? 0.14f : 0.07f));
    ck::slantBox(dl, p, ImVec2(p.x + w, p.y + h), pillSkew(), themed ? std::fmin(h * 0.5f, st->radius_pill) : h * 0.5f, fill);
    const ImVec2 ts = ImGui::CalcTextSize(label.c_str());
    dl->AddText(ImVec2(p.x + (w - ts.x) * 0.5f, p.y + (h - ts.y) * 0.5f), primary ? tok(st->accent_ink) : tok(st->text), label.c_str());
    if (hov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
    return clicked;
}
float pillWidth(const std::string& label) { return ImGui::CalcTextSize(label.c_str()).x + 28.0f * uiScale() + 34.0f * uiScale() * pillSkew(); }
} // namespace

void panelsResetLayout() {
    for (auto& up : g_panels) {
        HostPanel& q = *up;
        if (!(q.flags & HORIZON_PANEL_HUD) && !isWidget(q)) continue;
        if ((q.flags & HORIZON_PANEL_START_HIDDEN) && !isWidget(q)) continue; // off until the player shows it
        if ((q.flags & HORIZON_PANEL_HUD) && !(q.flags & HORIZON_PANEL_START_HIDDEN)) {
            q.detached = true;
            q.keepOpen = true;
        }
        q.x = -1;
        q.y = -1;
        if (q.dw <= 0.0f) q.w = q.h = 0;
        q.scale = 1.0f;
        q.minimized = false;
        q.placeNext = true;
        q.slotFrames = 0;
        q.anchorFrames = 0;
        save(q);
    }
    HLOG("layout: every widget back in its slot");
}

void panelsSaveAll() {
    for (auto& up : g_panels)
        if (up->x >= 0.0f) save(*up);
}

void panelsDrawLayout() {
    const HorizonStyle* st = hostStyle();
    const float s = uiScale();
    ImGuiIO& io = ImGui::GetIO();
    const ImVec2 screen = io.DisplaySize;
    // a light dim behind the widgets, so the frames stand out from the game
    ImGui::GetBackgroundDrawList()->AddRectFilled(ImVec2(0, 0), screen, IM_COL32(0, 0, 0, 90));

    ImGui::SetNextWindowPos(ImVec2(0, 0), ImGuiCond_Always);
    ImGui::SetNextWindowSize(screen, ImGuiCond_Always);
    ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(0, 0));
    ImGui::PushStyleVar(ImGuiStyleVar_WindowBorderSize, 0.0f);
    const ImGuiWindowFlags flags = ImGuiWindowFlags_NoDecoration | ImGuiWindowFlags_NoBackground | ImGuiWindowFlags_NoSavedSettings |
                                   ImGuiWindowFlags_NoNav | ImGuiWindowFlags_NoMove | ImGuiWindowFlags_NoBringToFrontOnFocus |
                                   ImGuiWindowFlags_NoScrollWithMouse;
    ImGui::Begin("##hzlayout", nullptr, flags);
    ImGui::PopStyleVar(2);
    ImDrawList* dl = ImGui::GetForegroundDrawList();
    const ImU32 accent = tok(st->accent);

    if (!ImGui::IsMouseDown(ImGuiMouseButton_Left) && g_drag.panel) {
        reanchor(*g_drag.panel);
        save(*g_drag.panel);
        g_drag = Drag{};
    }
    for (auto& up : g_panels) {
        HostPanel& q = *up;
        if (!isWidget(q) || q.minimized || !usable(q) || suspended(q) || q.x < 0.0f || q.lastW <= 0.0f || q.slotFrames > 0) continue;
        ImGui::PushID(&q);
        const ImVec2 a = placeNow(q), b(a.x + q.lastW, a.y + q.lastH);
        // move: the whole widget
        ImGui::SetCursorScreenPos(a);
        ImGui::SetNextItemAllowOverlap();
        ImGui::InvisibleButton("##move", ImVec2(q.lastW, q.lastH));
        const bool moveHov = ImGui::IsItemHovered();
        if (ImGui::IsItemActivated()) g_drag = Drag{&q, 1, a, ImVec2(q.lastW, q.lastH), q.scale};
        // resize: the bottom-right corner
        const float grip = 20.0f * s;
        ImGui::SetCursorScreenPos(ImVec2(b.x - grip, b.y - grip));
        ImGui::SetNextItemAllowOverlap();
        ImGui::InvisibleButton("##size", ImVec2(grip, grip));
        const bool sizeHov = ImGui::IsItemHovered();
        if (ImGui::IsItemActivated()) g_drag = Drag{&q, 2, a, ImVec2(q.lastW, q.lastH), q.scale};
        // minimise and hide: top right
        const float r = 12.0f * s;
        // name and buttons above the widget; below it when it sits at the top edge (no room above)
        const bool below = a.y < 2.0f * r + 14.0f * s;
        const float cy = below ? b.y + r + 6.0f * s : a.y - r - 6.0f * s;
        const ImVec2 c1(b.x - r - 4.0f * s, cy), c0(c1.x - 2.0f * r - 6.0f * s, c1.y);
        bool minimise = false, hide = false;
        if (roundButton(dl, "##min", c0, r, HZ_ICON_MINUS_U8, "Minimise")) minimise = true;
        if (roundButton(dl, "##hide", c1, r, HZ_ICON_EYE_OFF_U8, "Hide")) hide = true;

        const bool dragging = g_drag.panel == &q;
        if (dragging && g_drag.what == 1) {
            const ImVec2 d = ImGui::GetMouseDragDelta(ImGuiMouseButton_Left, 0.0f);
            const ImVec2 p = snap(&q, ImVec2(g_drag.startPos.x + d.x, g_drag.startPos.y + d.y), ImVec2(q.lastW, q.lastH));
            if (d.x != 0.0f || d.y != 0.0f || !q.aside) { // a click on a widget that is aside does not move it
                if (q.aside || p.x != a.x || p.y != a.y) movedByPlayer(q);
                q.x = p.x;
                q.y = p.y;
            }
        } else if (dragging && g_drag.what == 2) {
            const ImVec2 d = ImGui::GetMouseDragDelta(ImGuiMouseButton_Left, 0.0f);
            if (autoSized(q)) {
                const float fx = (g_drag.startSize.x + d.x) / std::fmax(1.0f, g_drag.startSize.x);
                const float fy = (g_drag.startSize.y + d.y) / std::fmax(1.0f, g_drag.startSize.y);
                const float f = std::fmax(fx, fy);
                q.scale = std::fmax(0.5f, std::fmin(2.5f, std::round(g_drag.startScale * f * 20.0f) / 20.0f));
            } else {
                q.w = std::fmax(120.0f * s, std::fmin(g_drag.startSize.x + d.x, screen.x - a.x));
                q.h = std::fmax(80.0f * s, std::fmin(g_drag.startSize.y + d.y, screen.y - a.y));
            }
        }
        if (sizeHov || (dragging && g_drag.what == 2)) ImGui::SetMouseCursor(ImGuiMouseCursor_ResizeNWSE);
        else if (moveHov || (dragging && g_drag.what == 1)) ImGui::SetMouseCursor(ImGuiMouseCursor_ResizeAll);

        // the frame, the corner and the name
        const bool hot = moveHov || sizeHov || dragging;
        dl->AddRect(ImVec2(a.x - 2.0f, a.y - 2.0f), ImVec2(b.x + 2.0f, b.y + 2.0f), hot ? accent : tok(st->accent, 0.55f),
                    st->radius_sm, 0, hot ? 2.5f : 1.5f);
        dl->AddTriangleFilled(ImVec2(b.x, b.y - grip * 0.8f), ImVec2(b.x, b.y), ImVec2(b.x - grip * 0.8f, b.y), sizeHov ? accent : tok(st->accent, 0.7f));
        std::string label = q.ownerName + "  \xC2\xB7  " + q.title;
        if (autoSized(q) && q.scale != 1.0f) label += "  " + std::to_string(static_cast<int>(q.scale * 100.0f + 0.5f)) + "%";
        const ImVec2 ls = ImGui::CalcTextSize(label.c_str());
        const ImVec2 lp(a.x, below ? cy - ls.y * 0.5f : a.y - ls.y - 10.0f * s);
        dl->AddRectFilled(ImVec2(lp.x - 2.0f, lp.y - 3.0f * s), ImVec2(lp.x + ls.x + 14.0f * s, lp.y + ls.y + 3.0f * s), tok(st->bg2, 0.92f),
                          st->radius_sm);
        dl->AddText(ImVec2(lp.x + 6.0f * s, lp.y), tok(st->text), label.c_str());
        ImGui::PopID();
        if (minimise) {
            q.minimized = true;
            save(q);
        }
        if (hide) {
            q.detached = false; // back into the menu: a tab on its plugin's page, listed in the bar to show again
            save(q);
        }
    }

    // the bar at the top: what this is, hidden widgets to show again, Reset, Done
    {
        const float h = 34.0f * s, pad = 14.0f * s, gp = 8.0f * s;
        const std::string title = std::string(HZ_ICON_LAYOUT_GRID_U8) + "  Edit layout";
        const std::string hint = "Drag: move  \xC2\xB7  Corner: resize  \xC2\xB7  Esc: done";
        std::vector<HostPanel*> hidden;
        for (auto& up : g_panels)
            if ((up->flags & HORIZON_PANEL_HUD) && !isWidget(*up) && usable(*up)) hidden.push_back(up.get());
        float w = pad + ImGui::CalcTextSize(title.c_str()).x + 16.0f * s + ImGui::CalcTextSize(hint.c_str()).x + 16.0f * s;
        std::vector<std::string> chips;
        for (HostPanel* q : hidden) {
            chips.push_back(std::string(HZ_ICON_PLUS_U8) + " " + q->title);
            w += pillWidth(chips.back()) + gp;
        }
        w += pillWidth("Reset") + gp + pillWidth("Done") + pad;
        const float barH = h + 16.0f * s;
        const ImVec2 p(std::floor((screen.x - w) * 0.5f), 12.0f * s);
        ImDrawList* wl = ImGui::GetWindowDrawList();
        const float barR = HORIZON_STYLE_HAS(st, radius_pill) ? std::fmin(barH * 0.5f, st->radius_pill) : barH * 0.5f;
        wl->AddRectFilled(p, ImVec2(p.x + w, p.y + barH), tok(st->bg2, 0.96f), barR);
        wl->AddRect(p, ImVec2(p.x + w, p.y + barH), tok(st->accent, 0.6f), barR, 0, 1.5f);
        // the bar itself takes clicks (nothing below it moves)
        ImGui::SetCursorScreenPos(p);
        ImGui::SetNextItemAllowOverlap();
        ImGui::InvisibleButton("##layoutbar", ImVec2(w, barH));
        float x = p.x + pad;
        const float ty = p.y + (barH - ImGui::GetTextLineHeight()) * 0.5f;
        wl->AddText(ImVec2(x, ty), tok(st->text), title.c_str());
        x += ImGui::CalcTextSize(title.c_str()).x + 16.0f * s;
        wl->AddText(ImVec2(x, ty), tok(st->muted), hint.c_str());
        x += ImGui::CalcTextSize(hint.c_str()).x + 16.0f * s;
        const float by = p.y + (barH - h) * 0.5f;
        for (size_t i = 0; i < hidden.size(); i++) {
            ImGui::PushID(static_cast<int>(i));
            if (pill(wl, "##show", ImVec2(x, by), h, chips[i], false)) showWidget(*hidden[i]);
            if (ImGui::IsItemHovered()) ImGui::SetTooltip("Show %s again", hidden[i]->ownerName.c_str());
            ImGui::PopID();
            x += pillWidth(chips[i]) + gp;
        }
        if (pill(wl, "##reset", ImVec2(x, by), h, "Reset", false)) panelsResetLayout();
        if (ImGui::IsItemHovered()) ImGui::SetTooltip("All widgets to their default place.");
        x += pillWidth("Reset") + gp;
        if (pill(wl, "##done", ImVec2(x, by), h, "Done", true) && g_host.setLayoutMode) g_host.setLayoutMode(false, "Done");
    }
    ImGui::End();
}

int panelsDrawVideo(uint32_t kind, float screenW, float screenH) {
    if (screenW < 1.0f || screenH < 1.0f || g_screen.x < 1.0f || g_screen.y < 1.0f) return 0;
    int drawn = 0;
    const HorizonStyle* hs = hostStyle();
    for (size_t i = 0; i < g_panels.size(); i++) {
        HostPanel& q = *g_panels[i];
        if (!ui::panelInVideo(q.flags, kind, q.inVideo, q.inPhoto, isWidget(q), q.minimized)) continue;
        if (!usable(q) || suspended(q) || offMap(q, false, false)) continue;
        const bool autoSize = autoSized(q);
        // its size there: what it had in the last video frame, else on screen
        const float w = autoSize ? (q.videoW > 0.0f ? q.videoW : q.lastW) : (q.w > 0.0f ? q.w : q.dw * g_screen.x);
        const float h = autoSize ? (q.videoH > 0.0f ? q.videoH : q.lastH) : (q.h > 0.0f ? q.h : (q.dh > 0.0f ? q.dh * g_screen.y : q.lastH));
        if (q.x < 0.0f && !q.anchor.valid) continue; // never placed on screen yet
        // its edge as on the screen (an anchor from before 0.3.1 is made from its pixels)
        Anchor a = q.anchor;
        if (!a.valid) a = anchorOf(q.x, q.y, q.lastW > 0.0f ? q.lastW : w, q.lastH > 0.0f ? q.lastH : h, g_screen.x, g_screen.y);
        float x = 0.0f, y = 0.0f;
        placeAt(a, std::fmin(w, screenW), std::fmin(h, screenH), screenW, screenH, x, y);
        ImGui::SetNextWindowPos(ImVec2(x, y), ImGuiCond_Always);
        if (autoSize) {
            if (w > 0.0f && h > 0.0f) ImGui::SetNextWindowSize(ImVec2(w, h), ImGuiCond_FirstUseEver); // not hidden in its first frame
        } else if (w > 0.0f && h > 0.0f) {
            ImGui::SetNextWindowSize(ImVec2(std::fmin(w, screenW), std::fmin(h, screenH)), ImGuiCond_Always);
        }
        ImGuiWindowFlags flags = ImGuiWindowFlags_NoTitleBar | ImGuiWindowFlags_NoResize | ImGuiWindowFlags_NoMove | ImGuiWindowFlags_NoCollapse |
                                 ImGuiWindowFlags_NoSavedSettings | ImGuiWindowFlags_NoInputs | ImGuiWindowFlags_NoFocusOnAppearing |
                                 ImGuiWindowFlags_NoNav | ImGuiWindowFlags_NoScrollbar;
        if (autoSize) flags |= ImGuiWindowFlags_AlwaysAutoResize;
        const bool hud = (q.flags & HORIZON_PANEL_HUD) != 0;
        const bool noFrame = hud && bare(q);
        if (noFrame) flags |= ImGuiWindowFlags_NoBackground;
        // the widget box as on screen with the menu closed (panelsDrawWindows)
        const bool themedBox = HORIZON_STYLE_HAS(hs, widget_bg);
        if (themedBox) {
            const int wo = q.bg >= 0 ? q.bg : widgetOpacity();
            const float al = std::fmin(1.0f, hs->widget_bg.a * static_cast<float>(wo) / 65.0f);
            ImGui::PushStyleColor(ImGuiCol_WindowBg, ImVec4(hs->widget_bg.r, hs->widget_bg.g, hs->widget_bg.b, 1.0f));
            ImGui::SetNextWindowBgAlpha(al * (static_cast<float>(q.opacity) / 100.0f));
        } else {
            const float widgetBg = static_cast<float>(q.bg >= 0 ? q.bg : widgetOpacity()) / 100.0f;
            ImGui::SetNextWindowBgAlpha(ImGui::GetStyle().Colors[ImGuiCol_WindowBg].w * widgetBg * (static_cast<float>(q.opacity) / 100.0f));
        }
        const bool square = hud && (q.flags & HORIZON_PANEL_SQUARE);
        const float widgetRound = HORIZON_STYLE_HAS(hs, radius_widget) ? hs->radius_widget : 0.0f;
        ImGui::PushStyleVar(ImGuiStyleVar_WindowRounding, widgetRound);
        if (square) ImGui::PushStyleVar(ImGuiStyleVar_WindowBorderSize, 0.0f);
        if (noFrame) {
            ImGui::PushStyleVar(ImGuiStyleVar_WindowPadding, ImVec2(6.0f * uiScale(), 6.0f * uiScale()));
            ImGui::PushStyleVar(ImGuiStyleVar_WindowBorderSize, 0.0f);
        }
        const std::string name = "###hzvideo." + q.ownerId + "." + q.key;
        const bool begun = ImGui::Begin(name.c_str(), nullptr, flags);
        if (noFrame) ImGui::PopStyleVar(2);
        ImGui::PopStyleVar(square ? 2 : 1);
        if (themedBox) ImGui::PopStyleColor();
        if (begun) {
            ImGui::PushID(q.key.c_str());
            HorizonStyle* st = const_cast<HorizonStyle*>(hs);
            const float before = st ? st->scale : 1.0f;
            const bool scaled = autoSize && q.scale != 1.0f;
            if (scaled) {
                if (st) st->scale = before * q.scale;
                ImGui::SetWindowFontScale(q.scale);
            }
            const bool ok = sehDraw(q);
            if (scaled) {
                if (st) st->scale = before;
                ImGui::SetWindowFontScale(1.0f);
            }
            ImGui::PopID();
            if (!ok) crashed(q, "a panel in a video frame");
            const ImVec2 size = ImGui::GetWindowSize();
            q.videoW = size.x;
            q.videoH = size.y;
            drawn++;
        }
        ImGui::End();
    }
    return drawn;
}

int panelTestInfo(const std::string& pluginId, const std::string& key, float out[6]) {
    for (auto& up : g_panels) {
        const HostPanel& q = *up;
        if (q.ownerId != pluginId || q.key != key) continue;
        if (out) {
            const ImGuiWindow* w = ImGui::GetCurrentContext() ? ImGui::FindWindowByName(("###hzpanel." + q.ownerId + "." + q.key).c_str()) : nullptr;
            out[0] = w ? w->Pos.x : -1.0f;
            out[1] = w ? w->Pos.y : -1.0f;
            out[2] = w ? w->Size.x : 0.0f;
            out[3] = w ? w->Size.y : 0.0f;
            out[4] = q.x;
            out[5] = q.y;
        }
        return q.shown ? 1 : 0;
    }
    return -1;
}

} // namespace ui
} // namespace horizon
