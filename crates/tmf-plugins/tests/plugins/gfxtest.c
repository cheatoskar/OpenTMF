/* capture_view and gpu_times of ABI 1.1. tests/gfx.rs calls the exports. In the client the plugin's menu page asks for
 * both: one picture (written as <data>/view.ppm) per opened page, and the GPU times while the page is open (logged). */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "opentmf_plugin.h"

static const OtmfHostApi* g_host;
static int g_calls, g_frame, g_asked, g_logged = -1000, g_wait_from = -1;
static OtmfResult g_result = 99;
static uint32_t g_w, g_h, g_row;
static unsigned char g_first[4];
static char g_times[8192];

static void say(const char* text) { g_host->log(g_host->plugin, OTMF_LOG_INFO, text); }

static void write_ppm(const OtmfViewImage* i) {
    char path[1024];
    FILE* f;
    uint32_t x, y;
    snprintf(path, sizeof path, "%sview.ppm", g_host->data_folder(g_host->plugin));
    f = fopen(path, "wb");
    if (!f) return;
    fprintf(f, "P6 %u %u 255\n", i->width, i->height);
    for (y = 0; y < i->height; y++) {
        const unsigned char* p = (const unsigned char*)i->rgba + (size_t)y * i->row_bytes;
        for (x = 0; x < i->width; x++) fwrite(p + 4 * x, 1, 3, f);
    }
    fclose(f);
}

static void on_view(void* user, const OtmfViewImage* i) {
    char line[200];
    g_calls++;
    g_result = i->result;
    g_w = i->width;
    g_h = i->height;
    g_row = i->row_bytes;
    if (i->rgba) memcpy(g_first, i->rgba, 4);
    snprintf(line, sizeof line, "view image: result %d, %ux%u, row %u, after %d frames", (int)i->result, i->width, i->height,
             i->row_bytes, g_wait_from < 0 ? -1 : g_frame - g_wait_from);
    say(line);
    if (user && i->rgba) write_ppm(i);
}

static const char* times_text(void) {
    OtmfGpuTimes t = {sizeof(OtmfGpuTimes)};
    OtmfResult r = g_host->gpu_times(g_host->plugin, &t);
    size_t n = (size_t)snprintf(g_times, sizeof g_times, "%d total %.3f", (int)r, r == OTMF_OK ? t.total_ms : 0.0f);
    uint32_t k;
    for (k = 0; r == OTMF_OK && k < t.count && n < sizeof g_times - 200; k++)
        n += (size_t)snprintf(g_times + n, 200, " | %s %.3f", t.passes[k].name, t.passes[k].ms);
    return g_times;
}

static void draw_menu(void) {
    if (!g_asked) {
        char line[100];
        OtmfResult r = g_host->capture_view(g_host->plugin, 640, 360, on_view, &g_asked);
        g_asked = 1;
        g_wait_from = g_frame;
        snprintf(line, sizeof line, "capture_view -> %d", (int)r);
        say(line);
    }
    times_text();
    if (g_frame - g_logged > 200) {
        char* p = g_times;
        g_logged = g_frame;
        while (*p) { /* the log cuts long lines */
            char part[1500];
            size_t n = strlen(p) < sizeof part - 1 ? strlen(p) : sizeof part - 1;
            memcpy(part, p, n);
            part[n] = 0;
            say(part);
            p += n;
        }
    }
}

static void on_frame(const OtmfFrameInfo* f) {
    (void)f;
    g_frame++;
}

static const OtmfPluginInfo kInfo = {sizeof(OtmfPluginInfo), OTMF_ABI, OTMF_ABI_MINOR, "gfxtest", "Gfx test", "1.0.0",
                                     OTMF_CAP_MENU | OTMF_CAP_FRAME, 0, "test", "capture_view / gpu_times"};

OTMF_EXPORT const OtmfPluginInfo* otmf_plugin_info(void) { return &kInfo; }

OTMF_EXPORT int32_t otmf_plugin_init(const OtmfHostApi* host, OtmfPluginCallbacks* out) {
    OtmfPluginCallbacks mine = {0};
    if (!OTMF_HAS(OtmfHostApi, host, gpu_times)) return 1;
    g_host = host;
    mine.size = sizeof(mine);
    mine.draw_menu = draw_menu;
    mine.on_frame = on_frame;
    otmf_fill_callbacks(out, &mine);
    return 0;
}

OTMF_EXPORT int32_t otmf_test_capture(uint32_t w, uint32_t h, int32_t with_cb) {
    return g_host->capture_view(g_host->plugin, w, h, with_cb ? on_view : NULL, NULL);
}

/* calls, result, width, height, row_bytes, first pixel */
OTMF_EXPORT void otmf_test_view(int32_t out[6]) {
    out[0] = g_calls;
    out[1] = g_result;
    out[2] = (int32_t)g_w;
    out[3] = (int32_t)g_h;
    out[4] = (int32_t)g_row;
    memcpy(&out[5], g_first, 4);
}

OTMF_EXPORT const char* otmf_test_times(void) { return times_text(); }
