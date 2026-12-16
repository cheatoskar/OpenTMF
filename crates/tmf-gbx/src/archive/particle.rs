//! Chunk parsers for the particle model classes: `CMotionParticleEmitterModel`, its inline
//! `CMotionParticleType` nodes and their `CFuncEnvelope` / `CFuncColorGradient` curves
//! (`Vehicles\MotionParticleEmitterModel\*.ParticleModel.Gbx`).
//!
//! Layouts from the `Chunk` serialization of `CMotionParticleType`, `CMotionParticleEmitterModel`,
//! `CFuncEnvelope` and `CFuncColorGradient` in the original. Field names are the reflection names of the member each
//! word is read into. The installed files use the type chunks 0x011, 0x013 and 0x015…0x023 only;
//! the older 0x000…0x010 layouts are not decoded.

use super::{F, Reader};
use crate::Result;

pub const CMOTION_PARTICLE_TYPE: u32 = 0x0805_a000;
pub const CMOTION_PARTICLE_EMITTER_MODEL: u32 = 0x0805_b000;
pub const CFUNC_ENVELOPE: u32 = 0x0503_6000;
pub const CFUNC_COLOR_GRADIENT: u32 = 0x0503_8000;

pub(super) fn has_parser(class: u32) -> bool {
    matches!(
        class,
        CMOTION_PARTICLE_TYPE | CMOTION_PARTICLE_EMITTER_MODEL | CFUNC_ENVELOPE | CFUNC_COLOR_GRADIENT
    )
}

pub(super) fn known_chunk(class: u32, c: u32) -> bool {
    match class {
        CMOTION_PARTICLE_EMITTER_MODEL => c == 0x0805_b000,
        CMOTION_PARTICLE_TYPE => matches!(c, 0x0805_a011..=0x0805_a013 | 0x0805_a015..=0x0805_a023),
        CFUNC_ENVELOPE => c == 0x0503_6000,
        CFUNC_COLOR_GRADIENT => c == 0x0503_8000,
        _ => false,
    }
}

pub(super) fn parse_chunk(r: &mut Reader, f: &mut F, class: u32, c: u32) -> Result<()> {
    match class {
        // `CFastBuffer<CMotionParticleType*>` with a leading version word (10 in every file).
        CMOTION_PARTICLE_EMITTER_MODEL => {
            r.u32(f, "version")?;
            r.nodes(f, "particle_types")
        }
        CMOTION_PARTICLE_TYPE => particle_type(r, f, c),
        CFUNC_ENVELOPE => {
            r.floats(f, "key_values", 4)?;
            r.f32(f, "key_pos1")?;
            r.f32(f, "key_pos2")?;
            r.f32(f, "frequency")?;
            r.f32(f, "amplitude")?;
            r.u32(f, "mod_func").map(|_| ())
        }
        CFUNC_COLOR_GRADIENT => {
            r.floats(f, "key_colors", 12)?;
            r.f32(f, "key_pos1")?;
            r.f32(f, "key_pos2").map(|_| ())
        }
        _ => Err(r.err(format!("no particle parser for chunk {c:08x}"))),
    }
}

fn splash(r: &mut Reader, f: &mut F, center_scale: bool) -> Result<()> {
    r.u32(f, "splash_part_count")?;
    r.f32(f, "splash_radius")?;
    r.f32(f, "splash_radius_variation")?;
    r.f32(f, "splash_speed_angle_y")?;
    r.f32(f, "splash_speed_angle_variation")?;
    if center_scale {
        r.f32(f, "splash_speed_center_scale_min")?;
        r.f32(f, "splash_speed_center_scale_max")?;
    }
    r.f32(f, "splash_velocity")?;
    r.f32(f, "splash_velocity_variation").map(|_| ())
}

fn particle_type(r: &mut Reader, f: &mut F, c: u32) -> Result<()> {
    match c {
        0x0805_a011 => {
            // The shader is only stored when there is no material.
            if r.node(f, "material")? == u32::MAX {
                r.node(f, "shader")?;
            }
            r.f32(f, "ratio_xy")?;
            r.floats(f, "ref_pos", 2)?;
            r.f32(f, "pitch")?;
            r.f32(f, "pitch_variation")?;
            r.f32(f, "yaw")?;
            r.f32(f, "yaw_variation")?;
            r.node(f, "color_gradient")?;
            r.u32(f, "color_gradient_use")?;
            r.bool(f, "color_modulate_with_transparency")?;
            r.u32(f, "max_particle_count")?;
            r.f32(f, "birth_period")?;
            r.f32(f, "life")?;
            r.f32(f, "life_variation")?;
            r.f32(f, "size")?;
            r.f32(f, "size_variation")?;
            r.f32(f, "velocity")?;
            r.f32(f, "velocity_variation")?;
            r.f32(f, "weight")?;
            r.f32(f, "weight_variation")?;
            r.f32(f, "roll_speed")?;
            r.f32(f, "roll_speed_variation")?;
            r.f32(f, "transparency")?;
            r.f32(f, "transparency_variation")?;
            r.node(f, "size_over_life")?;
            r.node(f, "transparency_over_life")?;
            r.u32(f, "particle_type")?;
            r.u32(f, "unused")?;
            r.u32(f, "multi_state_render_mode")?;
            r.u32(f, "one_part_period")?;
            r.u32(f, "birth_step_type")?;
            r.f32(f, "birth_min_dist")?;
            r.f32(f, "size_gen_period")?;
            r.u32(f, "size_gen")?;
            r.f32(f, "u_scale_dist")?;
            r.u32(f, "standard_render_mode")?;
            r.f32(f, "v_scale_dist")?;
            r.f32(f, "fluid_friction")?;
            r.f32(f, "fluid_friction_variation")?;
            r.node(f, "size_x_over_life")?;
            r.bool(f, "size_use_size_x")?;
            r.bool(f, "size_use_emission_zone")?;
            r.u32(f, "vert_per_part_count")?;
            r.u32(f, "unused2").map(|_| ())
        }
        0x0805_a012 => splash(r, f, false),
        0x0805_a013 => splash(r, f, true),
        0x0805_a015 => {
            r.bool(f, "size_use_intensity")?;
            r.bool(f, "color_use_intensity")?;
            r.bool(f, "transparency_use_intensity")?;
            r.vec3(f, "birth_pos").map(|_| ())
        }
        0x0805_a016 => {
            r.f32(f, "size_emission_zone_scale")?;
            r.u32(f, "birth_pos_type").map(|_| ())
        }
        0x0805_a017 => {
            r.f32(f, "fluid_friction_intensity_base")?;
            r.bool(f, "fluid_friction_use_intensity").map(|_| ())
        }
        0x0805_a018 => r.node(f, "intensity_filter").map(|_| ()),
        0x0805_a019 => r.id(f, "name").map(|_| ()),
        0x0805_a01a => r.node(f, "scene_fx_distor2d").map(|_| ()),
        0x0805_a01b => {
            r.bool(f, "multi_state_is_async_link")?;
            r.bool(f, "multi_state_is_static_parts").map(|_| ())
        }
        0x0805_a01c => {
            r.u32(f, "texture_atlas")?;
            r.u32(f, "texture_atlas_dim_x")?;
            r.u32(f, "texture_atlas_dim_y")?;
            r.u32(f, "texture_atlas_fixed_index").map(|_| ())
        }
        0x0805_a01d => {
            r.f32(f, "roll")?;
            r.f32(f, "roll_variation").map(|_| ())
        }
        0x0805_a01e => r.f32(f, "view_dist2_max").map(|_| ()),
        0x0805_a01f => r.f32(f, "size_speed_scale").map(|_| ()),
        0x0805_a020 => {
            r.bool(f, "precalc_enable")?;
            r.u32(f, "precalc_part_count")?;
            r.u32(f, "precalc_sample_rate")?;
            r.bool(f, "physics_enable")?;
            r.f32(f, "physics_bounce")?;
            r.f32(f, "physics_radius").map(|_| ())
        }
        0x0805_a021 => r.f32(f, "physics_damper").map(|_| ()),
        0x0805_a022 => r.bool(f, "sort_sprites").map(|_| ()),
        0x0805_a023 => r.bool(f, "use_game_timer_else_human").map(|_| ()),
        _ => Err(r.err("particle type chunk")),
    }
}
