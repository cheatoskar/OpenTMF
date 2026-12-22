// MSVC: sscanf/fopen/getenv are fine here (no _s variants: the library builds with gcc and clang too)
#if defined(_MSC_VER) && !defined(_CRT_SECURE_NO_WARNINGS)
#define _CRT_SECURE_NO_WARNINGS
#endif
#include "horizon_ui/anchor.h"

#include <cmath>
#include <cstdio>

namespace horizon {
namespace ui {

std::string splitEntry(const std::string& old, int index, int parts) {
    int d = 0, k = 0, l = 0, c = 0, hc = 1, o = 100, mn = 0;
    float x = -1, y = -1, w = 0, h = 0, sc = 1.0f;
    if (old.empty() || parts < 1 || index < 0 || index >= parts) return "";
    if (std::sscanf(old.c_str(), "%d,%d,%d,%d,%d,%d,%f,%f,%f,%f,%d,%f", &d, &k, &l, &c, &hc, &o, &x, &y, &w, &h, &mn, &sc) < 12) return "";
    const float part = h > 0.0f ? h / static_cast<float>(parts) : 0.0f;
    if (x >= 0.0f) y += part * static_cast<float>(index);
    char buf[200];
    std::snprintf(buf, sizeof(buf), "%d,%d,%d,%d,%d,%d,%.0f,%.0f,%.0f,%.0f,%d,%.2f", d, k, l, c, hc, o, x, y, w, part, mn, sc);
    return buf;
}

Anchor anchorOf(float x, float y, float w, float h, float screenW, float screenH) {
    Anchor a;
    if (screenW <= 0.0f || screenH <= 0.0f || x < 0.0f || y < 0.0f) return a;
    const float cx = x + w * 0.5f, cy = y + h * 0.5f;
    a.ax = cx < screenW / 3.0f ? 0.0f : cx > screenW * 2.0f / 3.0f ? 1.0f : 0.5f;
    a.ay = cy < screenH / 3.0f ? 0.0f : cy > screenH * 2.0f / 3.0f ? 1.0f : 0.5f;
    a.ox = a.ax == 0.0f ? x / screenW : a.ax == 1.0f ? (screenW - (x + w)) / screenW : (cx - screenW * 0.5f) / screenW;
    a.oy = a.ay == 0.0f ? y / screenH : a.ay == 1.0f ? (screenH - (y + h)) / screenH : (cy - screenH * 0.5f) / screenH;
    a.valid = true;
    return a;
}

void placeAt(const Anchor& a, float w, float h, float screenW, float screenH, float& x, float& y) {
    if (a.ax == 0.0f) x = a.ox * screenW;
    else if (a.ax == 1.0f) x = screenW - a.ox * screenW - w;
    else x = screenW * 0.5f + a.ox * screenW - w * 0.5f;
    if (a.ay == 0.0f) y = a.oy * screenH;
    else if (a.ay == 1.0f) y = screenH - a.oy * screenH - h;
    else y = screenH * 0.5f + a.oy * screenH - h * 0.5f;
    x = std::round(std::fmax(0.0f, std::fmin(x, screenW - w)));
    y = std::round(std::fmax(0.0f, std::fmin(y, screenH - h)));
}

} // namespace ui
} // namespace horizon
