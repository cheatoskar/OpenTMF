/* photo_get_state and photo_set of ABI 1.1, called by tests/photo.rs. */
#include "opentmf_plugin.h"

static const OtmfHostApi* g_host;

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, OTMF_ABI_MINOR, "photoctl", "Photo control", "1.0.0",
                                     OTMF_CAP_SHADER, 0, "test", "photo_set"};

OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    OtmfPluginCallbacks mine = {0};
    if (!OTMF_HAS(OtmfHostApi, host, photo_get_state) || !OTMF_HAS(OtmfHostApi, host, photo_set)) return 1;
    g_host = host;
    mine.size = sizeof(mine);
    otmf_fill_callbacks(out, &mine);
    return 0;
}

OTMF_EXPORT int32_t otmf_test_state(OtmfPhotoState* out) { return g_host->photo_get_state(g_host->plugin, out); }

OTMF_EXPORT int32_t otmf_test_set(uint32_t what, float value, const char* text) {
    return g_host->photo_set(g_host->plugin, what, value, text);
}
