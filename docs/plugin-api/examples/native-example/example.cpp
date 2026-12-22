// Example plugin for OpenTMF's native ABI v1: a widget with the car's speed, gear and race time, a settings page in the
// plugin menu, a toast at start, and one log line per checkpoint. Built with its own static Dear ImGui 1.91.5 like
// every real plugin (opentmf_imgui.h attaches it to the host's context).
//
//   Windows: cl /LD /O2 /MT /EHsc /std:c++17 /DOTMF_PLUGIN_BUILD /I<imgui> /I<docs/plugin-api> example.cpp <imgui *.cpp>
//   Linux:   c++ -shared -fPIC -O2 -std=c++17 -fvisibility=hidden -DOTMF_PLUGIN_BUILD -I... example.cpp <imgui *.cpp>
//            -static-libstdc++ -Wl,--exclude-libs,ALL -Wl,-Bsymbolic
// Install: <data>/plugins/otmf-example/ with plugin.json and the library.
#include <cstdio>

#include "imgui.h"
#include "opentmf_imgui.h"

namespace {

const OtmfHostApi* g_host = nullptr;
OtmfPluginHandle g_me = nullptr;
bool g_ui = false;
int g_checkpoints = 0;
int g_events = 0;

void logf(int level, const char* fmt, int a, int b, float c) {
    char line[256];
    std::snprintf(line, sizeof(line), fmt, a, b, c);
    g_host->log(g_me, level, line);
}

void drawWidget(void*) {
    OtmfCarState car = {};
    car.size = sizeof(car);
    if (g_host->get_car_state(g_me, OTMF_CAR_FOLLOWED, &car) != OTMF_OK || !(car.flags & OTMF_CAR_VALID)) {
        ImGui::TextUnformatted("No car");
        return;
    }
    const int t = car.race_time_ms < 0 ? 0 : car.race_time_ms;
    ImGui::Text("%3.0f km/h  gear %d", car.speed_kmh, car.gear);
    ImGui::Text("%d:%02d.%02d  CP %d", t / 60000, (t / 1000) % 60, (t / 10) % 100, car.checkpoints_passed);
}

void drawMenu() {
    if (!g_ui) return;
    ImGui::TextUnformatted("OpenTMF example plugin");
    ImGui::Text("Checkpoints this session: %d", g_checkpoints);
    ImGui::Text("Events received: %d", g_events);
    int n = g_host->get_int(g_me, "opened", 0);
    ImGui::Text("Settings page opened %d times", n);
    if (ImGui::Button("Count")) g_host->set_int(g_me, "opened", n + 1);
}

void onEvent(const OtmfEvent* e) {
    g_events++;
    if (e->type == OTMF_EVENT_CHECKPOINT) {
        g_checkpoints++;
        logf(OTMF_LOG_INFO, "checkpoint %d at %d ms, %.0f km/h", e->checkpoint_index, e->time_ms,
             OTMF_HAS(OtmfEvent, e, speed_kmh) ? e->speed_kmh : -1.0f);
    } else if (e->type == OTMF_EVENT_FINISH) {
        logf(OTMF_LOG_INFO, "finish %d ms, %d respawns, %.0f km/h", e->time_ms, e->respawns, e->speed_kmh);
    } else if (e->type == OTMF_EVENT_MAP_LOADED && e->map) {
        char line[256];
        std::snprintf(line, sizeof(line), "map loaded: %s (%s)", e->map->name, e->map->environment);
        g_host->log(g_me, OTMF_LOG_INFO, line);
    }
}

void shutdown() { g_host->log(g_me, OTMF_LOG_INFO, "shutdown"); }

const OtmfPluginInfo kInfo = {
    sizeof(OtmfPluginInfo), OTMF_ABI, OTMF_ABI_MINOR, "otmf-example", "Example", "1.0.0",
    OTMF_CAP_MENU | OTMF_CAP_OVERLAY | OTMF_CAP_GAME_EVENTS, OTMF_FLAG_LIVE_TOGGLE, "OpenTMF",
    "Speed widget, a toast and checkpoint log lines: the smallest plugin that uses every part of ABI v1 a UI plugin needs."};

} // namespace

extern "C" OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

extern "C" OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    if (!host || host->abi != OTMF_ABI) return 1;
    g_host = host;
    g_me = host->plugin;
    g_ui = otmf_imgui_attach(host);
    if (!g_ui) host->log(g_me, OTMF_LOG_WARN, "ImGui attach failed: no UI");

    OtmfPluginCallbacks mine = {};
    mine.size = sizeof(mine);
    mine.shutdown = &shutdown;
    mine.on_event = &onEvent;
    mine.draw_menu = &drawMenu;
    otmf_fill_callbacks(out, &mine);

    host->subscribe_ex(g_me, OTMF_EVENTS_ALL, 0);
    if (g_ui) {
        OtmfPanelDef p = {};
        p.size = sizeof(p);
        p.key = "speed";
        p.title = "Speed";
        p.flags = OTMF_PANEL_HUD;
        p.draw = &drawWidget;
        p.default_x = 0.02f;
        p.default_y = 0.30f;
        if (host->register_panel(g_me, &p) != OTMF_OK) host->log(g_me, OTMF_LOG_WARN, "panel not registered");
    }
    OtmfToast t = {};
    t.size = sizeof(t);
    t.kind = OTMF_TOAST_OK;
    t.title = "Example plugin";
    t.text = "Loaded: speed widget on, checkpoints go to the log.";
    host->notify(g_me, &t);
    host->log(g_me, OTMF_LOG_INFO, g_ui ? "init done, ImGui attached" : "init done");
    return 0;
}
