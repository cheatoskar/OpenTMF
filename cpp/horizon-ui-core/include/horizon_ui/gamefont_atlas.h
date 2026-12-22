#pragma once
// The game's list font (gamefont_core.h) as an ImGui font: its letters copied into a small ImGui atlas of their own
// (custom glyph rectangles on a font with no letters of its own). gamefont.cpp makes its texture on the game's device;
// tests\bar_preview.cpp on its own.
#include <string>
#include <vector>

#include "gamefont_core.h"
#include "imgui.h"

namespace horizon {
namespace gamefont {

// file: the bytes of United_00.dds. nullptr (and why) when it is not the file I know or the atlas fails; the atlas
// holds its pixels as RGBA (GetTexDataAsRGBA32) for the caller's texture, *font is its one font.
inline ImFontAtlas* buildAtlas(const std::string& file, ImFont** font, const char** why) {
    const auto* f = reinterpret_cast<const uint8_t*>(file.data());
    if (file.size() != kAtlasBytes || fnv1a(f, file.size()) != kAtlasFnv || !atlasHeaderOk(f, file.size())) {
        *why = "not the file I know";
        return nullptr;
    }
    std::vector<uint8_t> alpha(static_cast<size_t>(kAtlasW) * kAtlasH);
    decodeDxt5Alpha(f + 128, kAtlasW, kAtlasH, alpha.data());
    ImFontAtlas* atlas = IM_NEW(ImFontAtlas)();
    ImFontConfig cfg;
    cfg.SizePixels = static_cast<float>(kLine);
    static const ImWchar kOnlySpace[] = {0x20, 0x20, 0};
    cfg.GlyphRanges = kOnlySpace; // the base font brings nothing but metrics; every letter is the game's
    ImFont* fn = atlas->AddFontDefault(&cfg);
    size_t n = 0;
    const Glyph* gl = glyphs(&n);
    std::vector<int> ids(n);
    for (size_t i = 0; i < n; i++)
        ids[i] = atlas->AddCustomRectFontGlyph(fn, static_cast<ImWchar>(gl[i].cp), gl[i].w, gl[i].h, static_cast<float>(gl[i].ink + kSide),
                                               ImVec2(0.0f, static_cast<float>(kAscent - gl[i].base)));
    const int space = atlas->AddCustomRectFontGlyph(fn, 0x20, 1, 1, static_cast<float>(kSpace), ImVec2(0, 0));
    unsigned char* px = nullptr;
    int w = 0, h = 0;
    if (!fn || !atlas->Build()) {
        IM_DELETE(atlas);
        *why = "the atlas could not be built";
        return nullptr;
    }
    atlas->GetTexDataAsRGBA32(&px, &w, &h);
    if (!px) {
        IM_DELETE(atlas);
        *why = "no pixels";
        return nullptr;
    }
    auto put = [&](const ImFontAtlasCustomRect* r, int sx, int sy, bool blank) {
        for (int y = 0; y < r->Height; y++)
            for (int x = 0; x < r->Width; x++) {
                unsigned char* d = px + (static_cast<size_t>(r->Y + y) * w + r->X + x) * 4;
                d[0] = d[1] = d[2] = 255;
                d[3] = blank ? 0 : alpha[static_cast<size_t>(sy + y) * kAtlasW + sx + x];
            }
    };
    for (size_t i = 0; i < n; i++) put(atlas->GetCustomRectByIndex(ids[i]), gl[i].x, gl[i].y, false);
    put(atlas->GetCustomRectByIndex(space), 0, 0, true);
    *font = fn;
    return atlas;
}

} // namespace gamefont
} // namespace horizon
