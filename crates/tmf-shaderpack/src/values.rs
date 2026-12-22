//! Parameter values of an active pack: setting with the manifest's ranges, the uniform bytes of `struct Params`,
//! pass switches, LUT choice and the host effects a param drives (spec 8.3, 8.4).

use crate::{Input, Pack, Param, ParamType};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    /// bool (0/1), int, enum, lut index (-1 = none)
    Int(i32),
    Float(f32),
    Vec4([f32; 4]),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetError {
    NoSuchParam,
    WrongType,
}

/// Host effects of the improved look a pack drives (`host` in a param, tmvs-needs H8). `None`: the host's own value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HostParams {
    /// `improved.shafts` in TMVS scale (`GodRays`: shafts × GodRays × 0.3 × sun weight).
    pub shafts: Option<f32>,
    /// `improved.shaft_decay`: weight factor per tap of the ray blur (`GodRayDecay`; host default 0.985).
    pub shaft_decay: Option<f32>,
    /// `improved.ao`: occlusion strength (`AOStrength`; host default 0.85).
    pub ao: Option<f32>,
    /// `improved.glow`: factor on the neon and lamp glow (host default 1).
    pub glow: Option<f32>,
    /// `tmvs.<Key>`: TMVS settings the host renders (spec 8.6).
    pub tmvs: crate::TmvsValues,
}

#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub values: Vec<Value>,
    /// Switched off with `shader_set_enabled`.
    pub pass_off: Vec<bool>,
}

/// Sets each param's uniform offset (WGSL uniform layout: scalars align 4, vec4 align 16) and returns the size.
pub(crate) fn layout(params: &mut [Param]) -> u32 {
    let mut cur = 0u32;
    for p in params.iter_mut() {
        let (align, size) = match p.ty {
            ParamType::Color | ParamType::Vec4 => (16, 16),
            _ => (4, 4),
        };
        p.offset = cur.next_multiple_of(align);
        cur = p.offset + size;
    }
    cur.next_multiple_of(16).max(16)
}

fn clampf(p: &Param, v: f32) -> f32 {
    let v = if v.is_finite() { v } else { 0.0 };
    let v = p.min.map_or(v, |m| v.max(m));
    p.max.map_or(v, |m| v.min(m))
}

impl Pack {
    pub fn default_state(&self) -> State {
        State {
            values: self.params.iter().map(|p| self.clamp(p, p.default)).collect(),
            pass_off: vec![false; self.passes.len()],
        }
    }

    fn clamp(&self, p: &Param, v: Value) -> Value {
        match (p.ty, v) {
            (ParamType::Bool, Value::Int(i)) => Value::Int(i32::from(i != 0)),
            (ParamType::Enum, Value::Int(i)) => Value::Int(i.clamp(0, p.options.len().saturating_sub(1) as i32)),
            (ParamType::Lut, Value::Int(i)) => Value::Int(i.clamp(-1, self.luts.len() as i32 - 1)),
            (ParamType::Int, Value::Int(i)) => {
                let i = p.min.map_or(i, |m| i.max(m.ceil() as i32));
                Value::Int(p.max.map_or(i, |m| i.min(m.floor() as i32)))
            }
            (_, Value::Float(f)) => Value::Float(clampf(p, f)),
            (_, Value::Vec4(v)) => Value::Vec4(v.map(|c| clampf(p, c))),
            (_, v) => v,
        }
    }

    fn set(&self, st: &mut State, name: &str, v: Value) -> Result<(), SetError> {
        let k = self.param_index(name).ok_or(SetError::NoSuchParam)?;
        let p = &self.params[k];
        let ok = matches!(
            (p.ty, v),
            (ParamType::Float, Value::Float(_))
                | (ParamType::Color | ParamType::Vec4, Value::Vec4(_))
                | (ParamType::Bool | ParamType::Int | ParamType::Enum | ParamType::Lut, Value::Int(_))
        );
        if !ok {
            return Err(SetError::WrongType);
        }
        st.values[k] = self.clamp(p, v);
        Ok(())
    }

    pub fn set_float(&self, st: &mut State, name: &str, v: f32) -> Result<(), SetError> {
        self.set(st, name, Value::Float(v))
    }

    pub fn set_int(&self, st: &mut State, name: &str, v: i32) -> Result<(), SetError> {
        self.set(st, name, Value::Int(v))
    }

    pub fn set_vec4(&self, st: &mut State, name: &str, v: [f32; 4]) -> Result<(), SetError> {
        self.set(st, name, Value::Vec4(v))
    }

    pub fn get(&self, st: &State, name: &str) -> Option<Value> {
        self.param_index(name).map(|k| st.values[k])
    }

    /// Sets every parameter bound to the host key `tmvs.<key>`; packs without it stay as they are.
    pub fn set_tmvs(&self, st: &mut State, key: &str, v: f32) {
        for (p, old) in self.params.iter().zip(&mut st.values) {
            if p.host.as_deref().and_then(|h| h.strip_prefix("tmvs.")) == Some(key) {
                match old {
                    Value::Float(f) => *f = v,
                    Value::Int(i) => *i = v.round() as i32,
                    Value::Vec4(_) => {}
                }
            }
        }
    }

    /// `struct Params` as the uniform buffer holds it.
    pub fn uniform(&self, st: &State) -> Vec<u8> {
        let mut b = vec![0u8; self.uniform_size as usize];
        for (p, v) in self.params.iter().zip(&st.values) {
            let o = p.offset as usize;
            match v {
                Value::Int(i) => b[o..o + 4].copy_from_slice(&i.to_le_bytes()),
                Value::Float(f) => b[o..o + 4].copy_from_slice(&f.to_le_bytes()),
                Value::Vec4(v) => {
                    for (k, c) in v.iter().enumerate() {
                        b[o + 4 * k..o + 4 * k + 4].copy_from_slice(&c.to_le_bytes());
                    }
                }
            }
        }
        b
    }

    pub fn pass_enabled(&self, st: &State, pass: usize) -> bool {
        let p = &self.passes[pass];
        !st.pass_off[pass] && p.enabled_by.is_none_or(|k| st.values[k] == Value::Int(1))
    }

    /// Whether a `skip_if` condition holds; `mode`: `frame.mode.y`, `.z` and `.w`.
    pub fn pass_skipped(&self, st: &State, pass: usize, mode: [u32; 3]) -> bool {
        self.passes[pass].skip_if.iter().any(|c| match *c {
            crate::SkipIf::Mode(k, cmp, n) => cmp.test(i64::from(mode[k - 1]), n),
            crate::SkipIf::Param(k, cmp, n) => match st.values[k] {
                Value::Int(v) => cmp.test(i64::from(v), n),
                _ => false,
            },
            crate::SkipIf::ParamF(k, cmp, bits) => match st.values[k] {
                Value::Float(v) => cmp.test(v, f32::from_bits(bits)),
                _ => false,
            },
        })
    }

    /// Whether the host runs the pass this frame.
    pub fn pass_runs(&self, st: &State, pass: usize, mode: [u32; 3]) -> bool {
        self.pass_enabled(st, pass) && !self.pass_skipped(st, pass, mode)
    }

    /// The LUT a `lut:@Param` input binds (`None`: the param says none; the renderer binds a neutral one).
    pub fn lut_choice(&self, st: &State, input: Input) -> Option<usize> {
        match input {
            Input::Lut(k) => Some(k),
            Input::LutParam(k) => match st.values[k] {
                Value::Int(i) if i >= 0 && (i as usize) < self.luts.len() => Some(i as usize),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn host_params(&self, st: &State) -> HostParams {
        let mut h = HostParams::default();
        for (p, v) in self.params.iter().zip(&st.values) {
            let f = match v {
                Value::Float(f) => *f,
                Value::Int(i) => *i as f32,
                Value::Vec4(v) => v[0],
            };
            if let Some(i) = p.host.as_deref().and_then(crate::tmvs_host_index) {
                h.tmvs.0[i] = Some(match v {
                    Value::Vec4(v) => *v,
                    _ => [f, 0.0, 0.0, 0.0],
                });
                continue;
            }
            match p.host.as_deref() {
                Some("improved.shafts") => h.shafts = Some(f),
                Some("improved.shaft_decay") => h.shaft_decay = Some(f),
                Some("improved.ao") => h.ao = Some(f),
                Some("improved.glow") => h.glow = Some(f),
                _ => {}
            }
        }
        h
    }
}
