// The keys of the host settings file (Horizon: horizon\settings\host.json, OpenTMF: <data>/plugins/settings/host.json)
// that the shared UI reads or writes. A host that uses horizon-ui-core keeps them under these names and with these
// values, so a setup copied from one host to the other looks the same. Values are numbers unless said otherwise.
#pragma once

namespace horizon {
namespace ui {
namespace keys {

// General -> Display
constexpr const char* kTheme = "ui.theme";                   // 0 Stadium (default), 1 Exchange, 2 Classic
constexpr const char* kContentScale = "ui.content_scale";    // percent 80..125, 0 = auto (scale.h)
constexpr const char* kMenuSize = "ui.menu_size";            // percent 60/70/80/90, 0 = auto (scale.h)
constexpr const char* kMenuMode = "ui.menu_mode";            // 0 the theme's own, 1 fullscreen, 2 window
constexpr const char* kBlur = "ui.blur";                     // 1 (default) blurred game behind the menu, 0 plain tint
constexpr const char* kBackground = "ui.background";         // 0 Light, 1 Medium (default), 2 Dark: the tint's alpha
constexpr const char* kIconStyle = "ui.icon_alt";            // 0 icon.png (default), 1 icon-alt.png
constexpr const char* kWelcomeDone = "ui.welcomeDone";       // 1 once the first-start screen was finished
constexpr const char* kWelcomeVersion = "ui.welcomeVersion"; // the first-start screen's version seen (ui_theme.h)
constexpr const char* kWidgetOpacity = "widgets.opacity";    // widget background in percent 20..100, default 65
constexpr const char* kMenuOpacity = "menu.opacity";         // menu background in percent 50..100, default 94
constexpr const char* kBar = "bar";                          // 1 (default) the top-edge bar, 0 off

// Notifications
constexpr const char* kToastsDnd = "toasts.dnd";             // 1: do not disturb (toasts only go to the list)
constexpr const char* kToastsHold = "toasts.hold";           // 1 (default): hold toasts back while a run goes

// Per plugin and per panel (prefix + id ...)
constexpr const char* kPluginPrefix = "plugin.";  // plugin.<id>.enabled: 0/1
constexpr const char* kPanelPrefix = "panel.";    // panel.<plugin>.<key>: text "d,k,l,c,hc,o,x,y,w,h,mn,scale[,ax,ay,ox,oy]"
                                                  //   (panels.cpp); panel.<plugin>.<key>.bg / .video / .photo: numbers
constexpr const char* kPluginWindowPrefix = "pwin."; // pwin.<plugin>: text "x,y,w,h" of its free window (pixels)
constexpr const char* kHotkeyPrefix = "hotkey.";  // hotkey.<owner>.<action>: text, the key ("Insert", "Ctrl+F9", "" none)

} // namespace keys
} // namespace ui
} // namespace horizon
