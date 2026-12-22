/* A hybrid package (spec 8.4) that drives its look through the ABI 1.1 calls; tests/shader.rs calls the exports. */
#include <stddef.h>

#include "opentmf_plugin.h"

static const OtmfHostApi* g_host;

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, OTMF_ABI_MINOR, "hybrid", "Hybrid", "1.0.0",
                                     OTMF_CAP_SHADER, 0, "test", "shader_set_look / shader_get_look"};

OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    (void)out;
    g_host = host;
    return 0;
}

OTMF_EXPORT int32_t otmf_test_set_look(const char* look, const char* level) {
    if (!OTMF_HAS(OtmfHostApi, g_host, shader_set_look)) return 99;
    return g_host->shader_set_look(g_host->plugin, look, level);
}

OTMF_EXPORT int32_t otmf_test_get_look(char* look, size_t look_size, char* level, size_t level_size, int32_t* auto_look) {
    if (!OTMF_HAS(OtmfHostApi, g_host, shader_get_look)) return 99;
    return g_host->shader_get_look(g_host->plugin, look, look_size, level, level_size, auto_look);
}
