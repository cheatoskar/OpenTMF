// Anchored widget positions: a widget's place relative to the nearest screen edge (or the centre) per axis, as a share
// of the screen, so it stays at the same edge at any window size and in every game of a shared setup.
#pragma once

#include <string>

namespace horizon {
namespace ui {

// ax/ay: 0 left/top, 0.5 centre, 1 right/bottom.
// ox/oy: left/top: gap to that edge; right/bottom: gap to that edge; centre: offset of the widget's centre
// from the screen's centre. All divided by the screen width/height.
struct Anchor {
    float ax = 0.0f, ay = 0.0f, ox = 0.0f, oy = 0.0f;
    bool valid = false;
};
Anchor anchorOf(float x, float y, float w, float h, float screenW, float screenH);
// The top-left corner for a widget of size w x h on this screen, kept on the screen.
void placeAt(const Anchor& a, float w, float h, float screenW, float screenH, float& x, float& y);
// A widget split into `parts`: the saved entry of the old one ("d,k,l,c,hc,o,x,y,w,h,mn,scale[,anchor]") for part
// `index`, stacked: the same x, y moved down by index * h / parts, height h / parts, no anchor (the host makes a new
// one from the pixels). An unplaced entry (x < 0) stays unplaced. "" when the old entry is empty or unreadable.
std::string splitEntry(const std::string& old, int index, int parts);

} // namespace ui
} // namespace horizon
