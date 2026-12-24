// OpenTMF's own look of the plugin menu, as data for horizon-ui-core: the colours, radii and font of the launcher
// (crates/tmf-launcher/src/theme.rs, widgets.rs).
#pragma once

#include "horizon_ui/ui.h"
#include "imgui.h"

namespace otmf {

inline horizon::ui::HostTheme look() {
    using namespace horizon::ui;
    HostTheme h;
    h.name = "OpenTMF";
    h.font = "Ubuntu-Light.ttf";
    h.fontBold = "Ubuntu-Light.ttf";
    Tokens& t = h.tokens;
    const auto white = [](float a) { return Rgba{1.0f, 1.0f, 1.0f, a}; };
    const Rgba none = white(0.0f);
    t.accent = hexRgba(0x7056f0);
    t.accent2 = hexRgba(0x846cfc);
    t.accent3 = hexRgba(0xa896ff);
    t.accentDeep = t.accent;
    t.accentInk = white(1.0f);
    t.accentGround = withAlpha(t.accent, 0.24f);
    t.ok = hexRgba(0x4ade80);
    t.warn = hexRgba(0xfbbf24);
    t.bad = hexRgba(0xf87171);
    t.bg = hexRgba(0x11131f, 0.97f);
    t.bg2 = hexRgba(0x161a2c);
    t.bar = hexRgba(0x101320, 0.96f);
    t.sidebar = hexRgba(0x0d0f19);
    t.card = hexRgba(0x161a2c);
    t.surface = hexRgba(0x161a2c);
    t.surface2 = hexRgba(0x1c2137);
    t.surface3 = hexRgba(0x282f4e);
    t.header = none;
    t.headerBand = none;
    t.field = hexRgba(0x0e111e);
    t.fieldBorder = white(0.12f);
    t.well = hexRgba(0x0e111e);
    t.line = white(0.09f);
    t.row = none;
    t.rowHover = hexRgba(0x282f4e);
    t.rowSelected = t.accentGround;
    t.button = hexRgba(0x1c2137);
    t.buttonHover = hexRgba(0x282f4e);
    t.buttonActive = hexRgba(0x343d66);
    t.text = hexRgba(0xf0f3fa);
    t.text2 = hexRgba(0xc8cee2);
    t.muted = hexRgba(0xa2abc6);
    t.widgetBg = hexRgba(0x0d0f19, 0.66f);
    t.widgetGhost = hexRgba(0x3987e5, 0.32f);
    t.widgetYou = withAlpha(t.accent, 0.50f);
    t.ahead = hexRgba(0x7ab8ff);
    t.behind = hexRgba(0xff8a7a);
    t.menuTint = hexRgba(0x0d0f19, 0.62f);
    t.radiusSm = 8.0f;
    t.radius = 12.0f;
    t.radiusLg = 14.0f;
    t.radiusPill = 15.0f;
    t.radiusWidget = 6.0f;
    return h;
}

// The launcher's emblem, two forward chevrons (widgets.rs `logo`).
inline void mark(ImDrawList* dl, ImVec2 p, float size) {
    const float r = size * 0.24f, u = size * 0.2f, w = size * 0.09f < 1.8f ? 1.8f : size * 0.09f;
    const ImVec2 b(p.x + size, p.y + size), c(p.x + size * 0.5f, p.y + size * 0.5f);
    dl->AddRectFilled(p, b, IM_COL32(28, 24, 58, 255), r);
    dl->AddRect(p, b, IM_COL32(112, 86, 240, 255), r, 0, 1.5f);
    const auto chevron = [&](float dx, ImU32 col) {
        const ImVec2 line[3] = {{c.x + (dx - 0.45f) * u, c.y - u}, {c.x + (dx + 0.45f) * u, c.y}, {c.x + (dx - 0.45f) * u, c.y + u}};
        dl->AddPolyline(line, 3, col, 0, w);
    };
    chevron(-0.5f, IM_COL32(168, 150, 255, 255));
    chevron(0.45f, IM_COL32_WHITE);
}

} // namespace otmf
