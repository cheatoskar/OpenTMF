/* A second holder of capture_keyboard, without ImGui: MAP_LOADED takes the keyboard, RESPAWN disables the plugin,
 * CHECKPOINT crashes it (Windows). */
#include "opentmf_plugin.h"

static const OtmfHostApi* g_host;
static volatile int* g_null;

static void on_event(const OtmfEvent* e) {
    if (e->type == OTMF_EVENT_MAP_LOADED) g_host->capture_keyboard(g_host->plugin, 1);
    if (e->type == OTMF_EVENT_CHECKPOINT) *g_null = 1;
    if (e->type == OTMF_EVENT_RESPAWN) g_host->disable_self(g_host->plugin, "gave up on purpose");
}

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, OTMF_ABI_MINOR, "keyholder", "Key holder", "1.0.0",
                                     OTMF_CAP_OVERLAY | OTMF_CAP_GAME_EVENTS, 0, "test", "holds the keyboard"};

OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    OtmfPluginCallbacks mine = {0};
    g_host = host;
    mine.size = sizeof(mine);
    mine.on_event = &on_event;
    otmf_fill_callbacks(out, &mine);
    host->subscribe(host->plugin, 0xfffffffeu);
    return 0;
}

OTMF_EXPORT int32_t otmf_test_capture(int32_t on) { return g_host->capture_keyboard(g_host->plugin, on); }
