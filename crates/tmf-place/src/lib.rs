//! Placing things on a track by mouse: a world of triangles ([`World`]), a list of things that stand on it ([`Plan`])
//! and the tools between them ([`Placer`]). Knows neither windows nor file formats nor where the triangles come from: 3D
//! models and tracks made of blocks work alike, and both carry the result as `tmf_modes::objects::Course`.
//!
//! The host turns the pointer into a ray ([`View::ray`]), asks [`World::ray`] what lies under it, hands the hit to the
//! placer and draws `plan` and [`Placer::preview`]. [`check`] says what is wrong before saving.
//!
//! Coordinates as everywhere: Y up, metres, right-handed; headings in degrees, 0 = +Z, 90 = +X.

pub mod check;
mod history;
mod items;
mod road;
mod shapes;
pub mod text;
mod tool;
mod view;
mod world;

pub use check::{Problem, Wants, check, label, label_height, stands};
pub use glam;
pub use history::History;
pub use items::{Bar, Item, Plan, forward_of, heading_of, left_of, named_modes};
pub use road::{edges, grid_behind};
pub use shapes::{Boxes, Look, link, no_room, shape};
pub use text::Text;
pub use tool::{Placer, Sizes, Tool};
pub use view::View;
pub use world::{Hit, PASS, World};
