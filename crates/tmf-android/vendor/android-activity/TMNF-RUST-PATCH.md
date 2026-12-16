android-activity 0.6.1 from crates.io (MIT OR Apache-2.0, see LICENSE*), unchanged except:

- `src/lib.rs`: `InputFilter`, `set_input_filter` (a function that sees every input event first and may consume it).
- `src/native_activity/mod.rs`: `InputIteratorInner::next` asks the filter before the application's callback.
- `src/game_activity/` and `android-games-sdk/` removed (only the `native-activity` backend is used).

Why: winit 0.30 turns every joystick `MotionEvent` into a touch at (AXIS_X, AXIS_Y) and drops all other axes
(right stick, triggers, hat), so a gamepad cannot be read through winit. tmf-android installs a filter that takes
gamepad and joystick events before winit sees them (`crates/tmf-android/src/gamepad.rs`).
Drop this copy once winit forwards joystick axes.
