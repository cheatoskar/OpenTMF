/* shader_host_key_known and get_mod_packs of ABI 1.1, called by tests/modlist.rs. */
#include <stdio.h>
#include <string.h>

#include "opentmf_plugin.h"

static const OtmfHostApi* g_host;
static char g_text[2048];

/* In the client: what the host lists, one line each. */
static void log_mods(void) {
    static OtmfModPack m[64];
    int32_t n = g_host->get_mod_packs(g_host->plugin, m, 64), i;
    for (i = 0; i < n && i < 64; i++) {
        snprintf(g_text, sizeof g_text, "mod %d/%d: %s | %s | %s", (int)i + 1, (int)n, m[i].environment, m[i].file, m[i].path);
        g_host->log(g_host->plugin, OTMF_LOG_INFO, g_text);
    }
}

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, OTMF_ABI_MINOR, "modlist", "Mod list", "1.0.0",
                                     OTMF_CAP_SHADER, 0, "test", "get_mod_packs"};

OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    OtmfPluginCallbacks mine = {0};
    if (!OTMF_HAS(OtmfHostApi, host, shader_host_key_known) || !OTMF_HAS(OtmfHostApi, host, get_mod_packs)) return 1;
    g_host = host;
    mine.size = sizeof(mine);
    otmf_fill_callbacks(out, &mine);
    log_mods();
    return 0;
}

OTMF_EXPORT int32_t otmf_test_known(const char* key) { return g_host->shader_host_key_known(g_host->plugin, key); }

/* "<count>|<environment>,<file>,<path>|..." with an array of `capacity` (at most 8); untouched elements are left out. */
OTMF_EXPORT const char* otmf_test_mods(int32_t capacity) {
    OtmfModPack m[8];
    int32_t n, i;
    size_t at;
    memset(m, 0, sizeof m);
    n = g_host->get_mod_packs(g_host->plugin, capacity ? m : NULL, capacity);
    at = (size_t)snprintf(g_text, sizeof g_text, "%d", (int)n);
    for (i = 0; i < 8; i++)
        if (m[i].file) at += (size_t)snprintf(g_text + at, sizeof g_text - at, "|%s,%s,%s", m[i].environment, m[i].file, m[i].path);
    return g_text;
}
