//! Original TMNF/TMUF menus, rebuilt from the game data.
//!
//! - [`archive`]: node/chunk reader for `CGameMenu`, `CControl*`, styles and fonts (pack or GameData)
//! - [`classes`]: class ids, names, parents (feedback values)
//! - [`texture`]: CPlugBitmap → RGBA8
//! - [`model`]: resolved control tree (instances, anchors, positions)
//! - [`style`]: control styles, icon atlases (CFuncEnum) and the style sheet
//! - [`effect`]: control effects of the styles (focused text grows and pulses) and their clock
//! - [`scene`]: control tree → quads (styles, icon atlas, bitmap font, translations)
//! - [`set`]: the whole menu set (all frames, styles, font, textures), loaded once
//! - [`screens`]: values the original fills into each screen (texts, hidden parts, grid entries)
//! - [`interact`]: hover/focus/keyboard state, page transitions and actions (no GPU)
//! - [`draw`]: quad draw lists (no GPU dependency)
//! - [`render`]: offscreen wgpu renderer for draw lists (feature `render`)
//!
//! # Use from a client
//!
//! ```ignore
//! let mut set = set::MenuSet::load(&packs, &game_dir, "de")?;   // once, ~1 s
//! let mut nav = interact::Navigator::new("FrameMain");
//! let mut screen = screens::by_name(&mut set, &game_dir, "main").unwrap(); // or screens::solo(..)
//! let mut state = interact::MenuState::with_runtime(&screen.root, &screen.runtime);
//! // per window event (pixels):
//! if let Some(ev) = state.handle(scene::Viewport::new(w, h), interact::Input::PointerUp([x, y])) {
//!     match nav.apply(&ev) {
//!         Some(interact::MenuAction::Opened(f) | interact::MenuAction::Closed(f)) => { /* build the screen for f */ }
//!         Some(other) => { /* start a track, quit, ... */ }
//!         None => {}
//!     }
//! }
//! // per frame: quads in window pixels; textures index `set.textures` (upload once).
//! let list = scene::draw_with(&screen.root, &set.assets, &screen.runtime, w, h, &state.visuals());
//! ```

pub mod archive;
pub mod classes;
pub mod codes;
pub mod draw;
pub mod effect;
pub mod engine_res;
pub mod interact;
pub mod model;
#[cfg(feature = "render")]
pub mod render;
pub mod scene;
pub mod screens;
pub mod set;
pub mod style;
pub mod texture;

mod chunks;
mod spec;
