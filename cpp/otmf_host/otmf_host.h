/* otmf_host.h - the C++ half of OpenTMF's plugin host (Dear ImGui context, horizon-ui-core platform layer, guarded
 * calls into plugins) as a C API for the Rust half (crates/tmf-plugins/src/ffi.rs mirrors it). Not a plugin header. */
#ifndef OTMF_HOST_H
#define OTMF_HOST_H

#include <stdint.h>

#include "opentmf_plugin.h"

#ifdef __cplusplus
extern "C" {
#endif

/* Set once by Rust before otmf_ui_init. All are called on the main thread except log. */
typedef struct OtmfRustHooks {
    /* host.json: returns the full length (snprintf style) or -1 when the key is missing */
    int32_t (*host_get_string)(const char* key, char* out, uint32_t cap);
    void (*host_set_string)(const char* key, const char* value);
    int32_t (*host_get_int)(const char* key, int32_t fallback);
    void (*host_set_int)(const char* key, int32_t value);
    void (*log)(int32_t level, const char* owner, const char* text);
    int32_t (*game_state)(void);
    /* bytes of a bundled font (Barlow, Lucide) by file name; 0 when unknown. The bytes live as long as the process. */
    int32_t (*bundled_font)(const char* file, const void** data, int32_t* size);
    /* full path of a system font or "" (returns the full length) */
    int32_t (*system_font)(const char* file, char* out, uint32_t cap);
    int32_t (*clipboard_get)(char* out, uint32_t cap);
    void (*clipboard_set)(const char* text);
    /* the plugin menu's plugin page and switch */
    void (*draw_plugin_page)(uint64_t tag);
    void (*set_plugin_enabled)(uint64_t tag, int32_t on);
    /* a panel's draw failed (crash, exception): the plugin is switched off */
    void (*plugin_crashed)(uint64_t tag, const char* where);
} OtmfRustHooks;

int32_t otmf_ui_init(const OtmfRustHooks* hooks);
void otmf_ui_save_all(void);

/* host table entries (OtmfHostApi) */
void* otmf_ui_context(void);
int32_t otmf_ui_imgui_version(void);
void otmf_ui_allocators(void** alloc_fn, void** free_fn, void** user_data);
uint32_t otmf_ui_imgui_layout(uint32_t* out, uint32_t count);
const OtmfStyle* otmf_ui_style(void);
const OtmfUiMetrics* otmf_ui_metrics(void);
int32_t otmf_ui_current_view(void);
uint32_t otmf_ui_host_flags(void);
int32_t otmf_ui_menu_open(void);

/* plugins as panel owners; tag is Rust's handle */
void* otmf_owner_new(const char* id, const char* name, uint64_t tag);
/* plugin.json "ui": own window minimum and preferred size, px at scale 1 */
void otmf_owner_set_ui(void* owner, float min_w, float min_h, float pref_w, float pref_h);
void otmf_owner_state(void* owner, int32_t running, int32_t enabled);
void otmf_owner_set_flag(void* owner, uint32_t flag, int32_t on);
void otmf_owner_remove(void* owner);
int32_t otmf_panel_register(void* owner, const OtmfPanelDef* def);
void otmf_panel_unregister(void* owner, const char* key);
int32_t otmf_panel_visible(void* owner, const char* key);
int32_t otmf_panels_suspend(void* by, const char* plugin_id, const char* key_prefix, int32_t on);
int32_t otmf_ui_open_page(const char* plugin_id, const char* panel_key);
int32_t otmf_ui_select_panel(const char* plugin_id, const char* panel_key);
/* any thread */
/* answer: reply to something the player just did in the menu, shown during a run too (not with "Do not disturb") */
void otmf_toast(const char* owner, const OtmfToast* toast, int32_t answer);
void otmf_ui_log_line(int32_t level, const char* text);

/* one row of the plugin menu's list */
typedef struct OtmfUiPluginRow {
    uint64_t tag;
    const char* id;
    const char* name;
    const char* version;
    const char* author;
    const char* description;
    const char* status_text;
    uint32_t status;            /* horizon::ui::PluginStatus */
    int32_t enabled, has_menu, live_toggle;
} OtmfUiPluginRow;
void otmf_ui_set_plugins(const OtmfUiPluginRow* rows, uint32_t count);
/* the client's own page of the plugin menu (tab before the plugins); an empty name takes it away */
#define OTMF_HOST_ROW_HEADING 0
#define OTMF_HOST_ROW_SWITCH  1 /* on */
#define OTMF_HOST_ROW_CHOICE  2 /* value between two arrows */
#define OTMF_HOST_ROW_BUTTON  3 /* value is the button's text */
#define OTMF_HOST_ROW_NOTE    4 /* label only */
#define OTMF_HOST_ROW_TILE    5 /* a switch as a large tile with a picture, side by side with its neighbours */
#define OTMF_HOST_ROW_PACKAGE 6 /* a flat one with the icon of plugin `value`; a click beside the switch is step 2 */
#define OTMF_HOST_ROW_KEYS    7 /* value is one key or combination per line, those of a gamepad after a tab */
typedef struct OtmfUiHostRow {
    const char* label;
    const char* value;
    const char* status;         /* dim line under the label */
    int32_t kind, on, enabled;
    int32_t sub;                /* a setting of the row above: indented */
    int32_t focus;              /* the row the controller is on */
    uint64_t picture;           /* texture of a tile, 16:9; 0: not there yet */
} OtmfUiHostRow;
void otmf_ui_set_host_page(const char* name, const OtmfUiHostRow* rows, uint32_t count);
/* the next click on that page: 1 and the row with the direction (-1 left arrow, 2 beside a flat tile's switch, else 1) */
int32_t otmf_ui_take_host_click(uint32_t* row, int32_t* step);
/* "host" (that page), "general", "hotkeys", "log", "about" */
void otmf_ui_show_page(const char* page);
/* the player's word for one of the menu's own (horizon-ui-core `tr`) */
void otmf_ui_set_text(const char* id, const char* text);
void otmf_ui_set_info(const char* host_version, const char* menu_key, const char* log_path, int32_t safe_mode);

/* frame */
typedef struct OtmfUiFrameIn {
    float display_w, display_h;
    float monitor_h;
    float dpi_scale;
    float dt;
    int32_t focused;
    int32_t touch;
    int32_t driving;            /* a run is going (toasts are held back) */
    int32_t overlays;           /* a plugin draws in draw_overlay this frame */
    int32_t capture_keys;       /* a plugin holds capture_keyboard */
    int32_t view_count;
    float views[4][4];          /* x, y, w, h of each split-screen view */
} OtmfUiFrameIn;

#define OTMF_UI_MENU         0x01u
#define OTMF_UI_LAYOUT       0x02u
#define OTMF_UI_WANT_MOUSE   0x04u
#define OTMF_UI_WANT_KEYS    0x08u
#define OTMF_UI_WANT_TEXT    0x10u
#define OTMF_UI_DRAWN        0x20u /* the last frame produced draw data */
#define OTMF_UI_OWN_CURSOR   0x40u /* ImGui draws the pointer (menu, layout, bar, a free plugin window, capture_keyboard) */
#define OTMF_UI_BAR          0x80u
#define OTMF_UI_HOST_PAGE    0x200u /* the open menu shows the client's own page */

/* 1 when an ImGui frame runs (NewFrame done; plugins may draw until otmf_ui_frame_end) */
int32_t otmf_ui_frame_begin(const OtmfUiFrameIn* in);
/* what get_hud_rects reports; plugin widgets at their default place keep off it. Between frame_begin and frame_end. */
void otmf_ui_set_hud_rects(const OtmfHudRect* rects, int32_t count);
void otmf_ui_frame_end(void);
uint32_t otmf_ui_flags(void);
void otmf_ui_set_menu(int32_t open);
/* 0: no bar, and with it no way to open the menu by mouse. */
void otmf_ui_allow_menu(int32_t on);
void otmf_ui_set_view(int32_t view);
/* size of the client's OTMF_TEX_MENU_BLUR for the coming frame, 0 = it has none */
/* The picture of plugin `id` in the plugin menu. */
void otmf_ui_set_icon(const char* id, uint64_t texture);
void otmf_ui_set_blur(float w, float h);
/* 1 while the open menu gets that copy (Blur on) */
int32_t otmf_ui_blur_on(void);

/* input (window pixels) */
void otmf_io_mouse_pos(float x, float y);
void otmf_io_mouse_button(int32_t button, int32_t down);
void otmf_io_wheel(float x, float y);
/* key by OpenTMF key name ("A", "F5", "Insert", "Left", "Enter"...); returns 1 when ImGui knows the key */
int32_t otmf_io_key(const char* name, int32_t down);
void otmf_io_mods(int32_t ctrl, int32_t shift, int32_t alt, int32_t super_key);
void otmf_io_char(uint32_t c);
void otmf_io_focus(int32_t focused);

/* draw data of the last frame */
typedef struct OtmfDrawCmd {
    float clip[4];              /* x1, y1, x2, y2 in window pixels */
    uint64_t texture;
    uint32_t vtx_offset, idx_offset, elem_count;
} OtmfDrawCmd;
uint32_t otmf_draw_list_count(void);
void otmf_draw_list(uint32_t list, const void** vtx, uint32_t* vtx_count, const uint16_t** idx, uint32_t* idx_count,
                    uint32_t* cmd_count);
void otmf_draw_cmd(uint32_t list, uint32_t cmd, OtmfDrawCmd* out);

/* textures the C++ side owns: 1 = main atlas, 2 = game font. Returns 1 when the pixels changed since the last call. */
#define OTMF_TEX_ATLAS     1u
#define OTMF_TEX_GAME_FONT 2u
/* The client's blurred copy of the frame (menu glass), never uploaded through otmf_take_texture. */
#define OTMF_TEX_MENU_BLUR 3u
int32_t otmf_take_texture(uint64_t id, const unsigned char** rgba, int32_t* w, int32_t* h);
/* United_00.dds bytes; 1 when accepted, else 0 and *why */
int32_t otmf_ui_set_game_font(const void* dds, uint32_t len, const char** why);

/* guarded calls into a plugin (Windows: SEH; elsewhere the crash marker names the plugin). 1 = returned normally,
 * 0 = crashed. The draw variants also repair ImGui's stacks after a crash or an unbalanced push. */
int32_t otmf_crash_marker_open(const char* path);
int32_t otmf_call_info(const char* id, OtmfPluginInfoFn fn, const OtmfPluginInfo** out);
int32_t otmf_call_init(const char* id, OtmfPluginInitFn fn, const OtmfHostApi* host, OtmfPluginCallbacks* out,
                       int32_t* result);
int32_t otmf_call_void(const char* id, void (*fn)(void));
int32_t otmf_call_i32(const char* id, void (*fn)(int32_t), int32_t value);
int32_t otmf_call_event(const char* id, void (*fn)(const OtmfEvent*), const OtmfEvent* e);
int32_t otmf_call_frame(const char* id, void (*fn)(const OtmfFrameInfo*), const OtmfFrameInfo* f);
int32_t otmf_call_cb(const char* id, OtmfCallback fn, void* user);
int32_t otmf_call_draw(const char* id, void (*fn)(void));
int32_t otmf_call_http(const char* id, OtmfHttpCallback fn, void* user, const OtmfHttpResponse* r);
int32_t otmf_call_view_image(const char* id, OtmfViewImageCallback fn, void* user, const OtmfViewImage* image);
int32_t otmf_call_clip_saved(const char* id, OtmfClipSavedCallback fn, void* user, const OtmfClipSaved* clip);

/* sizeof/offsetof of the ABI structs as this C compiler sees them (layout test) */
uint32_t otmf_abi_layout(uint32_t* out, uint32_t count);

#ifdef __cplusplus
}
#endif

#endif
