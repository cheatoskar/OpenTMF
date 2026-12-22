#include "horizon_ui/scale.h"

#include <algorithm>

#include "horizon_ui/ui.h" // fitScale

namespace horizon {
namespace ui {

float baseScaleFor(float monitorH) { return std::clamp(monitorH / 1080.0f, 1.0f, 2.0f); }
int contentAutoPct(float monitorH) { return monitorH >= 1440.0f ? 90 : 100; }
int menuSizeAutoPct(float monitorH) { return monitorH >= 1440.0f ? 80 : 85; }
int contentSettingFrom(int v) { return v >= 80 && v <= 125 ? v : 0; }
int menuSizeSettingFrom(int v) { return v == 60 || v == 70 || v == 80 || v == 90 ? v : 0; }

DisplayScale displayScale(float monitorH, float windowW, float windowH, int contentSetting, int menuSizeSetting,
                          bool menuFullscreen) {
    DisplayScale d;
    d.base = baseScaleFor(monitorH);
    const int c = contentSettingFrom(contentSetting);
    const int m = menuSizeSettingFrom(menuSizeSetting);
    d.contentPct = c ? c : contentAutoPct(monitorH);
    d.menuPct = m ? m : menuSizeAutoPct(monitorH);
    d.user = d.base * static_cast<float>(d.contentPct) / 100.0f;
    d.scale = windowW > 0.0f && windowH > 0.0f ? fitScale(d.user, windowW, windowH, menuFullscreen ? 95 : d.menuPct) : d.user;
    return d;
}

} // namespace ui
} // namespace horizon
