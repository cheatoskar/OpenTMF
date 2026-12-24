//! Clip playback state for a race: the intro before the start, in-game clips fired by trigger zones, the end-race
//! clip after the finish and a replay's own clip. Engine-independent; the host feeds time and car positions and
//! reads the current [`Frame`].

use tmf_gbx::mediatracker::{Clip, MediaClips};

use crate::{CarAt, Context, Frame, Pose, TriggerWatcher, evaluate};

/// A car that moves further than this (metres) between two frames of a clip viewer jumped (0analysis of the original executable).
const VIEWER_JUMP: f32 = 100.0;

/// Which clip of a challenge/replay is playing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipSource {
    Intro,
    Podium,
    /// Index in the in-game clip group.
    InGame(usize),
    /// Index in the end-race clip group.
    EndRace(usize),
    /// The replay's own clip (chunk 0x03093015).
    Replay,
    /// Root of a `.Clip.Gbx`.
    Root,
}

#[derive(Clone, Debug)]
pub struct Session {
    pub clips: MediaClips,
    /// Block size of the environment in metres, for trigger cells.
    pub cell: [f32; 3],
    in_game: TriggerWatcher,
    end_race: TriggerWatcher,
    active: Option<(ClipSource, f32)>,
    /// Car position of the last [`Session::viewer_moved`].
    viewed: Option<[f32; 3]>,
    /// [`Context::follow_targets`] for [`Session::frame`].
    pub follow_targets: bool,
}

impl Session {
    pub fn new(clips: MediaClips, cell: [f32; 3]) -> Session {
        Session {
            clips,
            cell,
            in_game: TriggerWatcher::default(),
            end_race: TriggerWatcher::default(),
            active: None,
            viewed: None,
            follow_targets: false,
        }
    }

    pub fn clip(&self, source: ClipSource) -> Option<&Clip> {
        match source {
            ClipSource::Intro => self.clips.intro.as_ref(),
            ClipSource::Podium => self.clips.podium.as_ref(),
            ClipSource::InGame(i) => self.clips.in_game.as_ref()?.clips.get(i),
            ClipSource::EndRace(i) => self.clips.end_race.as_ref()?.clips.get(i),
            ClipSource::Replay => self.clips.replay.as_ref(),
            ClipSource::Root => self.clips.root.as_ref(),
        }
    }

    pub fn clip_mut(&mut self, source: ClipSource) -> Option<&mut Clip> {
        match source {
            ClipSource::Intro => self.clips.intro.as_mut(),
            ClipSource::Podium => self.clips.podium.as_mut(),
            ClipSource::InGame(i) => self.clips.in_game.as_mut()?.clips.get_mut(i),
            ClipSource::EndRace(i) => self.clips.end_race.as_mut()?.clips.get_mut(i),
            ClipSource::Replay => self.clips.replay.as_mut(),
            ClipSource::Root => self.clips.root.as_mut(),
        }
    }

    /// Every clip present, in the order intro, podium, in-game, end-race, replay, root.
    pub fn sources(&self) -> Vec<ClipSource> {
        let mut v = Vec::new();
        if self.clips.intro.is_some() {
            v.push(ClipSource::Intro);
        }
        if self.clips.podium.is_some() {
            v.push(ClipSource::Podium);
        }
        v.extend((0..self.clips.in_game.as_ref().map_or(0, |g| g.clips.len())).map(ClipSource::InGame));
        v.extend((0..self.clips.end_race.as_ref().map_or(0, |g| g.clips.len())).map(ClipSource::EndRace));
        if self.clips.replay.is_some() {
            v.push(ClipSource::Replay);
        }
        if self.clips.root.is_some() {
            v.push(ClipSource::Root);
        }
        v
    }

    /// Starts `source` at clip time 0; `false` if it does not exist.
    pub fn start(&mut self, source: ClipSource) -> bool {
        let ok = self.clip(source).is_some();
        self.active = ok.then_some((source, 0.0));
        ok
    }

    pub fn stop(&mut self) {
        self.active = None;
    }

    /// Playing clip and its clip time.
    pub fn active(&self) -> Option<(ClipSource, f32)> {
        self.active
    }

    pub fn seek(&mut self, t: f32) {
        if let Some((_, time)) = self.active.as_mut() {
            *time = t.max(0.0);
        }
    }

    /// A new attempt: every zone can fire again.
    pub fn reset_triggers(&mut self) {
        self.in_game.reset();
        self.end_race.reset();
        self.viewed = None;
    }

    /// A respawn stops the clip and forgets the last zone (analysis of the original executable).
    pub fn respawned(&mut self) {
        self.stop();
        self.in_game.forget_last();
        self.end_race.forget_last();
    }

    /// Whether `source` goes on after its last block: a zone's clip with a track that keeps playing has no end
    /// (analysis of the original executable), it runs until another zone fires, often one with an empty clip. The
    /// original does the same with an intro and waits for a key; ours ends, so that no race waits for ever.
    fn endless(&self, source: ClipSource) -> bool {
        matches!(source, ClipSource::InGame(_) | ClipSource::EndRace(_))
            && self.clip(source).is_some_and(|c| c.tracks.iter().any(|t| t.keep_playing))
    }

    /// Advances the playing clip by `dt` seconds; a clip that ran past its end stops.
    pub fn advance(&mut self, dt: f32) {
        let Some((source, t)) = self.active else { return };
        let t = t + dt;
        let end = self.clip(source).map_or(0.0, Clip::duration);
        self.active = (t <= end || self.endless(source)).then_some((source, t));
    }

    /// Before [`Session::car_moved`] where recorded runs are watched: a jump of the car (the replay starts over) stops
    /// the clip and forgets the last zone. Driving has no such rule.
    pub fn viewer_moved(&mut self, position: [f32; 3]) {
        let far = |a: [f32; 3]| (0..3).map(|i| (a[i] - position[i]).powi(2)).sum::<f32>() > VIEWER_JUMP * VIEWER_JUMP;
        if self.viewed.replace(position).is_some_and(far) {
            self.respawned();
        }
    }

    /// Feeds the car of the running race (or after the finish). The zone of an in-game clip (before the finish) or an
    /// end-race clip (after it) fires as [`TriggerWatcher`] says and replaces the playing clip. Returns the clip that
    /// started.
    pub fn car_moved(&mut self, car: &CarAt, finished: bool) -> Option<ClipSource> {
        let (group, watcher) = if finished { (self.clips.end_race.as_ref(), &mut self.end_race) } else { (self.clips.in_game.as_ref(), &mut self.in_game) };
        let i = watcher.update(group?, car, self.cell)?;
        let source = if finished { ClipSource::EndRace(i) } else { ClipSource::InGame(i) };
        self.start(source).then_some(source)
    }

    /// What the playing clip shows now; `player` is the car for anchors and targets.
    pub fn frame(&self, player: Option<Pose>) -> Option<Frame<'_>> {
        let (source, t) = self.active?;
        Some(evaluate(self.clip(source)?, t, &Context { player, follow_targets: self.follow_targets }))
    }
}
