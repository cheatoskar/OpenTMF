/* Reads and sets the comments of the editor's map (ABI 1.1). tests/comments.rs calls the exports; in a client run the
 * hotkey Ctrl+F9 puts a tag before the comments, as TMVS' "Set as Author's Shader" does, and logs what the map has. */
#include <stdio.h>
#include <string.h>

#include "opentmf_plugin.h"

static const OtmfHostApi* g_host;
static char g_seen[256];

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, OTMF_ABI_MINOR, "mapcomments", "Map comments", "1.0.0",
                                     OTMF_CAP_GAME_EVENTS | OTMF_CAP_GAME_CONTROL, 0, "test", "set_map_comments"};

OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

OTMF_EXPORT int32_t otmf_test_set(const char* text) { return g_host->set_map_comments(g_host->plugin, text); }

OTMF_EXPORT const char* otmf_test_get(void) {
    const OtmfMapInfo* m = g_host->current_map(g_host->plugin);
    return m ? m->comments : NULL;
}

static void tag(void* user) {
    char text[512];
    const char* now = otmf_test_get();
    (void)user;
    snprintf(text, sizeof(text), "[TAG]%s%s", now && now[0] ? " " : "", now ? now : "");
    snprintf(g_seen, sizeof(g_seen), "set_map_comments -> %d", (int)otmf_test_set(text));
    g_host->log(g_host->plugin, OTMF_LOG_INFO, g_seen);
}

static void frame(const OtmfFrameInfo* f) {
    static char last[256] = "?";
    char line[320];
    const OtmfMapInfo* m = g_host->current_map(g_host->plugin);
    (void)f;
    snprintf(line, sizeof(line), "state %d map \"%s\" (%s, %s) comments \"%.120s\"", (int)g_host->get_game_state(),
             m ? m->name : "-", m ? m->environment : "", m ? m->mood : "", m ? m->comments : "-");
    if (strncmp(line, last, sizeof(last) - 1) == 0) return;
    snprintf(last, sizeof(last), "%s", line);
    g_host->log(g_host->plugin, OTMF_LOG_INFO, line);
}

OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    OtmfPluginCallbacks mine;
    if (!OTMF_HAS(OtmfHostApi, host, set_map_comments)) return 1;
    g_host = host;
    memset(&mine, 0, sizeof(mine));
    mine.size = sizeof(mine);
    mine.on_frame = &frame;
    otmf_fill_callbacks(out, &mine);
    host->register_hotkey(host->plugin, "tag", "Tag the map", "Ctrl+F9", &tag, NULL);
    return 0;
}
