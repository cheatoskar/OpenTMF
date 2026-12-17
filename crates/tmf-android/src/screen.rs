//! Screen kept on while a race or a replay runs; menus keep the system's screen timeout (owner decision 17.12.2026:
//! with a gamepad or while watching, no touch resets the timeout).

/// The race view is shown (driving, a replay, the run watched again) and not paused.
pub fn wanted(race_view: bool, paused: bool) -> bool {
    race_view && !paused
}

/// Last state given to Android.
#[derive(Default)]
pub struct KeepOn(Option<bool>);

impl KeepOn {
    /// The state to give to Android when it differs from the last one.
    pub fn change(&mut self, on: bool) -> Option<bool> {
        (self.0 != Some(on)).then(|| {
            self.0 = Some(on);
            on
        })
    }

    /// The window was recreated (back from the background): the next state is given again.
    pub fn forget(&mut self) {
        self.0 = None;
    }
}
