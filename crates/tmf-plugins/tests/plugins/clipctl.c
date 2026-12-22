/* clips_get_state and clips_save of ABI 1.1, called by tests/clips.rs. */
#include <string.h>

#include "opentmf_plugin.h"

static const OtmfHostApi* g_host;
static int32_t g_calls;
static OtmfClipSaved g_last;
static char g_path[512], g_message[256];

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, OTMF_ABI_MINOR, "clipctl", "Clip control", "1.0.0",
                                     OTMF_CAP_SHADER, 0, "test", "clips_save"};

OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    OtmfPluginCallbacks mine = {0};
    if (!OTMF_HAS(OtmfHostApi, host, clips_get_state) || !OTMF_HAS(OtmfHostApi, host, clips_save)) return 1;
    g_host = host;
    host->set_int(host->plugin, "Clips.Enabled", 1);
    mine.size = sizeof(mine);
    otmf_fill_callbacks(out, &mine);
    return 0;
}

static void on_saved(void* user, const OtmfClipSaved* clip) {
    if (user != &g_calls) return;
    g_calls++;
    g_last = *clip;
    strncpy(g_path, clip->path, sizeof g_path - 1);
    strncpy(g_message, clip->message, sizeof g_message - 1);
    g_last.path = g_path;
    g_last.message = g_message;
}

OTMF_EXPORT int32_t otmf_test_state(OtmfClipsState* out) { return g_host->clips_get_state(g_host->plugin, out); }

OTMF_EXPORT int32_t otmf_test_save(double from_s, double to_s, const char* name) {
    return g_host->clips_save(g_host->plugin, from_s, to_s, name, on_saved, &g_calls);
}

OTMF_EXPORT int32_t otmf_test_last(OtmfClipSaved* out) {
    *out = g_last;
    return g_calls;
}
