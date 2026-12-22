/* Misbehaves on purpose: an access violation in on_event (CHECKPOINT), disable_self on RESPAWN. */
#include "opentmf_plugin.h"

static const OtmfHostApi* g_host;
static volatile int* g_null;
static int g_calls;

static void on_event(const OtmfEvent* e) {
    g_calls++;
    if (e->type == OTMF_EVENT_CHECKPOINT) *g_null = 1;
    if (e->type == OTMF_EVENT_RESPAWN) g_host->disable_self(g_host->plugin, "gave up on purpose");
}

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, 0, "crasher", "Crasher", "1.0.0",
                                     OTMF_CAP_GAME_EVENTS, 0, "test", "crashes on purpose"};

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

OTMF_EXPORT int32_t otmf_test_calls(void) { return g_calls; }
