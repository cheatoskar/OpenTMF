//! The device of the renderers with a memory for what is expensive to make: shader modules, layouts and render
//! pipelines asked for again with the same description are handed out again, so a set prepared on another thread
//! (`crate::renderer::warm`) costs the render thread only the lookups. Every pipeline goes through one cache file.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

type Key = (u64, u64);
/// `None`: it failed; whoever asks makes it anew and gets the error into the own error scope.
type Cell<T> = Arc<OnceLock<Option<T>>>;

/// Entries before the memory starts over (a developer's pack reloaded again and again).
const MAX_PIPELINES: usize = 1500;
/// A larger cache file is not read but started anew.
const MAX_CACHE_BYTES: u64 = 64 << 20;
/// Cache files kept, the last used first (one per adapter, driver and program version).
const CACHE_FILES: usize = 6;
/// Side of the textures a dry run gets: its commands are never submitted.
const DRY_SIDE: u32 = 64;

struct Made {
    pipe: wgpu::RenderPipeline,
    /// The key holds their addresses.
    _parts: (Option<wgpu::PipelineLayout>, wgpu::ShaderModule, Option<wgpu::ShaderModule>),
}

pub(crate) struct Memo {
    device: wgpu::Device,
    pub(crate) adapter: Option<wgpu::Adapter>,
    cache: Option<PipeCache>,
    modules: Mutex<HashMap<Key, Cell<wgpu::ShaderModule>>>,
    bgls: Mutex<HashMap<Key, wgpu::BindGroupLayout>>,
    layouts: Mutex<HashMap<Key, wgpu::PipelineLayout>>,
    pipes: Mutex<HashMap<Key, Cell<Made>>>,
    blobs: Mutex<HashMap<&'static str, Arc<OnceLock<Arc<Vec<u8>>>>>>,
    placeholder: OnceLock<wgpu::RenderPipeline>,
    epoch: AtomicU32,
    /// Pipelines compiled so far.
    compiled: AtomicU32,
}

static MEMOS: Mutex<Vec<Weak<Memo>>> = Mutex::new(Vec::new());

#[derive(Clone)]
pub(crate) struct Dev {
    memo: Arc<Memo>,
    /// Dry run: pipelines not made yet are only noted here.
    plan: Option<Arc<Mutex<Vec<Planned>>>>,
}

impl std::ops::Deref for Dev {
    type Target = wgpu::Device;
    fn deref(&self) -> &wgpu::Device {
        &self.memo.device
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn key_of(f: impl Fn(&mut std::hash::DefaultHasher)) -> Key {
    let half = |salt: u8| {
        let mut h = std::hash::DefaultHasher::new();
        salt.hash(&mut h);
        f(&mut h);
        h.finish()
    };
    (half(1), half(2))
}

fn stage_hash(h: &mut impl Hasher, module: &wgpu::ShaderModule, entry: Option<&str>, o: &wgpu::PipelineCompilationOptions<'_>) {
    module.hash(h);
    entry.hash(h);
    for (name, v) in o.constants {
        (name, v.to_bits()).hash(h);
    }
    o.constants.len().hash(h);
    o.zero_initialize_workgroup_memory.hash(h);
}

fn pipeline_key(d: &wgpu::RenderPipelineDescriptor<'_>) -> Key {
    key_of(|h| {
        d.label.hash(h);
        d.layout.hash(h);
        stage_hash(h, d.vertex.module, d.vertex.entry_point, &d.vertex.compilation_options);
        d.vertex.buffers.hash(h);
        d.fragment.is_some().hash(h);
        if let Some(f) = &d.fragment {
            stage_hash(h, f.module, f.entry_point, &f.compilation_options);
            f.targets.hash(h);
        }
        d.primitive.hash(h);
        d.depth_stencil.hash(h);
        d.multisample.hash(h);
        d.multiview_mask.hash(h);
    })
}

/// Runs `f` with every kind of error caught; true: it raised none.
pub(crate) fn caught<T>(device: &wgpu::Device, f: impl FnOnce() -> T) -> (T, bool) {
    use wgpu::ErrorFilter as F;
    let scopes = [F::OutOfMemory, F::Internal, F::Validation].map(|f| device.push_error_scope(f));
    let r = f();
    let mut ok = true;
    for s in scopes.into_iter().rev() {
        ok &= pollster::block_on(s.pop()).is_none();
    }
    (r, ok)
}

/// The remembered layout, or a new one; one with an error is not kept, so every caller gets the error.
fn kept<T: Clone>(device: &wgpu::Device, map: &Mutex<HashMap<Key, T>>, key: Key, make: impl Fn() -> T) -> T {
    let mut map = lock(map);
    if let Some(v) = map.get(&key) {
        return v.clone();
    }
    let (v, ok) = caught(device, &make);
    if !ok {
        return make();
    }
    map.insert(key, v.clone());
    v
}

impl Dev {
    pub(crate) fn open(device: &wgpu::Device, adapter: Option<&wgpu::Adapter>) -> Dev {
        let mut all = lock(&MEMOS);
        all.retain(|m| m.strong_count() > 0);
        if let Some(memo) = all.iter().filter_map(Weak::upgrade).find(|m| m.device == *device) {
            return Dev { memo, plan: None };
        }
        let memo = Arc::new(Memo {
            device: device.clone(),
            adapter: adapter.cloned(),
            cache: PipeCache::open(device, adapter),
            modules: Default::default(),
            bgls: Default::default(),
            layouts: Default::default(),
            pipes: Default::default(),
            blobs: Default::default(),
            placeholder: OnceLock::new(),
            epoch: AtomicU32::new(0),
            compiled: AtomicU32::new(0),
        });
        all.push(Arc::downgrade(&memo));
        Dev { memo, plan: None }
    }

    /// The same device for a dry run, which finds out what a frame needs (`take_plan`).
    pub(crate) fn dry(&self) -> Dev {
        Dev { memo: self.memo.clone(), plan: Some(Default::default()) }
    }

    pub(crate) fn adapter(&self) -> Option<&wgpu::Adapter> {
        self.memo.adapter.as_ref()
    }

    /// Goes up when the memory was cleared.
    pub(crate) fn epoch(&self) -> u32 {
        self.memo.epoch.load(Relaxed)
    }

    #[cfg(test)]
    pub(crate) fn compiled(&self) -> u32 {
        self.memo.compiled.load(Relaxed)
    }

    pub(crate) fn take_plan(&self) -> Vec<Planned> {
        self.plan.as_ref().map(|p| std::mem::take(&mut *lock(p))).unwrap_or_default()
    }

    pub(crate) fn create_texture(&self, desc: &wgpu::TextureDescriptor<'_>) -> wgpu::Texture {
        if self.plan.is_none() || desc.dimension != wgpu::TextureDimension::D2 {
            return self.memo.device.create_texture(desc);
        }
        let mut d = desc.clone();
        d.size.width = d.size.width.min(DRY_SIDE);
        d.size.height = d.size.height.min(DRY_SIDE);
        d.mip_level_count = d.mip_level_count.min(d.size.max_mips(d.dimension));
        self.memo.device.create_texture(&d)
    }

    fn module(&self, desc: wgpu::ShaderModuleDescriptor<'_>, checks: wgpu::ShaderRuntimeChecks, make: impl Fn(wgpu::ShaderModuleDescriptor<'_>) -> wgpu::ShaderModule) -> wgpu::ShaderModule {
        let desc = salted(desc);
        let wgpu::ShaderSource::Wgsl(src) = &desc.source else { return make(desc) };
        let key = key_of(|h| {
            (desc.label, src.as_ref()).hash(h);
            (checks.bounds_checks, checks.force_loop_bounding).hash(h);
        });
        let cell = lock(&self.memo.modules).entry(key).or_default().clone();
        let made = cell.get_or_init(|| {
            let (m, ok) = caught(&self.memo.device, || make(desc.clone()));
            ok.then_some(m)
        });
        match made {
            Some(m) => m.clone(),
            None => make(desc),
        }
    }

    pub(crate) fn create_shader_module(&self, desc: wgpu::ShaderModuleDescriptor<'_>) -> wgpu::ShaderModule {
        self.module(desc, wgpu::ShaderRuntimeChecks::checked(), |d| self.memo.device.create_shader_module(d))
    }

    /// # Safety
    /// As `wgpu::Device::create_shader_module_trusted`.
    pub(crate) unsafe fn create_shader_module_trusted(&self, desc: wgpu::ShaderModuleDescriptor<'_>, checks: wgpu::ShaderRuntimeChecks) -> wgpu::ShaderModule {
        // SAFETY: passed on to the caller.
        self.module(desc, checks, |d| unsafe { self.memo.device.create_shader_module_trusted(d, checks) })
    }

    pub(crate) fn create_bind_group_layout(&self, desc: &wgpu::BindGroupLayoutDescriptor<'_>) -> wgpu::BindGroupLayout {
        let key = key_of(|h| (desc.label, desc.entries).hash(h));
        kept(&self.memo.device, &self.memo.bgls, key, || self.memo.device.create_bind_group_layout(desc))
    }

    pub(crate) fn create_pipeline_layout(&self, desc: &wgpu::PipelineLayoutDescriptor<'_>) -> wgpu::PipelineLayout {
        let key = key_of(|h| (desc.label, desc.bind_group_layouts, desc.immediate_size).hash(h));
        kept(&self.memo.device, &self.memo.layouts, key, || self.memo.device.create_pipeline_layout(desc))
    }

    pub(crate) fn create_render_pipeline(&self, desc: &wgpu::RenderPipelineDescriptor<'_>) -> wgpu::RenderPipeline {
        let key = pipeline_key(desc);
        let desc = wgpu::RenderPipelineDescriptor { cache: self.memo.cache.as_ref().map(|c| &c.cache), ..desc.clone() };
        if let Some(plan) = &self.plan {
            if let Some(Some(m)) = lock(&self.memo.pipes).get(&key).and_then(|c| c.get()) {
                return m.pipe.clone();
            }
            let mut plan = lock(plan);
            if !plan.iter().any(|p| p.key == key) {
                plan.push(Planned::new(key, &desc));
            }
            return self.placeholder();
        }
        let cell = {
            let mut pipes = lock(&self.memo.pipes);
            if pipes.len() >= MAX_PIPELINES && !pipes.contains_key(&key) {
                pipes.clear();
                self.memo.epoch.fetch_add(1, Relaxed);
            }
            pipes.entry(key).or_default().clone()
        };
        let made = cell.get_or_init(|| {
            crate::activity::pipelines();
            self.memo.compiled.fetch_add(1, Relaxed);
            let t = std::time::Instant::now();
            let (pipe, ok) = caught(&self.memo.device, || self.memo.device.create_render_pipeline(&desc));
            if log_pipelines() {
                let who = std::thread::current().name().unwrap_or("?").to_string();
                eprintln!("pipeline {:7.1} ms  {who}  {} {}", t.elapsed().as_secs_f64() * 1e3, desc.label.unwrap_or(""), if ok { "" } else { "FAILED" });
            }
            ok.then(|| Made { pipe, _parts: (desc.layout.cloned(), desc.vertex.module.clone(), desc.fragment.as_ref().map(|f| f.module.clone())) })
        });
        match made {
            Some(m) => m.pipe.clone(),
            None => self.memo.device.create_render_pipeline(&desc),
        }
    }

    /// Bytes computed once per device (tables a look needs).
    pub(crate) fn once(&self, name: &'static str, make: impl FnOnce() -> Vec<u8>) -> Arc<Vec<u8>> {
        let cell = lock(&self.memo.blobs).entry(name).or_default().clone();
        cell.get_or_init(|| Arc::new(make())).clone()
    }

    /// Stands in for a pipeline a dry run only noted; its passes are never submitted.
    fn placeholder(&self) -> wgpu::RenderPipeline {
        self.memo
            .placeholder
            .get_or_init(|| {
                let d = &self.memo.device;
                let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("tmf-render-placeholder"),
                    source: wgpu::ShaderSource::Wgsl("@vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }\n@fragment fn fs() -> @location(0) vec4<f32> { return vec4<f32>(0.0); }\n".into()),
                });
                let target = wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend: None, write_mask: wgpu::ColorWrites::ALL };
                d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("tmf-render-placeholder"),
                    layout: None,
                    vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                    fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[Some(target)] }),
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            })
            .clone()
    }

    /// Makes the planned pipelines on `threads` threads, behind a running game with `low` priority; `stop` ends it after
    /// the ones in the works.
    pub(crate) fn make_all(&self, plan: &[Planned], threads: usize, low: bool, stop: &AtomicBool) {
        let dev = Dev { memo: self.memo.clone(), plan: None };
        let next = AtomicUsize::new(0);
        let work = || {
            crate::activity::quiet_thread();
            if low {
                background_priority();
            }
            while let Some(p) = plan.get(next.fetch_add(1, Relaxed)) {
                if stop.load(Relaxed) {
                    return;
                }
                p.make(&dev);
            }
        };
        std::thread::scope(|s| {
            for i in 0..threads.min(plan.len()) {
                let _ = std::thread::Builder::new().name(format!("tmf-render-pipe{i}")).spawn_scoped(s, work);
            }
        });
    }

    pub(crate) fn save_cache(&self) {
        if let Some(c) = &self.memo.cache {
            c.save();
        }
    }

    /// `save_cache` on a thread of its own.
    pub(crate) fn save_cache_later(&self) {
        if self.memo.cache.is_some() && self.plan.is_none() {
            let dev = self.clone();
            let _ = std::thread::Builder::new().name("tmf-render-cache".into()).spawn(move || dev.save_cache());
        }
    }
}

struct Stage {
    module: wgpu::ShaderModule,
    entry: Option<String>,
    constants: Vec<(String, f64)>,
    zero_init: bool,
}

impl Stage {
    fn new(module: &wgpu::ShaderModule, entry: Option<&str>, o: &wgpu::PipelineCompilationOptions<'_>) -> Stage {
        Stage {
            module: module.clone(),
            entry: entry.map(str::to_string),
            constants: o.constants.iter().map(|(n, v)| (n.to_string(), *v)).collect(),
            zero_init: o.zero_initialize_workgroup_memory,
        }
    }

    fn constants(&self) -> Vec<(&str, f64)> {
        self.constants.iter().map(|(n, v)| (n.as_str(), *v)).collect()
    }
}

/// A `wgpu::RenderPipelineDescriptor` that owns its parts.
pub(crate) struct Planned {
    key: Key,
    label: Option<String>,
    layout: Option<wgpu::PipelineLayout>,
    vertex: Stage,
    buffers: Vec<Option<(u64, wgpu::VertexStepMode, Vec<wgpu::VertexAttribute>)>>,
    fragment: Option<(Stage, Vec<Option<wgpu::ColorTargetState>>)>,
    primitive: wgpu::PrimitiveState,
    depth_stencil: Option<wgpu::DepthStencilState>,
    multisample: wgpu::MultisampleState,
    multiview_mask: Option<std::num::NonZeroU32>,
}

impl Planned {
    fn new(key: Key, d: &wgpu::RenderPipelineDescriptor<'_>) -> Planned {
        Planned {
            key,
            label: d.label.map(str::to_string),
            layout: d.layout.cloned(),
            vertex: Stage::new(d.vertex.module, d.vertex.entry_point, &d.vertex.compilation_options),
            buffers: d.vertex.buffers.iter().map(|b| b.as_ref().map(|b| (b.array_stride, b.step_mode, b.attributes.to_vec()))).collect(),
            fragment: d.fragment.as_ref().map(|f| (Stage::new(f.module, f.entry_point, &f.compilation_options), f.targets.to_vec())),
            primitive: d.primitive,
            depth_stencil: d.depth_stencil.clone(),
            multisample: d.multisample,
            multiview_mask: d.multiview_mask,
        }
    }

    fn make(&self, dev: &Dev) {
        let options = |zero_init, constants| wgpu::PipelineCompilationOptions { constants, zero_initialize_workgroup_memory: zero_init };
        let buffers: Vec<_> = self
            .buffers
            .iter()
            .map(|b| b.as_ref().map(|(array_stride, step_mode, a)| wgpu::VertexBufferLayout { array_stride: *array_stride, step_mode: *step_mode, attributes: a }))
            .collect();
        let vc = self.vertex.constants();
        let fc = self.fragment.as_ref().map(|f| f.0.constants()).unwrap_or_default();
        dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: self.label.as_deref(),
            layout: self.layout.as_ref(),
            vertex: wgpu::VertexState {
                module: &self.vertex.module,
                entry_point: self.vertex.entry.as_deref(),
                compilation_options: options(self.vertex.zero_init, &vc),
                buffers: &buffers,
            },
            fragment: self.fragment.as_ref().map(|(s, targets)| wgpu::FragmentState {
                module: &s.module,
                entry_point: s.entry.as_deref(),
                compilation_options: options(s.zero_init, &fc),
                targets,
            }),
            primitive: self.primitive,
            depth_stencil: self.depth_stencil.clone(),
            multisample: self.multisample,
            multiview_mask: self.multiview_mask,
            cache: None,
        });
    }
}

fn log_pipelines() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TMF_PIPE_LOG").is_some())
}

/// `TMF_SHADER_SALT=<number>` (measurements): every shader gets a write the compiler drops, so the driver's own cache
/// does not know it and the first compilation is measured.
fn salt() -> Option<u32> {
    static SALT: OnceLock<Option<u32>> = OnceLock::new();
    *SALT.get_or_init(|| std::env::var("TMF_SHADER_SALT").ok()?.trim().parse().ok())
}

fn salted(desc: wgpu::ShaderModuleDescriptor<'_>) -> wgpu::ShaderModuleDescriptor<'_> {
    let (Some(salt), wgpu::ShaderSource::Wgsl(src)) = (salt(), &desc.source) else { return desc };
    let mut out = String::new();
    let mut rest = src.as_ref();
    while let Some(at) = ["@fragment", "@vertex"].iter().filter_map(|a| rest.find(a)).min() {
        let Some(open) = rest[at..].find('{') else { break };
        out.push_str(&rest[..at + open + 1]);
        out.push_str(" tmf_salt = tmf_salt + 1u; ");
        rest = &rest[at + open + 1..];
    }
    out.push_str(rest);
    // At the end: directives have to stay first.
    out.push_str(&format!("\nvar<private> tmf_salt: u32 = {salt}u;\n"));
    wgpu::ShaderModuleDescriptor { label: desc.label, source: wgpu::ShaderSource::Wgsl(out.into()) }
}

/// The game goes first where the cores are short.
pub(crate) fn background_priority() {
    // A test on a machine full of compilers would never end.
    #[cfg(all(windows, not(test)))]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
        }
        const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
        // SAFETY: the pseudo handle of the calling thread is always valid.
        unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
    }
}

/// On-disk pipeline cache (Vulkan only): the driver's compiled pipelines, keyed by adapter and by the program's own
/// shader sources so that stale entries do not pile up. Lives in the cache folder of `tmf-paths`.
struct PipeCache {
    cache: wgpu::PipelineCache,
    path: std::path::PathBuf,
    /// Bytes on disk; locked while a save runs.
    saved: Mutex<usize>,
}

impl PipeCache {
    fn open(device: &wgpu::Device, adapter: Option<&wgpu::Adapter>) -> Option<Self> {
        if !device.features().contains(wgpu::Features::PIPELINE_CACHE) {
            return None;
        }
        let key = wgpu::util::pipeline_cache_key(&adapter?.get_info())?;
        let sources = [
            crate::renderer::shader_source(true, 0),
            crate::tmvs::source(),
            crate::particles::source(),
            concat!(include_str!("pack_host.wgsl"), include_str!("improved_post.wgsl"), include_str!("improved_hdr.wgsl")).to_string(),
            salt().map(|s| s.to_string()).unwrap_or_default(),
        ];
        let hash = sources.iter().flat_map(|s| s.bytes()).fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        let dir = tmf_paths::cache_dir()?.join("pipeline-cache");
        let path = dir.join(format!("{key}_{hash:016x}.bin"));
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_CACHE_BYTES) {
            let _ = std::fs::remove_file(&path);
        }
        let data = std::fs::read(&path).ok();
        if data.is_some()
            && let Ok(f) = std::fs::OpenOptions::new().append(true).open(&path)
        {
            // The files are kept by their last use.
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        prune(&dir, &path);
        // SAFETY: the data is only ever written by `save` from `PipelineCache::get_data`; the file name
        // carries the adapter key and wgpu/the driver validate the rest (fallback: empty cache).
        let cache = unsafe {
            device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
                label: Some("tmf-render-pipelines"),
                data: data.as_deref(),
                fallback: true,
            })
        };
        Some(PipeCache { cache, path, saved: Mutex::new(data.map_or(0, |d| d.len())) })
    }

    /// Writes the cache back when it grew (a failure only costs the next start's compile time).
    fn save(&self) {
        let mut saved = lock(&self.saved);
        let Some(data) = self.cache.get_data() else { return };
        if data.len() <= *saved {
            return;
        }
        let tmp = self.path.with_extension("tmp");
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::write(&tmp, &data).is_ok() && std::fs::rename(&tmp, &self.path).is_ok() {
            *saved = data.len();
        }
    }
}

/// Removes all but the last used cache files (every program version leaves one).
fn prune(dir: &std::path::Path, current: &std::path::Path) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<_> = list
        .flatten()
        .map(|e| (e.path(), e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH)))
        .filter(|(p, _)| {
            p != current && p.extension().is_some_and(|e| e == "bin") && p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("wgpu_pipeline_cache_"))
        })
        .collect();
    files.sort_by(|a, b| b.1.cmp(&a.1));
    for (p, _) in files.into_iter().skip(CACHE_FILES - 1) {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_keeps_the_last_used_and_foreign_files() {
        let dir = std::env::temp_dir().join(format!("tmf-prune-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = |n: &str, age: u64| {
            let p = dir.join(n);
            std::fs::write(&p, b"x").unwrap();
            let t = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
            std::fs::OpenOptions::new().append(true).open(&p).unwrap().set_modified(t).unwrap();
            p
        };
        let old: Vec<_> = (0..10).map(|i| file(&format!("wgpu_pipeline_cache_vulkan_1_2_{i:016x}.bin"), 100 + i)).collect();
        let current = file("wgpu_pipeline_cache_vulkan_1_2_current.bin", 1000);
        let foreign = file("other.bin", 5000);
        prune(&dir, &current);
        let left: Vec<bool> = old.iter().map(|p| p.exists()).collect();
        assert!(current.exists() && foreign.exists());
        assert_eq!(left, (0..10).map(|i| i < CACHE_FILES - 1).collect::<Vec<_>>());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
