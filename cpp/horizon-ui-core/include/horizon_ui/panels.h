// Panels (Horizon ABI minor 2): pieces of a plugin's UI that the host places, as tabs on the plugin's page or in their
// own windows (widgets), with snapping, layout mode, anchors and the per-panel options. See panels.cpp.
//
// The host connects it once with setPanelHost: who owns a panel (its plugin, opaque here), the settings file, the
// game state, the log and a guarded call into the plugin's draw function. Everything else is Dear ImGui.
#pragma once

#include <cstdint>
#include <string>
#include <vector>

#include "horizon_plugin.h"
#include "horizon_ui/hud_place.h"
#include "horizon_ui/ui.h"

namespace horizon {
namespace ui {

// The host's plugin object. Never dereferenced here; only passed back to PanelHost.
struct PanelOwner;

struct PanelOwnerInfo {
    std::string id;          // plugin id, part of the settings keys (panel.<id>.<key>)
    std::string name;        // shown in layout mode and tooltips
    float minW = 480, minH = 320, prefW = 820, prefH = 560; // plugin.json "ui": its own window, px at scale 1
};

struct PanelOwnerState {
    bool running = false;    // loaded and not crashed
    bool enabled = false;    // switched on
    bool gated = false;      // blocked right now (online for a solo-only plugin, Competition Patch run)
};

struct PanelHost {
    PanelOwnerInfo (*ownerInfo)(const PanelOwner* owner) = nullptr;   // read once per panel, at register
    PanelOwnerState (*ownerState)(const PanelOwner* owner) = nullptr; // read every frame
    const HorizonStyle* (*style)() = nullptr;      // the host's style (scale is changed for a moment while drawing)
    int (*gameState)() = nullptr;                  // HORIZON_STATE_*
    bool (*layoutMode)() = nullptr;                // "Edit layout" is on
    void (*setLayoutMode)(bool on, const char* why) = nullptr; // the layout bar's Done button (on = false)
    uint32_t (*hostFlags)() = nullptr;             // OR of every running plugin's set_host_flag bits
    std::string (*getString)(const std::string& key, const std::string& fallback) = nullptr; // host.json
    void (*setString)(const std::string& key, const std::string& value) = nullptr;
    int (*getInt)(const std::string& key, int fallback) = nullptr;
    void (*setInt)(const std::string& key, int value) = nullptr;
    void (*log)(int level, const char* ownerId, const char* text) = nullptr; // ownerId "host" for the host's lines
    // Calls the panel's draw function; false when it failed (crash or exception). The host repairs ImGui's stacks then.
    bool (*callDraw)(const PanelOwner* owner, HorizonPanelDrawFn fn, void* user) = nullptr;
    void (*crashed)(PanelOwner* owner, const char* where) = nullptr; // switch the plugin off after a failed draw
};
void setPanelHost(const PanelHost& host);

HorizonResult panelRegister(PanelOwner* owner, const HorizonPanelDef* def);
void panelUnregister(PanelOwner* owner, const char* key);
void panelsRemoveOwner(PanelOwner* owner);
int32_t panelVisible(PanelOwner* owner, const char* key);

// ABI minor 5: by hides the widgets of plugin pluginId whose keys start with keyPrefix ("" all) while by runs
// and is on; on = false takes its request back. Not saved.
void panelsSuspend(PanelOwner* by, const std::string& pluginId, const std::string& keyPrefix, bool on);

std::vector<PanelView> panelViews(const std::string& pluginId);
// The widget switch in a plugin page's header: shows the widget at its place or hides it (back to a tab).
void panelSetWidgetShown(const std::string& pluginId, const std::string& key, bool show);
std::string panelTabLabel(const PanelView& v); // icon (if the font has it) + title
void panelDrawTab(const std::string& pluginId, const std::string& key);

// What the windows may do this frame.
struct PanelsFrame {
    bool menuOpen = false;       // the Horizon menu is open: windows have title bars and can be moved
    bool layout = false;         // layout mode: windows take no input, panelsDrawLayout draws the frames
    bool iconsClickable = false; // minimised widgets' edge icons take a click (menu, layout mode or not racing)
};

// The areas the game's own display uses now, in window pixels (copied; valid until the next call). Call it before
// panelsDrawWindows, every frame or when they change; count 0 = none. HUD widgets that still are at their default place
// move to the nearest free place, and back once that has been free for a second (5 s when the list is empty: a pause);
// one without room stays. Widgets the player moved stay where they are. Small changes do not move anything, and nothing
// moves while the menu or layout mode is open. Never called (Horizon Client): every widget as before.
void panelsSetHudRects(const HudRect* rects, int count);

void panelsBeginFrame();
bool panelsWantFrame(bool menuOpen);           // a window or a minimised widget's icon has to be drawn
bool panelsDrawWindows(const PanelsFrame& f);  // true: at least one window was drawn
// ABI 1.13: the widgets chosen for a video's frames or photos (kind HORIZON_VIDEO_*), drawn into the current (the video
// frame's) ImGui context, whose display is screenW x screenH: the game window's height, the picture's aspect. Each at its
// place there (its anchor), as on screen but without input. Returns how many were drawn.
int panelsDrawVideo(uint32_t kind, float screenW, float screenH);
// Layout mode: the frames (move, resize, minimise, hide) over every widget and the bar at the top.
void panelsDrawLayout();
// Every widget back to its slot, normal size, not minimised.
void panelsResetLayout();
// Writes every placed window's entry (with its anchor) into the host settings: before the setup is copied or
// exported.
void panelsSaveAll();

// For test programs: where a panel's window was in the last frame. out[0..5]: x, y, width, height of its window,
// then the place it keeps (x, y; -1 not placed). 1 drawn in the last frame, 0 not, -1 unknown panel.
int panelTestInfo(const std::string& pluginId, const std::string& key, float out[6]);

} // namespace ui
} // namespace horizon
