/* End-to-end check for the real client (TMF_PLUGIN_SCRIPT runs): logs every event, calls save_replay on FINISH and
 * logs the car's steer/gas/brake while a run is watched (game state REPLAY), so the log shows
 *   - FINISH before RACE_END and REPLAY_SAVED with its path and source,
 *   - inputs arriving while the result screen plays the run again. */
#include <stdio.h>

#include "opentmf_plugin.h"

static const OtmfHostApi* g_host;
static int g_last_logged = -1000;
static int g_nonzero;

static void say(const char* text) { g_host->log(g_host->plugin, OTMF_LOG_INFO, text); }

static void on_event(const OtmfEvent* e) {
    char line[700];
    snprintf(line, sizeof line, "event %u state %u time %d path \"%s\" source \"%s\"", e->type, e->game_state, e->time_ms,
             e->path ? e->path : "", e->source ? e->source : "");
    say(line);
    if (e->type == OTMF_EVENT_FINISH) {
        OtmfResult r = g_host->save_replay(g_host->plugin, "savetest");
        snprintf(line, sizeof line, "save_replay -> %d", (int)r);
        say(line);
    }
}

static void on_frame(const OtmfFrameInfo* frame) {
    OtmfCarState c = {sizeof(OtmfCarState)};
    char line[200];
    (void)frame;
    if (g_host->get_game_state() != OTMF_STATE_REPLAY) return;
    if (g_host->get_car_state(g_host->plugin, OTMF_CAR_FOLLOWED, &c) != OTMF_OK) return;
    if (c.steer != 0.0f || c.gas != 0.0f || c.brake != 0.0f) g_nonzero++;
    if (c.race_time_ms - g_last_logged < 1000 && c.race_time_ms >= g_last_logged) return;
    g_last_logged = c.race_time_ms;
    snprintf(line, sizeof line, "watch time %d steer %.2f gas %.2f brake %.2f nonzero %d", c.race_time_ms, c.steer, c.gas,
             c.brake, g_nonzero);
    say(line);
}

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, 0, "savetest", "Save test", "1.0.0",
                                     OTMF_CAP_GAME_EVENTS | OTMF_CAP_GAME_CONTROL | OTMF_CAP_FRAME, 0, "test", "save_replay on finish"};

OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    OtmfPluginCallbacks mine = {0};
    g_host = host;
    mine.size = sizeof(mine);
    mine.on_event = on_event;
    mine.on_frame = on_frame;
    otmf_fill_callbacks(out, &mine);
    host->subscribe_ex(host->plugin, OTMF_EVENTS_ALL, 0);
    return 0;
}
