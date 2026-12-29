//! Material renderer: BC textures streamed in the background, material classes, lightmap or
//! sun + hemisphere lighting, sky, distance fog, dynamic objects, debug views.
//!
//! ```ignore
//! let features = tmf_render::wanted_features(&adapter);   // pass to request_device
//! let limits = tmf_render::wanted_limits(&adapter);
//! let mut r = SceneRenderer::new(&device, &queue, format, Settings::default(), Some(&adapter));
//! r.resize(w, h);
//! r.load_scene(&scene, Arc::new(my_texture_source));
//! // per frame:
//! r.render(&mut encoder, &view, &camera, &dynamic_objects);
//! queue.submit(Some(encoder.finish()));
//! ```
//! Coordinates as in tmf-scene: Y up, right-handed, CCW front faces.

pub mod activity;
mod bink;
pub mod blocklight;
pub mod car;
pub mod clouds;
pub mod crowd;
pub mod env;
#[cfg(feature = "lightmap")]
pub mod lightmap;
pub mod linked;
mod light_from_map;
mod loader;
pub mod particles;
pub mod material;
pub mod media;
pub mod menu_bg;
#[cfg(feature = "pak")]
pub mod pak;
mod added;
mod casters;
mod dev;
pub mod even_light;
mod focus;
mod photo_dof;
mod matmask;
mod improved;
mod improved_sky;
// Passes of later steps are ported but not run yet (docs/NACHTSCHICHT-NOTIZEN.md, TMVS port).
#[allow(dead_code)]
mod tmvs;
mod pack;
mod postfx;
mod renderer;
mod skyclouds;
mod sprites;
mod sunocc;
mod tie;
mod tween;
pub use tie::{backdrop_marks, block_order};
pub mod scene;
pub mod synth;
pub mod texture;
#[cfg(feature = "video")]
pub mod video;
pub mod water;
#[cfg(all(feature = "video", feature = "fv"))]
pub mod video_audio;

pub use car::CarHandle;
pub use particles::{
    Particle, ParticleBatch, ParticleBlend, ParticleTextureId, RibbonBatch, RibbonVertex,
};
pub use env::Environment;
/// The feature `mods`; the tests need no switch.
const MODS: bool = cfg!(any(test, feature = "mods"));

pub use improved::{
    IMPROVED_ALL, IMPROVED_AO, IMPROVED_DEPTH_ORDER, IMPROVED_GLOW, IMPROVED_GRADE, IMPROVED_NIGHT_SKY,
    IMPROVED_SHADOWS, IMPROVED_SHAFTS, IMPROVED_SPOT_SHADOWS, IMPROVED_WATER, ImprovedStrength,
};
pub use pack::ActivePack;
pub use tmvs::PassTime as TmvsPassTime;
pub use tmvs::capture::TmvsCapture;
pub use tmf_shaderpack as shaderpack;
pub use media::{Grade, MediaFx, MediaOverlay, MediaOverlayKind};
pub use material::{MaterialClass, MaterialDesc, classify, classify_desc, pick_diffuse};
pub use photo_dof::PlainPhoto;
pub use renderer::{
    Camera, Caps, DEPTH_FORMAT, DebugView, DrawMode, DynamicMaterial, DynamicMeshId, DynamicObject,
    BackdropSwitch, CarLamp, FrameStats, FreeLight, GpuTimings, Headlight, LightmapData, LightmapEncoding, LightmapMaker, PhotoView, QualityLevel, ReadyLightmap, RenderQuality, SceneExtras, SceneRenderer, Settings, ShadowRoles, StartLights, Viewport, material_setup, read_back,
    OFFSCREEN_FORMAT, surface_format, wanted_features, wanted_limits,
};
pub use renderer::portal::{PORTAL_INNER_SLOTS, PORTAL_LIT_SLOTS, PORTAL_SLOTS, PortalCamera, PortalLook, PortalQuad, PortalRim, PortalWindow, portal_share};
pub use texture::{
    NoTextures, TexFormat, TextureError, TextureImage, TextureQuality, TextureSource, TweenTrack,
};
