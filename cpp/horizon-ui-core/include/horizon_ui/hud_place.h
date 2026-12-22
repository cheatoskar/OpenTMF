// Widgets out of the way of the game's own display (time, speed, checkpoints, touch buttons): the nearest free place.
// Pure: no Dear ImGui, no host. panels.cpp uses it for the areas the host reports with panelsSetHudRects.
#pragma once

#include <cstdint>
#include <vector>

namespace horizon {
namespace ui {

// An area of the game's own display, in window pixels like ImGui's (DisplaySize, 0,0 top left). The same layout as
// OtmfHudRect (opentmf_plugin.h, get_hud_rects), so OpenTMF hands its list on as it is. kind is not looked at: every
// area counts as covered.
struct HudRect {
    float x = 0, y = 0, w = 0, h = 0;
    uint32_t kind = 0;
    uint32_t reserved = 0;
};
static_assert(sizeof(HudRect) == 24, "HudRect must stay OtmfHudRect");

// Closer than pad (pad < 0: only when they overlap by more than that).
inline bool hudOverlap(const HudRect& a, const HudRect& b, float pad) {
    return a.x < b.x + b.w + pad && b.x < a.x + a.w + pad && a.y < b.y + b.h + pad && b.y < a.y + a.h + pad;
}
inline bool hudOverlapAny(const HudRect& a, const std::vector<HudRect>& v, float pad) {
    for (const HudRect& o : v)
        if (hudOverlap(a, o, pad)) return true;
    return false;
}

// The free place nearest to `home` (a widget at its default place, with its size) on a screen of screenW x screenH:
// off the `occupied` areas and off the `others` (the widgets on screen), `gap` away from both, or closer where that is
// the only room. `margin`: the usual distance to the screen edge. False: no room anywhere, the widget stays at home.
inline bool placeOffHud(const HudRect& home, float screenW, float screenH, float margin, float gap, const std::vector<HudRect>& others,
                        const std::vector<HudRect>& occupied, float& outX, float& outY) {
    const float maxX = screenW - home.w, maxY = screenH - home.h;
    if (maxX < 0.0f || maxY < 0.0f) return false;
    // per axis: home, the screen margins and both sides of everything in the way
    std::vector<float> xs, ys;
    auto addX = [&](float v) { if (v >= 0.0f && v <= maxX) xs.push_back(v); };
    auto addY = [&](float v) { if (v >= 0.0f && v <= maxY) ys.push_back(v); };
    addX(home.x);
    addX(margin);
    addX(maxX - margin);
    addY(home.y);
    addY(margin);
    addY(maxY - margin);
    for (const float g : {gap, 0.0f})
        for (const std::vector<HudRect>* list : {&occupied, &others})
            for (const HudRect& o : *list) {
                addX(o.x - g - home.w);
                addX(o.x + o.w + g);
                addY(o.y - g - home.h);
                addY(o.y + o.h + g);
            }
    for (const float pad : {gap - 0.5f, -0.5f}) { // half a pixel for the sums above
        bool found = false;
        float best = 0.0f;
        for (const float x : xs)
            for (const float y : ys) {
                const float d = (x - home.x) * (x - home.x) + (y - home.y) * (y - home.y);
                if (found && d >= best) continue;
                const HudRect r{x, y, home.w, home.h};
                if (hudOverlapAny(r, occupied, pad) || hudOverlapAny(r, others, pad)) continue;
                found = true;
                best = d;
                outX = x;
                outY = y;
            }
        if (found) return true;
    }
    return false;
}

} // namespace ui
} // namespace horizon
