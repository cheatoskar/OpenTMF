// The UI scale rule of the Horizon menu, its widgets and plugin pages. Every host that uses horizon-ui-core calls
// this instead of computing its own, so the same screen gives the same sizes. Pure arithmetic, no ImGui.
//
//   base    = clamp(H / 1080, 1, 2), H = the height of the monitor the game is on (not the window)
//   content = ui.content_scale in percent (80..125); 0 or anything else = auto: 90 at H >= 1440, else 100
//   user    = base x content / 100
//   scale   = fitScale(user, window w, window h, menu share): smaller when the menu would not fit the window,
//             never below min(0.8, user); steps of 0.05. Menu share: 95 % when the menu is fullscreen, else
//             ui.menu_size (60/70/80/90; auto 85, 80 at H >= 1440); windows under 1000x700 get 96 %.
#pragma once

namespace horizon {
namespace ui {

float baseScaleFor(float monitorH);
int contentAutoPct(float monitorH);
int menuSizeAutoPct(float monitorH);
// host.json values: ui.content_scale (80..125, else 0 = auto) and ui.menu_size (60, 70, 80, 90, else 0 = auto).
int contentSettingFrom(int stored);
int menuSizeSettingFrom(int stored);

struct DisplayScale {
    float base = 1.0f;    // from the monitor height
    int contentPct = 100; // in use (the setting or auto)
    int menuPct = 85;     // the window menu's size in use (the setting or auto)
    float user = 1.0f;    // base x content
    float scale = 1.0f;   // fitted to the window: HorizonStyle.scale, ui_metrics.scale, the fonts' size
};

// The whole rule. contentSetting/menuSizeSetting: the raw host.json values (0 = auto). windowW/H <= 0 (minimised):
// scale = user.
DisplayScale displayScale(float monitorH, float windowW, float windowH, int contentSetting, int menuSizeSetting,
                          bool menuFullscreen);

} // namespace ui
} // namespace horizon
