// OpenTMF's platform layer for horizon-ui-core (spec 5.2-5.5): the Dear ImGui context plugins attach to, fonts, scale,
// the plugin menu, bar, panels and toasts, input, and the draw data the Rust wgpu painter draws. The frame sequence
// follows Horizon's overlay (src/host/overlay.cpp of horizon-client, MIT, same author): plugin overlays, widgets,
// layout frames, bar, menu, free plugin windows, toasts.
#include <algorithm>
#include <cfloat>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <mutex>
#include <string>
#include <vector>

#include "imgui.h"
#include "imgui_internal.h"
#include "horizon_plugin.h"
#include "horizon_ui/gamefont_atlas.h"
#include "horizon_ui/host_keys.h"
#include "horizon_ui/panels.h"
#include "horizon_ui/scale.h"
#include "horizon_ui/toast_queue.h"
#include "horizon_ui/ui.h"
#include "horizon_ui/ui_common.h"
#include "otmf_host.h"
#include "otmf_look.h"

using namespace horizon;

static_assert(sizeof(void*) == 8, "64-bit only");
static_assert(offsetof(OtmfStyle, card) == offsetof(HorizonStyle, card), "OtmfStyle must equal HorizonStyle up to card");
static_assert(OTMF_OK == HORIZON_OK && OTMF_ERR_INVALID_ARG == HORIZON_ERR_INVALID_ARG && OTMF_ERR_FAILED == HORIZON_ERR_FAILED,
              "result codes");
static_assert(OTMF_TOAST_ERROR == HORIZON_TOAST_ERROR && OTMF_PANEL_VIDEO_ON == HORIZON_PANEL_VIDEO_ON, "constants");

namespace {

OtmfRustHooks g_hooks = {};
ImGuiContext* g_ctx = nullptr;
HorizonStyle g_hs = {};
OtmfStyle g_style = {};
OtmfUiMetrics g_metrics = {};
float g_scale = 0.0f;
std::string g_photoStatus; // TMVS photo mode's line, "" = none
bool g_photoMode = false;  // the client's photo mode is on
float g_monitorH = 1080.0f;
bool g_reload = false;
bool g_menu = false;
bool g_menuAllowed = true;
bool g_layout = false;
bool g_barShown = false;
bool g_pluginWinShown = false;
bool g_captureKeys = false;
bool g_frameRan = false;
bool g_drawn = false;
bool g_atlasDirty = true;
bool g_gameFontDirty = false;
ImFontAtlas* g_gameAtlas = nullptr;
int g_view = 0;
uint32_t g_flags = 0;
float g_blurW = 0.0f, g_blurH = 0.0f;

struct Owner {
    std::string id, name;
    uint64_t tag = 0;
    bool running = false, enabled = false;
    uint32_t hostFlags = 0;
    float minW = 480, minH = 320, prefW = 820, prefH = 560;
};
std::vector<Owner*> g_owners;

struct Row {
    uint64_t tag = 0;
    std::string id, name, version, author, description, statusText;
    uint32_t status = 0;
    bool enabled = false, hasMenu = false, live = false;
};
std::vector<Row> g_rows;
struct HostRow {
    std::string label, value, status;
    int kind = 0;
    bool on = false, enabled = false, sub = false, focus = false;
    uint64_t picture = 0;
};
std::string g_hostPage;
std::vector<HostRow> g_hostRows;
std::deque<std::pair<uint32_t, int32_t>> g_hostClicks;
std::string g_hostTitle; // the first row's label: another one, another list
bool g_hostTop = false;  // that list starts at its top
int g_hostFocus = -1;
bool g_hostDrawn = false; // this frame
std::string g_hostVersion, g_menuKey = "Insert", g_logPath;
bool g_safeMode = false;

std::mutex g_toastLock;
ToastQueue g_toasts;
std::mutex g_logLock;
std::vector<ui::LogLine> g_log;

const Owner* ownerOf(const ui::PanelOwner* o) { return reinterpret_cast<const Owner*>(o); }
ui::PanelOwner* asOwner(Owner* o) { return reinterpret_cast<ui::PanelOwner*>(o); }

std::string hostString(const std::string& key, const std::string& fallback) {
    if (!g_hooks.host_get_string) return fallback;
    char buf[512];
    const int32_t n = g_hooks.host_get_string(key.c_str(), buf, sizeof(buf));
    if (n < 0) return fallback;
    if (static_cast<uint32_t>(n) < sizeof(buf)) return std::string(buf, static_cast<size_t>(n));
    std::string big(static_cast<size_t>(n) + 1, '\0');
    g_hooks.host_get_string(key.c_str(), &big[0], static_cast<uint32_t>(big.size()));
    big.resize(static_cast<size_t>(n));
    return big;
}
void hostSetString(const std::string& key, const std::string& v) {
    if (g_hooks.host_set_string) g_hooks.host_set_string(key.c_str(), v.c_str());
}
int hostInt(const std::string& key, int fallback) { return g_hooks.host_get_int ? g_hooks.host_get_int(key.c_str(), fallback) : fallback; }
void hostSetInt(const std::string& key, int v) {
    if (g_hooks.host_set_int) g_hooks.host_set_int(key.c_str(), v);
}
void logLine(int level, const char* text) {
    if (g_hooks.log) g_hooks.log(level, "host", text);
}

// OpenTMF's look until the player picks one. Before it existed the first-start screen wrote the preselected Stadium (0),
// which is no choice; one made since then has the mark.
const char* const kThemePicked = "ui.theme_picked";
int themeSetting() {
    const int v = ui::themeFromSetting(hostInt(ui::keys::kTheme, ui::kThemeHost));
    return v == ui::kThemeStadium && !hostInt(kThemePicked, 0) ? static_cast<int>(ui::kThemeHost) : v;
}

int menuModeSetting() {
    const int v = hostInt(ui::keys::kMenuMode, ui::kMenuByTheme);
    return v == ui::kMenuFullscreen || v == ui::kMenuWindow ? v : ui::kMenuByTheme;
}

uint32_t hostFlagsAll() {
    uint32_t f = 0;
    for (const Owner* o : g_owners)
        if (o->running && o->enabled) f |= o->hostFlags;
    // TMVS plugin.cpp:8021 sets it as a plugin; here photo mode is the client's.
    if (g_photoMode) f |= OTMF_HOST_FLAG_PHOTO;
    return f | (g_layout ? static_cast<uint32_t>(OTMF_HOST_FLAG_LAYOUT) : 0u);
}

const char* stateText(int s) {
    switch (s) {
    case OTMF_STATE_MAIN_MENU: return "Main menu";
    case OTMF_STATE_SOLO_RACE: return "Race";
    case OTMF_STATE_END_RACE: return "End of race";
    case OTMF_STATE_EDITOR: return "Editor";
    case OTMF_STATE_REPLAY: return "Replay";
    case OTMF_STATE_LOADING: return "Loading";
    default: return "Unknown";
    }
}

bool bundledFont(const char* file, const void** data, int* size) {
    int32_t n = 0;
    if (!g_hooks.bundled_font || !g_hooks.bundled_font(file, data, &n)) return false;
    *size = n;
    return true;
}

std::string systemFont(const char* file) {
    if (!g_hooks.system_font) return std::string();
    char buf[1024];
    const int32_t n = g_hooks.system_font(file, buf, sizeof(buf));
    if (n <= 0 || static_cast<uint32_t>(n) >= sizeof(buf)) return std::string();
    return std::string(buf, static_cast<size_t>(n));
}

const char* clipboardGet(ImGuiContext*) {
    static std::string s;
    s.clear();
    if (!g_hooks.clipboard_get) return "";
    char buf[1024];
    const int32_t n = g_hooks.clipboard_get(buf, sizeof(buf));
    if (n <= 0) return "";
    if (static_cast<uint32_t>(n) < sizeof(buf)) {
        s.assign(buf, static_cast<size_t>(n));
    } else {
        s.assign(static_cast<size_t>(n) + 1, '\0');
        g_hooks.clipboard_get(&s[0], static_cast<uint32_t>(s.size()));
        s.resize(static_cast<size_t>(n));
    }
    return s.c_str();
}
void clipboardSet(ImGuiContext*, const char* text) {
    if (g_hooks.clipboard_set) g_hooks.clipboard_set(text ? text : "");
}

void* allocFn(size_t sz, void*) { return std::malloc(sz); }
void freeFn(void* p, void*) { std::free(p); }

void fillStyle() {
    ui::fillHorizonStyle(g_hs);
    const size_t common = offsetof(OtmfStyle, card) + sizeof(OtmfColor);
    std::memcpy(&g_style, &g_hs, common);
    g_style.size = sizeof(OtmfStyle);
    g_style.menu_blur = 0;
    g_style.menu_blur_w = g_style.menu_blur_h = 0.0f;
    const int wo = std::max(20, std::min(100, hostInt(ui::keys::kWidgetOpacity, 65)));
    g_style.widget_alpha = g_hs.widget_alpha = static_cast<float>(wo) / 65.0f;
}

// The client fills the copy after the ImGui frame, right before drawing it (Horizon: ui::blurUpdate, overlay.cpp).
// It does so only for a frame whose draw lists show the texture, so plugins get it at any time, for windows of their
// own (TMVS' F8 window); Horizon's fields keep Horizon's meaning, the open menu.
bool blurReady() { return g_blurW > 0.0f && g_blurH > 0.0f && hostInt(ui::keys::kBlur, 1) != 0; }
bool blurOn() { return g_menu && blurReady(); }

// The scale rule is horizon-ui-core's (ui::displayScale); nothing is computed here.
float wantedScale(float w, float h) {
    const bool full = ui::menuFullscreen(menuModeSetting(), ui::theme());
    return ui::displayScale(g_monitorH, w, h, hostInt(ui::keys::kContentScale, 0), hostInt(ui::keys::kMenuSize, 0), full).scale;
}

void buildAtlas() {
    ImGuiIO& io = ImGui::GetIO();
    unsigned char* px = nullptr;
    int w = 0, h = 0;
    io.Fonts->GetTexDataAsRGBA32(&px, &w, &h);
    io.Fonts->SetTexID(static_cast<ImTextureID>(OTMF_TEX_ATLAS));
    g_atlasDirty = true;
}

// Fonts, style and HorizonStyle for a new scale or theme, between frames.
void applyScale(float w, float h, bool force) {
    const bool themeChanged = ui::setTheme(themeSetting(), OTMF_GAME_OPENTMF);
    const float s = wantedScale(w, h);
    if (!force && !themeChanged && std::fabs(s - g_scale) < 0.001f) return;
    if (g_scale <= 0.0f) ui::loadFonts(s);
    else ui::reloadFonts(s);
    g_scale = s;
    ui::applyStyle(s);
    buildAtlas();
    fillStyle();
}

// The tiles from row `first` on, side by side over the width w. Returns the row after them.
size_t drawTiles(const ck::Look& L, size_t first, float x0, float w) {
    const float s = L.scale, gap = 10.0f * s, pad = 10.0f * s;
    size_t end = first;
    while (end < g_hostRows.size() && g_hostRows[end].kind == g_hostRows[first].kind) ++end;
    const bool large = g_hostRows[first].kind == OTMF_HOST_ROW_TILE;
    const int cols = std::max(1, static_cast<int>((w + gap) / ((large ? 200.0f : 230.0f) * s + gap)));
    const float tw = std::floor((w - gap * static_cast<float>(cols - 1)) / static_cast<float>(cols));
    const ui::Fonts& f = ui::fonts();
    const float picH = large ? std::floor(tw * 9.0f / 16.0f) : 0.0f;
    const float bodyH = f.bodyBold->FontSize + f.small->FontSize + 22.0f * s, h = picH + bodyH;
    const ImVec2 sw(42.0f * s, 24.0f * s);
    ImDrawList* dl = ImGui::GetWindowDrawList();
    ImGui::SetCursorPosX(x0);
    const ImVec2 o = ImGui::GetCursorScreenPos();
    for (size_t i = first; i < end; ++i) {
        const HostRow& r = g_hostRows[i];
        const int n = static_cast<int>(i - first);
        const ImVec2 p(o.x + static_cast<float>(n % cols) * (tw + gap), o.y + static_cast<float>(n / cols) * (h + gap)), b(p.x + tw, p.y + h);
        ImGui::PushID(static_cast<int>(i));
        ImGui::BeginDisabled(!r.enabled);
        ImGui::SetCursorScreenPos(p);
        ImGui::SetNextItemAllowOverlap();
        int step = ImGui::InvisibleButton("##tile", ImVec2(tw, h)) ? (large ? 1 : 2) : 0;
        const bool hov = ImGui::IsItemHovered();
        if (hov) ImGui::SetMouseCursor(ImGuiMouseCursor_Hand);
        const float round = L.radius;
        dl->AddRectFilled(p, b, ck::col(hov ? L.surface3 : L.surface2), round);
        const float shade = r.enabled ? (r.on ? 1.0f : 0.62f) : 0.3f;
        float tx = p.x + pad;
        const float by = p.y + picH;
        if (large) {
            if (r.picture) dl->AddImageRounded(static_cast<ImTextureID>(r.picture), p, ImVec2(b.x, by), ImVec2(0.0f, 0.0f), ImVec2(1.0f, 1.0f),
                                ImGui::GetColorU32(ImVec4(1.0f, 1.0f, 1.0f, shade)), round, ImDrawFlags_RoundCornersTop);
        } else {
            const float ir = 15.0f * s;
            ui::detail::drawIcon(dl, ImVec2(tx + ir, by + bodyH * 0.5f), ir, r.value, r.label, f.small);
            tx += ir * 2.0f + 10.0f * s;
        }
        dl->AddRect(p, b, ck::col(r.focus || (r.on && r.enabled) ? L.accent : L.line), round, 0, (r.focus ? 3.0f : r.on && r.enabled ? 1.5f : 1.0f) * s);
        const float room = b.x - pad - sw.x - 8.0f * s - tx;
        const float textH = f.bodyBold->FontSize + (r.status.empty() ? 0.0f : 3.0f * s + f.small->FontSize);
        float ty = std::floor(by + (bodyH - textH) * 0.5f);
        dl->AddText(f.bodyBold, f.bodyBold->FontSize, ImVec2(tx, ty), ck::col(r.enabled ? L.text : L.muted), ui::detail::ellipsize(f.bodyBold, r.label, room).c_str());
        ty += f.bodyBold->FontSize + 3.0f * s;
        if (!r.status.empty()) {
            const std::string shown = ui::detail::ellipsize(f.small, r.status, room);
            dl->AddText(f.small, f.small->FontSize, ImVec2(tx, ty), ck::col(L.muted), shown.c_str());
            if (shown != r.status && ImGui::IsWindowHovered() && ImGui::IsMouseHoveringRect(p, b)) ImGui::SetTooltip("%s", r.status.c_str());
        }
        ImGui::SetCursorScreenPos(ImVec2(b.x - pad - sw.x, std::floor(by + (bodyH - sw.y) * 0.5f)));
        if (ck::toggle(L, "##on", sw, r.on, r.enabled)) step = 1;
        ImGui::EndDisabled();
        if (r.focus && g_hostFocus != static_cast<int>(i)) {
            ImGui::SetScrollFromPosY(p.y + h * 0.5f - ImGui::GetWindowPos().y, 0.5f);
            g_hostFocus = static_cast<int>(i);
        }
        ImGui::PopID();
        if (step) g_hostClicks.emplace_back(static_cast<uint32_t>(i), step);
    }
    const int lines = (static_cast<int>(end - first) + cols - 1) / cols;
    ImGui::SetCursorScreenPos(o);
    ImGui::Dummy(ImVec2(w, static_cast<float>(lines) * (h + gap) - gap));
    return end;
}

// The keys of a row as caps, the last one at the right edge.
void drawKeys(const ck::Look& L, const std::string& keys) {
    const float s = L.scale, pad = 8.0f * s, gap = 6.0f * s;
    ImFont* f = ui::fonts().small;
    const float h = f->FontSize + 8.0f * s;
    ck::rowControl(0.0f, h);
    const ImVec2 at = ImGui::GetCursorScreenPos();
    ImDrawList* dl = ImGui::GetWindowDrawList();
    float x = at.x;
    for (size_t end = keys.size(); !keys.empty();) {
        const size_t cut = keys.rfind('\n', end ? end - 1 : 0);
        const size_t from = cut == std::string::npos ? 0 : cut + 1;
        const bool button = keys[from] == '\t';
        const std::string key = keys.substr(from + (button ? 1 : 0), end - from - (button ? 1 : 0));
        const float round = button ? h * 0.5f : 4.0f * s;
        const float tw = f->CalcTextSizeA(f->FontSize, FLT_MAX, 0.0f, key.c_str()).x, w = std::max(h, tw + 2.0f * pad);
        x = std::floor(x - w);
        const ImVec2 a(x, std::floor(at.y)), b(x + w, std::floor(at.y) + h);
        dl->AddRectFilled(a, b, ck::col(button ? L.surface2 : L.surface3), round);
        dl->AddRect(a, b, ck::col(button ? L.accent : L.line), round);
        dl->AddText(f, f->FontSize, ImVec2(std::floor(a.x + (w - tw) * 0.5f), std::floor(a.y + 4.0f * s)), ck::col(L.text), key.c_str());
        x -= gap;
        if (!from) break;
        end = cut;
    }
}

// The client's own page: rows as on the module pages (ckui.h, "settings pages"), one centred column.
void drawHostPage() {
    g_hostDrawn = true;
    if (g_hostTop) ImGui::SetScrollY(0.0f);
    g_hostTop = false;
    const ck::Look& L = ui::detail::look();
    const float s = L.scale;
    const bool rounded = ck::exchange(L) || L.legacy;
    const float room = ImGui::GetContentRegionAvail().x;
    const float w = std::min(room, 1060.0f * s); // five large tiles
    const float x0 = ImGui::GetCursorPosX() + std::floor((room - w) * 0.5f);
    const float rowH = ImGui::GetFrameHeight() + 12.0f * s;
    for (size_t i = 0; i < g_hostRows.size(); i++) {
        if (g_hostRows[i].kind == OTMF_HOST_ROW_TILE || g_hostRows[i].kind == OTMF_HOST_ROW_PACKAGE) {
            i = drawTiles(L, i, x0, w) - 1;
            continue;
        }
        const HostRow& r = g_hostRows[i];
        const float in = r.sub ? 24.0f * s : 0.0f;
        ImGui::PushID(static_cast<int>(i));
        ImGui::SetCursorPosX(x0 + in);
        if (r.kind == OTMF_HOST_ROW_HEADING) {
            ImGui::Dummy(ImVec2(0.0f, (i ? 10.0f : 0.0f) * s));
            ImGui::SetCursorPosX(x0);
            const float h = ck::drawSectionHeader(L, ImGui::GetWindowDrawList(), ImGui::GetCursorScreenPos(), w, r.label.c_str(), ImGui::GetFontSize());
            ImGui::Dummy(ImVec2(w, h + 4.0f * s));
        } else if (r.kind == OTMF_HOST_ROW_NOTE) {
            ImGui::PushStyleColor(ImGuiCol_Text, ck::palette(L).muted);
            ImGui::PushTextWrapPos(x0 + w);
            ImGui::TextUnformatted(r.label.c_str());
            ImGui::PopTextWrapPos();
            ImGui::PopStyleColor();
        } else {
            if (i && !r.sub && g_hostRows[i - 1].sub) {
                ImGui::Dummy(ImVec2(0.0f, 14.0f * s));
                ImGui::SetCursorPosX(x0);
            }
            const float rh = r.kind == OTMF_HOST_ROW_KEYS ? ImGui::GetFrameHeight() + 4.0f * s : rowH;
            ck::rowBeginL(L, w - in, rh, r.label.c_str(), nullptr, r.status.c_str(), r.enabled);
            if (r.focus) {
                // Around the row, not on it: the label begins at the row's edge.
                ImDrawList* dl = ImGui::GetWindowDrawList();
                const ImVec2 o = ck::rowState().origin;
                const float left = o.x - 8.0f * s, right = o.x + w - in;
                // The page is cut off at the rows' edge; between it and the list of mods there is room.
                dl->PushClipRect(ImVec2(left, dl->GetClipRectMin().y), dl->GetClipRectMax());
                dl->AddRectFilled(ImVec2(left, o.y), ImVec2(left + 3.0f * s, o.y + rh), ck::col(L.accent));
                dl->AddRect(ImVec2(left, o.y), ImVec2(right, o.y + rh), ck::col(L.accent));
                dl->PopClipRect();
                if (g_hostFocus != static_cast<int>(i)) ImGui::SetScrollHereY(0.5f);
                g_hostFocus = static_cast<int>(i);
            }
            int step = 0;
            ImGui::BeginDisabled(!r.enabled);
            if (r.kind == OTMF_HOST_ROW_SWITCH) {
                const ImVec2 size = rounded ? ImVec2(42.0f * s, 24.0f * s) : ImVec2(44.0f * s, 22.0f * s);
                ck::rowControl(size.x, size.y);
                if (ck::toggle(L, "##on", size, r.on, r.enabled)) step = 1;
            } else if (r.kind == OTMF_HOST_ROW_CHOICE) {
                const float cw = std::min(260.0f * s, ck::rowControlRoom());
                ck::rowControl(cw, ImGui::GetFrameHeight());
                step = ck::cycler(L, "##value", nullptr, 3, 1, cw, 0.0f, r.enabled, r.value.c_str()) - 1;
            } else if (r.kind == OTMF_HOST_ROW_KEYS) {
                drawKeys(L, r.value);
            } else {
                const float bw = ck::buttonSize(L, r.value.c_str()).x + 8.0f * s;
                ck::rowControl(bw, ImGui::GetFrameHeight());
                if (ck::button(L, r.value.c_str(), ImVec2(bw, 0.0f), true)) step = 1;
            }
            ImGui::EndDisabled();
            ck::rowEndL(L);
            if (step) g_hostClicks.emplace_back(static_cast<uint32_t>(i), step);
        }
        ImGui::PopID();
    }
}

ui::Model buildModel(int gameState) {
    ui::Model m;
    m.hostVersion = g_hostVersion;
    m.gameName = "OpenTMF";
    m.menuKey = g_menuKey;
    m.logPath = g_logPath;
    m.safeMode = g_safeMode;
    m.gameState = stateText(gameState);
    for (const Row& r : g_rows) {
        ui::PluginView v;
        v.id = r.id;
        v.name = r.name;
        v.version = r.version;
        v.author = r.author;
        v.description = r.description;
        v.status = static_cast<ui::PluginStatus>(r.status);
        v.statusText = r.statusText;
        v.enabled = r.enabled;
        v.hasMenu = r.hasMenu;
        v.liveToggle = r.live;
        v.restartToSwitch = !r.live;
        for (const Owner* o : g_owners) {
            if (o->tag != r.tag) continue;
            v.minW = o->minW;
            v.minH = o->minH;
            v.prefW = o->prefW;
            v.prefH = o->prefH;
        }
        if (v.restartToSwitch) v.restartText = "Applies after a restart.";
        v.panels = ui::panelViews(r.id);
        float x = -1, y = -1, ww = 0, hh = 0;
        if (std::sscanf(hostString(std::string(ui::keys::kPluginWindowPrefix) + r.id, "").c_str(), "%f,%f,%f,%f", &x, &y, &ww, &hh) == 4) {
            v.winX = x;
            v.winY = y;
            v.winW = ww;
            v.winH = hh;
        }
        for (auto& pv : v.panels) pv.label = ui::panelTabLabel(pv);
        m.plugins.push_back(v);
    }
    if (g_menu) {
        static std::vector<ui::LogLine> copy;
        std::lock_guard<std::mutex> lk(g_logLock);
        copy = g_log;
        m.log = &copy;
    }
    m.barEnabled = hostInt(ui::keys::kBar, 1) != 0;
    m.menuKeySuggestions = {"Insert", "F2", "#", "+", "Ctrl+Tab"};
    {
        std::lock_guard<std::mutex> lk(g_toastLock);
        for (const auto& h : g_toasts.history()) m.recentToasts.push_back(ui::Model::Recent{h.owner, h.title, h.text, h.kind, h.missed});
    }
    m.dnd = hostInt(ui::keys::kToastsDnd, 0) != 0;
    m.holdToasts = hostInt(ui::keys::kToastsHold, 1) != 0;
    m.bridgeEnabled = false;
    m.bridgeText = "Not available in OpenTMF";
    const int content = ui::contentSettingFrom(hostInt(ui::keys::kContentScale, 0));
    const int menuSize = ui::menuSizeSettingFrom(hostInt(ui::keys::kMenuSize, 0));
    m.contentSetting = content;
    m.contentAuto = ui::contentAutoPct(g_monitorH);
    m.contentPct = content ? content : m.contentAuto;
    m.menuSizeSetting = menuSize;
    m.menuSizeAuto = ui::menuSizeAutoPct(g_monitorH);
    m.menuSizePct = menuSize ? menuSize : m.menuSizeAuto;
    m.layoutKey = "";
    m.layoutAllowed = true;
    m.widgetOpacity = std::max(20, std::min(100, hostInt(ui::keys::kWidgetOpacity, 65)));
    m.menuOpacity = std::max(50, std::min(100, hostInt(ui::keys::kMenuOpacity, 94)));
    m.iconStyle = hostInt(ui::keys::kIconStyle, 0) == 1 ? 1 : 0;
    m.theme = ui::theme();
    m.menuModeSetting = menuModeSetting();
    m.menuFullscreen = ui::menuFullscreen(m.menuModeSetting, m.theme);
    m.blur = hostInt(ui::keys::kBlur, 1) != 0;
    m.background = ui::backgroundFromSetting(hostInt(ui::keys::kBackground, ui::kBackgroundMedium));
    m.blurTex = blurOn() ? OTMF_TEX_MENU_BLUR : 0;
    m.hostPage = g_hostPage;
    return m;
}

const Row* rowOf(const std::string& id) {
    for (const Row& r : g_rows)
        if (r.id == id) return &r;
    return nullptr;
}

ui::Actions makeActions() {
    ui::Actions a;
    a.setPluginEnabled = [](const std::string& id, bool on) {
        const Row* r = rowOf(id);
        if (r && g_hooks.set_plugin_enabled) g_hooks.set_plugin_enabled(r->tag, on ? 1 : 0);
    };
    a.drawPluginPage = [](const std::string& id) {
        const Row* r = rowOf(id);
        if (r && r->hasMenu && g_hooks.draw_plugin_page) g_hooks.draw_plugin_page(r->tag);
        else if (r && r->status == static_cast<uint32_t>(ui::PluginStatus::On)) ImGui::TextDisabled("This mod has no settings.");
        else ImGui::TextDisabled("This mod is off (%s).", r && !r->statusText.empty() ? r->statusText.c_str() : "off");
    };
    a.drawHostPage = &drawHostPage;
    a.closeMenu = []() { g_menu = false; };
    a.drawPanelTab = [](const std::string& pluginId, const std::string& key) { ui::panelDrawTab(pluginId, key); };
    a.setDnd = [](bool on) { hostSetInt(ui::keys::kToastsDnd, on ? 1 : 0); };
    a.setHoldToasts = [](bool on) { hostSetInt(ui::keys::kToastsHold, on ? 1 : 0); };
    a.saveWindow = [](const std::string& id, float x, float y, float w, float h) {
        char buf[96];
        std::snprintf(buf, sizeof(buf), "%.0f,%.0f,%.0f,%.0f", x, y, w, h);
        hostSetString(std::string(ui::keys::kPluginWindowPrefix) + id, buf);
    };
    a.setMenuSize = [](int pct) {
        hostSetInt(ui::keys::kMenuSize, pct);
        g_reload = true;
    };
    a.setContentScale = [](int pct) {
        hostSetInt(ui::keys::kContentScale, pct ? std::max(80, std::min(125, pct)) : 0);
        g_reload = true;
    };
    a.toggleLayout = []() {
        g_layout = !g_layout;
        if (g_layout) g_menu = false;
    };
    a.setTheme = [](int theme) {
        hostSetInt(ui::keys::kTheme, ui::themeFromSetting(theme));
        hostSetInt(kThemePicked, 1);
        g_reload = true;
    };
    a.setMenuMode = [](int mode) {
        hostSetInt(ui::keys::kMenuMode, mode == ui::kMenuWindow ? ui::kMenuWindow : ui::kMenuFullscreen);
        g_reload = true;
    };
    a.setBlur = [](bool on) { hostSetInt(ui::keys::kBlur, on ? 1 : 0); };
    a.setBackground = [](int level) {
        level = ui::backgroundFromSetting(level);
        hostSetInt(ui::keys::kBackground, level);
        ui::setBackground(level);
    };
    a.setIconStyle = [](int style) { hostSetInt(ui::keys::kIconStyle, style == 1 ? 1 : 0); };
    a.setWidgetOpacity = [](int pct) {
        hostSetInt(ui::keys::kWidgetOpacity, std::max(20, std::min(100, pct)));
        g_reload = true;
    };
    a.setMenuOpacity = [](int pct) { hostSetInt(ui::keys::kMenuOpacity, std::max(50, std::min(100, pct))); };
    a.setWidgetShown = [](const std::string& pluginId, const std::string& key, bool show) { ui::panelSetWidgetShown(pluginId, key, show); };
    a.setBarEnabled = [](bool on) { hostSetInt(ui::keys::kBar, on ? 1 : 0); };
    return a;
}

// ---- panels glue
ui::PanelOwnerInfo ownerInfo(const ui::PanelOwner* o) {
    ui::PanelOwnerInfo i;
    if (const Owner* p = ownerOf(o)) {
        i.id = p->id;
        i.name = p->name;
        i.minW = p->minW;
        i.minH = p->minH;
        i.prefW = p->prefW;
        i.prefH = p->prefH;
    }
    return i;
}
ui::PanelOwnerState ownerState(const ui::PanelOwner* o) {
    const Owner* p = ownerOf(o);
    return p ? ui::PanelOwnerState{p->running, p->enabled, false} : ui::PanelOwnerState{};
}
bool callDraw(const ui::PanelOwner* o, HorizonPanelDrawFn fn, void* user) {
    const Owner* p = ownerOf(o);
    return otmf_call_cb(p ? p->id.c_str() : "", fn, user) != 0;
}
void crashed(ui::PanelOwner* o, const char* where) {
    const Owner* p = ownerOf(o);
    if (p && g_hooks.plugin_crashed) g_hooks.plugin_crashed(p->tag, where ? where : "a panel");
}

struct KeyName {
    const char* name;
    ImGuiKey key;
};
const KeyName kKeys[] = {
    {"Tab", ImGuiKey_Tab}, {"Left", ImGuiKey_LeftArrow}, {"Right", ImGuiKey_RightArrow}, {"Up", ImGuiKey_UpArrow},
    {"Down", ImGuiKey_DownArrow}, {"PageUp", ImGuiKey_PageUp}, {"PageDown", ImGuiKey_PageDown}, {"Home", ImGuiKey_Home},
    {"End", ImGuiKey_End}, {"Insert", ImGuiKey_Insert}, {"Delete", ImGuiKey_Delete}, {"Backspace", ImGuiKey_Backspace},
    {"Space", ImGuiKey_Space}, {"Enter", ImGuiKey_Enter}, {"Escape", ImGuiKey_Escape}, {"NumpadEnter", ImGuiKey_KeypadEnter},
    {"Ctrl", ImGuiKey_LeftCtrl}, {"Shift", ImGuiKey_LeftShift}, {"Alt", ImGuiKey_LeftAlt}, {"Super", ImGuiKey_LeftSuper},
    {"RightCtrl", ImGuiKey_RightCtrl}, {"RightShift", ImGuiKey_RightShift}, {"RightAlt", ImGuiKey_RightAlt},
    {"'", ImGuiKey_Apostrophe}, {",", ImGuiKey_Comma}, {"-", ImGuiKey_Minus}, {".", ImGuiKey_Period}, {"/", ImGuiKey_Slash},
    {";", ImGuiKey_Semicolon}, {"=", ImGuiKey_Equal}, {"[", ImGuiKey_LeftBracket}, {"\\", ImGuiKey_Backslash},
    {"]", ImGuiKey_RightBracket}, {"`", ImGuiKey_GraveAccent}, {"+", ImGuiKey_KeypadAdd}, {"#", ImGuiKey_Backslash},
    // the client's names (plugin_host.rs key_name)
    {"LeftArrow", ImGuiKey_LeftArrow}, {"RightArrow", ImGuiKey_RightArrow}, {"UpArrow", ImGuiKey_UpArrow},
    {"DownArrow", ImGuiKey_DownArrow}, {"LeftCtrl", ImGuiKey_LeftCtrl}, {"LeftShift", ImGuiKey_LeftShift},
    {"LeftAlt", ImGuiKey_LeftAlt}, {"Apostrophe", ImGuiKey_Apostrophe}, {"Comma", ImGuiKey_Comma}, {"Minus", ImGuiKey_Minus},
    {"Period", ImGuiKey_Period}, {"Slash", ImGuiKey_Slash}, {"Semicolon", ImGuiKey_Semicolon}, {"Equal", ImGuiKey_Equal},
    {"LeftBracket", ImGuiKey_LeftBracket}, {"RightBracket", ImGuiKey_RightBracket}, {"Backslash", ImGuiKey_Backslash},
    {"GraveAccent", ImGuiKey_GraveAccent},
};

ImGuiKey keyFromName(const char* n) {
    if (!n || !*n) return ImGuiKey_None;
    if (!n[1] && n[0] >= 'A' && n[0] <= 'Z') return static_cast<ImGuiKey>(ImGuiKey_A + (n[0] - 'A'));
    if (!n[1] && n[0] >= '0' && n[0] <= '9') return static_cast<ImGuiKey>(ImGuiKey_0 + (n[0] - '0'));
    if (n[0] == 'F' && n[1] >= '0' && n[1] <= '9') {
        const int f = std::atoi(n + 1);
        if (f >= 1 && f <= 24) return static_cast<ImGuiKey>(ImGuiKey_F1 + (f - 1));
    }
    if (std::strncmp(n, "Numpad", 6) == 0 && n[6] >= '0' && n[6] <= '9' && !n[7]) return static_cast<ImGuiKey>(ImGuiKey_Keypad0 + (n[6] - '0'));
    for (const KeyName& k : kKeys)
        if (std::strcmp(k.name, n) == 0) return k.key;
    return ImGuiKey_None;
}

} // namespace

extern "C" {

int32_t otmf_ui_init(const OtmfRustHooks* hooks) {
    if (g_ctx) return 1;
    g_hooks = *hooks;
    ImGui::SetAllocatorFunctions(&allocFn, &freeFn, nullptr);
    g_ctx = ImGui::CreateContext();
    ImGui::SetCurrentContext(g_ctx);
    ImGuiIO& io = ImGui::GetIO();
    io.IniFilename = nullptr;
    io.LogFilename = nullptr;
    io.ConfigFlags |= ImGuiConfigFlags_NoMouseCursorChange;
    io.BackendFlags |= ImGuiBackendFlags_RendererHasVtxOffset;
    io.BackendPlatformName = "opentmf";
    io.BackendRendererName = "opentmf-wgpu";
    // Plugin mistakes are repaired (otmf_call_draw), never asserted.
    io.ConfigErrorRecoveryEnableAssert = false;
    io.DisplaySize = ImVec2(1920, 1080);
    ImGuiPlatformIO& pio = ImGui::GetPlatformIO();
    pio.Platform_GetClipboardTextFn = &clipboardGet;
    pio.Platform_SetClipboardTextFn = &clipboardSet;

    ui::setProductLabel("OpenTMF");
    ui::setProductName("OpenTMF");
    ui::setBrand(&otmf::mark, "Powered by Horizon");
    ui::hostTheme() = otmf::look();
    ui::setBundledFontReader(&bundledFont);
    ui::setSystemFontResolver([](const char* f) { return systemFont(f); });
    ui::setBackground(ui::backgroundFromSetting(hostInt(ui::keys::kBackground, ui::kBackgroundMedium)));

    ui::PanelHost h;
    h.ownerInfo = &ownerInfo;
    h.ownerState = &ownerState;
    h.style = []() -> const HorizonStyle* { return &g_hs; };
    h.gameState = []() { return g_hooks.game_state ? static_cast<int>(g_hooks.game_state()) : 0; };
    h.layoutMode = []() { return g_layout; };
    h.setLayoutMode = [](bool on, const char*) { g_layout = on; };
    h.hostFlags = &hostFlagsAll;
    h.getString = &hostString;
    h.setString = &hostSetString;
    h.getInt = &hostInt;
    h.setInt = &hostSetInt;
    h.log = [](int level, const char* who, const char* text) {
        if (g_hooks.log) g_hooks.log(level, who ? who : "host", text ? text : "");
    };
    h.callDraw = &callDraw;
    h.crashed = &crashed;
    ui::setPanelHost(h);

    applyScale(1920.0f, 1080.0f, true);
    g_metrics.size = sizeof(OtmfUiMetrics);
    logLine(OTMF_LOG_INFO, "ImGui " IMGUI_VERSION " context and horizon-ui-core ready");
    return 1;
}

void otmf_ui_save_all(void) {
    if (g_ctx) ui::panelsSaveAll();
}

void* otmf_ui_context(void) { return g_ctx; }
int32_t otmf_ui_imgui_version(void) { return IMGUI_VERSION_NUM; }
void otmf_ui_allocators(void** a, void** f, void** user) {
    if (a) *a = reinterpret_cast<void*>(&allocFn);
    if (f) *f = reinterpret_cast<void*>(&freeFn);
    if (user) *user = nullptr;
}
uint32_t otmf_ui_imgui_layout(uint32_t* out, uint32_t count) {
    const uint32_t mine[] = {sizeof(ImGuiIO), sizeof(ImGuiStyle), sizeof(ImVec2), sizeof(ImVec4), sizeof(ImDrawVert),
                             sizeof(ImDrawIdx), sizeof(ImTextureID), sizeof(ImDrawList), sizeof(ImDrawCmd), sizeof(ImFont),
                             sizeof(ImFontGlyph), sizeof(ImWchar), sizeof(ImGuiTableSortSpecs)};
    const uint32_t known = static_cast<uint32_t>(sizeof(mine) / sizeof(mine[0]));
    for (uint32_t i = 0; out && i < count && i < known; i++) out[i] = mine[i];
    return known;
}
const OtmfStyle* otmf_ui_style(void) { return &g_style; }
const OtmfUiMetrics* otmf_ui_metrics(void) { return &g_metrics; }
int32_t otmf_ui_current_view(void) { return g_view; }
uint32_t otmf_ui_host_flags(void) { return hostFlagsAll(); }
int32_t otmf_ui_menu_open(void) { return g_menu ? 1 : 0; }

void* otmf_owner_new(const char* id, const char* name, uint64_t tag) {
    Owner* o = new Owner();
    o->id = id ? id : "";
    o->name = name ? name : o->id;
    o->tag = tag;
    g_owners.push_back(o);
    return o;
}
void otmf_owner_set_ui(void* owner, float min_w, float min_h, float pref_w, float pref_h) {
    Owner* o = static_cast<Owner*>(owner);
    if (!o) return;
    o->minW = min_w;
    o->minH = min_h;
    o->prefW = pref_w;
    o->prefH = pref_h;
}
void otmf_owner_state(void* owner, int32_t running, int32_t enabled) {
    Owner* o = static_cast<Owner*>(owner);
    if (!o) return;
    o->running = running != 0;
    o->enabled = enabled != 0;
}
void otmf_owner_set_flag(void* owner, uint32_t flag, int32_t on) {
    Owner* o = static_cast<Owner*>(owner);
    if (!o) return;
    flag &= OTMF_HOST_FLAG_CAPTURE | OTMF_HOST_FLAG_PHOTO;
    o->hostFlags = on ? (o->hostFlags | flag) : (o->hostFlags & ~flag);
}
void otmf_owner_remove(void* owner) {
    if (owner && g_ctx) ui::panelsRemoveOwner(asOwner(static_cast<Owner*>(owner)));
}

int32_t otmf_panel_register(void* owner, const OtmfPanelDef* d) {
    if (!owner || !d || !g_ctx) return OTMF_ERR_INVALID_ARG;
    HorizonPanelDef h = {};
    h.size = sizeof(h);
    h.key = OTMF_HAS(OtmfPanelDef, d, key) ? d->key : nullptr;
    h.title = OTMF_HAS(OtmfPanelDef, d, title) ? d->title : nullptr;
    h.icon = OTMF_HAS(OtmfPanelDef, d, icon) ? d->icon : 0;
    // PER_VIEW (0x400) is not known to horizon-ui-core 1.0.0: the panel is drawn once, for view 0
    h.flags = OTMF_HAS(OtmfPanelDef, d, flags) ? (d->flags & 0x3ffu) : 0;
    h.draw = OTMF_HAS(OtmfPanelDef, d, draw) ? d->draw : nullptr;
    h.user = OTMF_HAS(OtmfPanelDef, d, user) ? d->user : nullptr;
    if (OTMF_HAS(OtmfPanelDef, d, default_h)) {
        h.default_x = d->default_x;
        h.default_y = d->default_y;
        h.default_w = d->default_w;
        h.default_h = d->default_h;
    }
    h.default_bg = OTMF_HAS(OtmfPanelDef, d, default_bg) ? d->default_bg : 0;
    if (!h.key || !h.draw) return OTMF_ERR_INVALID_ARG;
    return ui::panelRegister(asOwner(static_cast<Owner*>(owner)), &h);
}
void otmf_panel_unregister(void* owner, const char* key) {
    if (owner && key && g_ctx) ui::panelUnregister(asOwner(static_cast<Owner*>(owner)), key);
}
int32_t otmf_panel_visible(void* owner, const char* key) {
    return owner && key && g_ctx ? ui::panelVisible(asOwner(static_cast<Owner*>(owner)), key) : 0;
}
int32_t otmf_panels_suspend(void* by, const char* plugin_id, const char* key_prefix, int32_t on) {
    if (!by || !plugin_id || !g_ctx) return OTMF_ERR_INVALID_ARG;
    ui::panelsSuspend(asOwner(static_cast<Owner*>(by)), plugin_id, key_prefix ? key_prefix : "", on != 0);
    return OTMF_OK;
}
int32_t otmf_ui_open_page(const char* plugin_id, const char* panel_key) {
    if (!plugin_id || !g_ctx) return OTMF_ERR_INVALID_ARG;
    ui::showPluginPage(plugin_id);
    if (panel_key) ui::selectPanelTab(plugin_id, panel_key);
    g_menu = true;
    return OTMF_OK;
}
int32_t otmf_ui_select_panel(const char* plugin_id, const char* panel_key) {
    if (!plugin_id || !g_ctx) return OTMF_ERR_INVALID_ARG;
    ui::selectPanelTab(plugin_id, panel_key ? panel_key : "");
    return OTMF_OK;
}

void otmf_toast(const char* owner, const OtmfToast* t, int32_t answer) {
    if (!t) return;
    ToastItem it;
    it.owner = owner ? owner : "host";
    it.kind = OTMF_HAS(OtmfToast, t, kind) ? t->kind : OTMF_TOAST_INFO;
    it.title = OTMF_HAS(OtmfToast, t, title) && t->title ? t->title : "";
    it.text = OTMF_HAS(OtmfToast, t, text) && t->text ? t->text : "";
    it.icon = OTMF_HAS(OtmfToast, t, icon) ? t->icon : 0;
    it.durationMs = OTMF_HAS(OtmfToast, t, duration_ms) ? t->duration_ms : 0;
    it.important = OTMF_HAS(OtmfToast, t, flags) && (t->flags & OTMF_TOAST_IMPORTANT);
    if (answer && hostInt(ui::keys::kToastsDnd, 0) == 0) it.important = true;
    std::lock_guard<std::mutex> lk(g_toastLock);
    g_toasts.push(std::move(it));
}

void otmf_ui_log_line(int32_t level, const char* text) {
    std::lock_guard<std::mutex> lk(g_logLock);
    g_log.push_back(ui::LogLine{level, text ? text : ""});
    if (g_log.size() > 500) g_log.erase(g_log.begin(), g_log.begin() + 100);
}

void otmf_ui_set_plugins(const OtmfUiPluginRow* rows, uint32_t count) {
    g_rows.clear();
    for (uint32_t i = 0; rows && i < count; i++) {
        const OtmfUiPluginRow& r = rows[i];
        Row w;
        w.tag = r.tag;
        w.id = r.id ? r.id : "";
        w.name = r.name ? r.name : w.id;
        w.version = r.version ? r.version : "";
        w.author = r.author ? r.author : "";
        w.description = r.description ? r.description : "";
        w.statusText = r.status_text ? r.status_text : "";
        w.status = r.status;
        w.enabled = r.enabled != 0;
        w.hasMenu = r.has_menu != 0;
        w.live = r.live_toggle != 0;
        g_rows.push_back(w);
    }
}

void otmf_ui_set_host_page(const char* name, const OtmfUiHostRow* rows, uint32_t count) {
    g_hostPage = name ? name : "";
    g_hostRows.clear();
    int focus = -1;
    for (uint32_t i = 0; rows && i < count; i++) {
        const OtmfUiHostRow& r = rows[i];
        HostRow w;
        w.label = r.label ? r.label : "";
        w.value = r.value ? r.value : "";
        w.status = r.status ? r.status : "";
        w.kind = r.kind;
        w.on = r.on != 0;
        w.enabled = r.enabled != 0;
        w.sub = r.sub != 0;
        w.focus = r.focus != 0;
        w.picture = r.picture;
        if (w.focus) focus = static_cast<int>(i);
        g_hostRows.push_back(w);
    }
    if (focus < 0) g_hostFocus = -1;
    const std::string top = g_hostRows.empty() ? "" : g_hostRows[0].label;
    g_hostTop |= top != g_hostTitle;
    g_hostTitle = top;
}
int32_t otmf_ui_take_host_click(uint32_t* row, int32_t* step) {
    if (g_hostClicks.empty()) return 0;
    *row = g_hostClicks.front().first;
    *step = g_hostClicks.front().second;
    g_hostClicks.pop_front();
    return 1;
}
void otmf_ui_show_page(const char* page) { ui::showPage(page); }

void otmf_ui_set_text(const char* id, const char* text) { ui::setText(id, text); }

void otmf_ui_set_info(const char* host_version, const char* menu_key, const char* log_path, int32_t safe_mode) {
    g_hostVersion = host_version ? host_version : "";
    g_menuKey = menu_key ? menu_key : "";
    g_logPath = log_path ? log_path : "";
    g_safeMode = safe_mode != 0;
}

int32_t otmf_ui_frame_begin(const OtmfUiFrameIn* in) {
    g_frameRan = false;
    g_drawn = false;
    if (!g_ctx || !in) return 0;
    ImGui::SetCurrentContext(g_ctx);
    ImGuiIO& io = ImGui::GetIO();
    const float w = std::max(1.0f, in->display_w), h = std::max(1.0f, in->display_h);
    if (in->monitor_h > 0.0f) g_monitorH = in->monitor_h;
    applyScale(w, h, g_reload);
    g_reload = false;

    g_metrics.size = sizeof(OtmfUiMetrics);
    g_metrics.scale = g_scale;
    const int content = ui::contentSettingFrom(hostInt(ui::keys::kContentScale, 0));
    g_metrics.content_scale = static_cast<float>(content ? content : ui::contentAutoPct(g_monitorH)) / 100.0f;
    g_metrics.display_w = w;
    g_metrics.display_h = h;
    const ui::MenuMetrics& mm = ui::menuMetrics();
    g_metrics.menu_w = mm.menuW;
    g_metrics.menu_h = mm.menuH;
    g_metrics.page_w = mm.pageW;
    g_metrics.page_h = mm.pageH;
    g_metrics.dpi_scale = in->dpi_scale;
    g_metrics.view_count = std::max(1, std::min(4, in->view_count));
    g_metrics.view_x = in->view_count > 0 ? in->views[0][0] : 0.0f;
    g_metrics.view_y = in->view_count > 0 ? in->views[0][1] : 0.0f;
    g_metrics.view_w = in->view_count > 0 ? in->views[0][2] : w;
    g_metrics.view_h = in->view_count > 0 ? in->views[0][3] : h;
    g_metrics.touch = in->touch ? 1u : 0u;

    const double dtMs = static_cast<double>(std::max(0.0001f, in->dt)) * 1000.0;
    bool toasts;
    {
        std::lock_guard<std::mutex> lk(g_toastLock);
        ToastConditions c;
        c.hidden = (hostFlagsAll() & (OTMF_HOST_FLAG_CAPTURE | OTMF_HOST_FLAG_PHOTO)) != 0;
        c.dnd = hostInt(ui::keys::kToastsDnd, 0) != 0;
        c.driving = in->driving != 0;
        c.holdWhileDriving = hostInt(ui::keys::kToastsHold, 1) != 0;
        g_toasts.step(dtMs, c);
        toasts = !c.hidden && !g_toasts.visible().empty();
    }
    const bool capture = (hostFlagsAll() & (OTMF_HOST_FLAG_CAPTURE | OTMF_HOST_FLAG_PHOTO)) != 0;
    const bool barEnabled = g_menuAllowed && hostInt(ui::keys::kBar, 1) != 0;
    const bool top = barEnabled && !capture && in->focused && io.MousePos.y >= 0.0f && io.MousePos.y <= 2.0f &&
                     io.MousePos.x >= 0.0f && io.MousePos.x < w;
    g_captureKeys = in->capture_keys != 0;
    const bool need = g_menu || g_layout || g_barShown || top || ui::panelsWantFrame(g_menu) || ui::anyPluginWindowOpen() ||
                      in->overlays || g_captureKeys || toasts || !g_photoStatus.empty();
    static bool idle = true;
    if (!need) {
        io.ClearEventsQueue();
        if (!idle) io.ClearInputKeys(); // a release queued after the last frame is dropped above
        idle = true;
        ui::panelsBeginFrame();
        g_barShown = g_pluginWinShown = false;
        g_flags = 0;
        return 0;
    }
    idle = false;
    io.DisplaySize = ImVec2(w, h);
    io.DisplayFramebufferScale = ImVec2(1.0f, 1.0f);
    io.DeltaTime = std::max(0.0001f, in->dt);
    ImGui::NewFrame();
    io.MouseDrawCursor = g_menu || g_layout || g_barShown || g_pluginWinShown || g_captureKeys;
    const int wo = std::max(20, std::min(100, hostInt(ui::keys::kWidgetOpacity, 65)));
    g_style.widget_alpha = g_hs.widget_alpha = static_cast<float>(wo) / 65.0f;
    g_style.menu_flags = g_hs.menu_flags = (ui::menuFullscreen(menuModeSetting(), ui::theme()) ? OTMF_MENU_FULLSCREEN : 0u) |
                                           (hostInt(ui::keys::kBlur, 1) ? OTMF_MENU_BLUR : 0u);
    g_style.menu_tint.a = g_hs.menu_tint.a = ui::tokens().menuTint.a;
    const bool blur = blurOn(), ready = blurReady();
    g_style.menu_blur = ready ? OTMF_TEX_MENU_BLUR : 0;
    g_style.menu_blur_w = ready ? g_blurW : 0.0f;
    g_style.menu_blur_h = ready ? g_blurH : 0.0f;
    g_hs.menu_blur = reinterpret_cast<void*>(static_cast<uintptr_t>(blur ? OTMF_TEX_MENU_BLUR : 0));
    g_hs.menu_blur_w = blur ? g_blurW : 0.0f;
    g_hs.menu_blur_h = blur ? g_blurH : 0.0f;
    g_frameRan = true;
    g_flags = 0;
    if (top) g_flags |= 0x100u; // remembered for frame_end
    return 1;
}

void otmf_ui_set_hud_rects(const OtmfHudRect* rects, int32_t count) {
    static_assert(sizeof(ui::HudRect) == sizeof(OtmfHudRect) && offsetof(ui::HudRect, x) == offsetof(OtmfHudRect, x) &&
                  offsetof(ui::HudRect, w) == offsetof(OtmfHudRect, w) && offsetof(ui::HudRect, kind) == offsetof(OtmfHudRect, kind));
    ui::panelsSetHudRects(reinterpret_cast<const ui::HudRect*>(rects), count);
}

void otmf_ui_frame_end(void) {
    if (!g_ctx || !g_frameRan) return;
    ImGuiIO& io = ImGui::GetIO();
    const bool top = (g_flags & 0x100u) != 0;
    const bool capture = (hostFlagsAll() & (OTMF_HOST_FLAG_CAPTURE | OTMF_HOST_FLAG_PHOTO)) != 0;
    const int gameState = g_hooks.game_state ? g_hooks.game_state() : 0;
    const bool racing = gameState == OTMF_STATE_SOLO_RACE || gameState == OTMF_STATE_END_RACE;
    ui::panelsBeginFrame();
    ui::PanelsFrame pf;
    pf.layout = g_layout;
    pf.iconsClickable = !racing;
    bool panels = false;
    if (!g_menu && !capture) panels = ui::panelsDrawWindows(pf);
    if (g_layout) ui::panelsDrawLayout();
    const ui::Model model = buildModel(gameState);
    static const ui::Actions actions = makeActions();
    bool openMenu = false;
    g_hostDrawn = false;
    const bool barEnabled = g_menuAllowed && hostInt(ui::keys::kBar, 1) != 0;
    g_barShown = barEnabled && !capture && !g_layout ? ui::drawBar(model, actions, top, g_menu, &openMenu) : false;
    if (openMenu) g_menu = true;
    if (g_menu) {
        bool open = true;
        ui::drawMenu(model, actions, &open);
        if (!open) g_menu = false;
        pf.menuOpen = true;
        panels = ui::panelsDrawWindows(pf) || panels;
    }
    g_pluginWinShown = capture ? false : ui::drawPluginWindows(model, actions);
    if (!g_photoStatus.empty()) {
        // TMVS overlay.cpp:1054-1064: photo mode's line, top left. Never in the photos: they are the game's image.
        ImGui::SetNextWindowPos(ImVec2(16.0f * g_scale, 16.0f * g_scale));
        ImGui::SetNextWindowBgAlpha(0.55f);
        ImGui::Begin("##photo", nullptr,
                     ImGuiWindowFlags_NoDecoration | ImGuiWindowFlags_AlwaysAutoResize | ImGuiWindowFlags_NoInputs | ImGuiWindowFlags_NoNav |
                         ImGuiWindowFlags_NoFocusOnAppearing | ImGuiWindowFlags_NoSavedSettings);
        // Deviation: wrapped before a panel at the right edge (267 wide, 16 from the edge) instead of running into it.
        const float left = 16.0f * g_scale + ImGui::GetStyle().WindowPadding.x;
        ImGui::PushTextWrapPos(std::max(ImGui::GetIO().DisplaySize.x - 291.0f * g_scale - left, 200.0f * g_scale));
        ImGui::TextUnformatted(g_photoStatus.c_str());
        ImGui::PopTextWrapPos();
        ImGui::End();
    }
    {
        std::vector<ui::ToastView> views;
        {
            std::lock_guard<std::mutex> lk(g_toastLock);
            if (!capture)
                for (const auto& t : g_toasts.visible())
                    views.push_back(ui::ToastView{t.owner, t.title, t.text, t.kind, t.icon, ToastQueue::alpha(t)});
        }
        // In a small window the top right corner is the menu's, with its close button.
        if (!views.empty()) ui::drawToasts(views, g_menu);
    }
    (void)panels;
    ImGui::EndFrame();
    ImGui::Render();
    g_drawn = ImGui::GetDrawData() && ImGui::GetDrawData()->TotalVtxCount > 0;
    g_flags = (g_menu ? OTMF_UI_MENU : 0u) | (g_layout ? OTMF_UI_LAYOUT : 0u) | (io.WantCaptureMouse ? OTMF_UI_WANT_MOUSE : 0u) |
              (io.WantCaptureKeyboard ? OTMF_UI_WANT_KEYS : 0u) | (io.WantTextInput ? OTMF_UI_WANT_TEXT : 0u) |
              (g_menu && g_hostDrawn ? OTMF_UI_HOST_PAGE : 0u) | (g_drawn ? OTMF_UI_DRAWN : 0u) | (g_barShown ? OTMF_UI_BAR : 0u) |
              ((g_menu || g_layout || g_barShown || g_pluginWinShown || g_captureKeys) ? OTMF_UI_OWN_CURSOR : 0u);
    g_frameRan = false;
}

uint32_t otmf_ui_flags(void) {
    uint32_t f = g_flags & ~0x100u;
    if (g_menu) f |= OTMF_UI_MENU;
    return f;
}
void otmf_ui_set_menu(int32_t open) {
    g_menu = open != 0;
    if (g_menu) g_layout = false;
}
void otmf_ui_allow_menu(int32_t on) { g_menuAllowed = on != 0; }
void otmf_ui_set_view(int32_t view) { g_view = view; }
void otmf_ui_set_photo_status(const char* text) { g_photoStatus = text ? text : ""; }
void otmf_ui_set_photo_mode(int32_t on) { g_photoMode = on != 0; }
void otmf_ui_set_icon(const char* id, uint64_t texture) {
    if (id) ui::setIcon(id, texture);
}
void otmf_ui_set_blur(float w, float h) {
    g_blurW = w;
    g_blurH = h;
}
int32_t otmf_ui_blur_on(void) { return g_ctx && blurOn() ? 1 : 0; }

// Touch screens (spec 5.2): the finger arrives as mouse events with ImGuiMouseSource_TouchScreen, as in Dear ImGui's
// own Android backend (imgui_impl_android.cpp).
static void mouseSource() {
    if (g_metrics.touch) ImGui::GetIO().AddMouseSourceEvent(ImGuiMouseSource_TouchScreen);
}
void otmf_io_mouse_pos(float x, float y) {
    if (!g_ctx) return;
    mouseSource();
    ImGui::GetIO().AddMousePosEvent(x, y);
}
void otmf_io_mouse_button(int32_t b, int32_t down) {
    if (!g_ctx || b < 0 || b >= ImGuiMouseButton_COUNT) return;
    mouseSource();
    ImGui::GetIO().AddMouseButtonEvent(b, down != 0);
}
void otmf_io_wheel(float x, float y) {
    if (g_ctx) ImGui::GetIO().AddMouseWheelEvent(x, y);
}
int32_t otmf_io_key(const char* name, int32_t down) {
    if (!g_ctx) return 0;
    const ImGuiKey k = keyFromName(name);
    if (k == ImGuiKey_None) return 0;
    ImGui::GetIO().AddKeyEvent(k, down != 0);
    return 1;
}
void otmf_io_mods(int32_t ctrl, int32_t shift, int32_t alt, int32_t super_key) {
    if (!g_ctx) return;
    ImGuiIO& io = ImGui::GetIO();
    io.AddKeyEvent(ImGuiMod_Ctrl, ctrl != 0);
    io.AddKeyEvent(ImGuiMod_Shift, shift != 0);
    io.AddKeyEvent(ImGuiMod_Alt, alt != 0);
    io.AddKeyEvent(ImGuiMod_Super, super_key != 0);
}
void otmf_io_char(uint32_t c) {
    if (g_ctx) ImGui::GetIO().AddInputCharacter(c);
}
void otmf_io_focus(int32_t focused) {
    if (g_ctx) ImGui::GetIO().AddFocusEvent(focused != 0);
}

uint32_t otmf_draw_list_count(void) {
    if (!g_ctx || !g_drawn) return 0;
    const ImDrawData* d = ImGui::GetDrawData();
    return d && d->Valid ? static_cast<uint32_t>(d->CmdListsCount) : 0;
}
void otmf_draw_list(uint32_t list, const void** vtx, uint32_t* vtx_count, const uint16_t** idx, uint32_t* idx_count,
                    uint32_t* cmd_count) {
    const ImDrawList* l = ImGui::GetDrawData()->CmdLists[static_cast<int>(list)];
    *vtx = l->VtxBuffer.Data;
    *vtx_count = static_cast<uint32_t>(l->VtxBuffer.Size);
    *idx = l->IdxBuffer.Data;
    *idx_count = static_cast<uint32_t>(l->IdxBuffer.Size);
    *cmd_count = static_cast<uint32_t>(l->CmdBuffer.Size);
}
void otmf_draw_cmd(uint32_t list, uint32_t cmd, OtmfDrawCmd* out) {
    const ImDrawData* d = ImGui::GetDrawData();
    const ImDrawCmd& c = d->CmdLists[static_cast<int>(list)]->CmdBuffer[static_cast<int>(cmd)];
    out->clip[0] = c.ClipRect.x - d->DisplayPos.x;
    out->clip[1] = c.ClipRect.y - d->DisplayPos.y;
    out->clip[2] = c.ClipRect.z - d->DisplayPos.x;
    out->clip[3] = c.ClipRect.w - d->DisplayPos.y;
    out->texture = static_cast<uint64_t>(c.GetTexID());
    out->vtx_offset = c.VtxOffset;
    out->idx_offset = c.IdxOffset;
    // user callbacks (ImDrawCallback_ResetRenderState or a plugin's own) are not run by this renderer
    out->elem_count = c.UserCallback ? 0u : c.ElemCount;
}

int32_t otmf_take_texture(uint64_t id, const unsigned char** rgba, int32_t* w, int32_t* h) {
    if (!g_ctx) return 0;
    unsigned char* px = nullptr;
    int tw = 0, th = 0;
    if (id == OTMF_TEX_ATLAS) {
        if (!g_atlasDirty) return 0;
        ImGui::GetIO().Fonts->GetTexDataAsRGBA32(&px, &tw, &th);
        g_atlasDirty = false;
    } else if (id == OTMF_TEX_GAME_FONT) {
        if (!g_gameFontDirty || !g_gameAtlas) return 0;
        g_gameAtlas->GetTexDataAsRGBA32(&px, &tw, &th);
        g_gameFontDirty = false;
    } else {
        return 0;
    }
    *rgba = px;
    *w = tw;
    *h = th;
    return px ? 1 : 0;
}

int32_t otmf_ui_set_game_font(const void* dds, uint32_t len, const char** why) {
    static const char* none = "";
    if (why) *why = none;
    if (!g_ctx || !dds) return 0;
    ImFont* font = nullptr;
    const char* reason = "not built";
    const std::string bytes(static_cast<const char*>(dds), len);
    ImFontAtlas* atlas = gamefont::buildAtlas(bytes, &font, &reason);
    if (!atlas) {
        if (why) *why = reason;
        return 0;
    }
    atlas->SetTexID(static_cast<ImTextureID>(OTMF_TEX_GAME_FONT));
    g_gameAtlas = atlas;
    g_gameFontDirty = true;
    g_style.font_game = font;
    g_style.font_game_size = static_cast<float>(gamefont::kLine);
    return 1;
}

uint32_t otmf_abi_layout(uint32_t* out, uint32_t count) {
#define L(T, F) static_cast<uint32_t>(offsetof(T, F))
    const uint32_t v[] = {
        sizeof(OtmfMapInfo), L(OtmfMapInfo, play_mode), L(OtmfMapInfo, comments),
        sizeof(OtmfEvent), L(OtmfEvent, map), L(OtmfEvent, speed_kmh),
        sizeof(OtmfCarState), L(OtmfCarState, stunt_score),
        sizeof(OtmfGhostInfo), L(OtmfGhostInfo, source),
        sizeof(OtmfGameInfo), L(OtmfGameInfo, environments),
        sizeof(OtmfPanelDef), L(OtmfPanelDef, draw), L(OtmfPanelDef, default_bg),
        sizeof(OtmfToast), L(OtmfToast, flags),
        sizeof(OtmfStyle), L(OtmfStyle, card), L(OtmfStyle, font_game_size),
        sizeof(OtmfUiMetrics), L(OtmfUiMetrics, touch),
        sizeof(OtmfHttpRequest), sizeof(OtmfHttpResponse), sizeof(OtmfFrameInfo), L(OtmfFrameInfo, width),
        sizeof(OtmfHostApi), L(OtmfHostApi, log), L(OtmfHostApi, imgui_context), L(OtmfHostApi, game_info),
        L(OtmfHostApi, subscribe), L(OtmfHostApi, play_map_file), L(OtmfHostApi, register_hotkey),
        L(OtmfHostApi, menu_open), L(OtmfHostApi, http_request), L(OtmfHostApi, shader_set_float),
        L(OtmfHostApi, disable_self), L(OtmfHostApi, shader_set_look), L(OtmfHostApi, shader_get_look),
        L(OtmfHostApi, capture_keyboard), L(OtmfHostApi, get_hud_rects), L(OtmfHostApi, set_map_comments),
        sizeof(OtmfHudRect), L(OtmfHudRect, kind),
        sizeof(OtmfPluginInfo), L(OtmfPluginInfo, description),
        sizeof(OtmfPluginCallbacks), L(OtmfPluginCallbacks, on_frame),
        sizeof(OtmfVideoFrame), sizeof(OtmfMenuEntry),
        L(OtmfHostApi, capture_view), L(OtmfHostApi, gpu_times),
        sizeof(OtmfViewImage), L(OtmfViewImage, rgba), sizeof(OtmfGpuPassTime), sizeof(OtmfGpuTimes), L(OtmfGpuTimes, total_ms),
        L(OtmfHostApi, shader_host_key_known), L(OtmfHostApi, get_mod_packs), sizeof(OtmfModPack), L(OtmfModPack, path),
        L(OtmfHostApi, photo_get_state), L(OtmfHostApi, photo_set), sizeof(OtmfPhotoState), L(OtmfPhotoState, view_x),
        L(OtmfPhotoState, split_look),
        L(OtmfHostApi, clips_get_state), L(OtmfHostApi, clips_save), sizeof(OtmfClipsState), L(OtmfClipsState, now_s),
        L(OtmfClipsState, buffer_bytes), L(OtmfClipsState, sounds), L(OtmfClipsState, folder),
        sizeof(OtmfClipSaved), L(OtmfClipSaved, seconds), L(OtmfClipSaved, bytes),
    };
#undef L
    const uint32_t n = static_cast<uint32_t>(sizeof(v) / sizeof(v[0]));
    for (uint32_t i = 0; out && i < count && i < n; i++) out[i] = v[i];
    return n;
}

} // extern "C"
