//! Car particle effects from the game's own particle models: tyre smoke, dirt clouds and
//! gravel, water splashes, wheel marks on asphalt, dirt and grass, light trails.
//!
//! - [`model`]: `*.ParticleModel.Gbx` (class `CMotionParticleEmitterModel`, holding
//!   `CMotionParticleType`s) as typed definitions; [`curve`]: their envelopes and gradients.
//! - [`sim`]: deterministic CPU simulation (emission at physics ticks, closed-form evaluation
//!   at any render time).
//! - [`vehicle`]: the emitter table of the vehicle struct, driven by the physics state.
//! - [`output`]: billboards laid out like `tmf_render::Particle` and ribbon triangles.
//! - [`raster`]: a small CPU rasteriser for preview images.
//!
//! No GPU code; the renderer draws [`output::FxFrame`].

pub mod curve;
pub mod math;
pub mod model;
pub mod output;
pub mod raster;
pub mod sim;
pub mod vehicle;

pub use model::{ParticleModel, ParticleType, TypeTexture, VEHICLE_MODELS};
pub use output::{Billboard, BillboardBatch, Blend, FxCamera, FxFrame, FxTexture, RibbonBatch, RibbonVertex};
pub use sim::{EmitParams, EmitterId, ParticleSystem};
pub use vehicle::{EmitterDef, EmitterKind, EmitterTable, FxModels, Quality, VehicleFx, VehicleInput, VehicleStruct, WheelInput};
