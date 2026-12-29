//! Game mode rules of TrackMania United Forever, pure and deterministic.
//!
//! - [`ChallengeRules`]: mode, laps and medal targets from a challenge header.
//! - [`RaceTracker`]: follows [`tmf_scene::SimSnapshot`]s of one attempt and reports checkpoints, laps,
//!   respawns and the finished [`RunResult`]; [`RaceHud`] is what a HUD shows meanwhile.
//! - [`Score`], [`Medal`], [`MedalTargets`], [`PersonalBest`]: comparing and rating finished runs.
//! - [`match_rules`]: scoring, limits and end of the network modes (split-screen and network play).
//! - [`campaign_progress`]: medals per campaign group from the best medal per track.

mod campaign;
mod challenge;
pub mod match_rules;
mod medal;
mod result;
mod score;
mod tracker;

pub use campaign::{Campaign, CampaignGroup, CampaignProgress, GroupProgress, MedalCounts, campaign_progress};
pub use challenge::{ChallengeRules, GameMode, RulesError, challenge_header_xml, challenge_picture, header_environment, header_name, header_uid};
pub use medal::{Medal, MedalTargets};
pub use result::{Improvement, PersonalBest, RunResult, Split};
pub use score::Score;
pub use tracker::{RaceEvent, RaceHud, RaceTracker};
