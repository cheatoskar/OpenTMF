//! Background texture loading: workers share one request queue, load, [`prepare`] and upload.
//! Uploading on the workers keeps driver stalls of texture creation (seen up to 75 ms for one
//! 2048² texture on the Arc 140V) off the render thread. Every `FLUSH_BYTES` of uploads the
//! workers submit an empty batch, so staging memory stays bounded while the render thread is
//! not submitting (minimised window, loading screen).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::texture::{TextureError, TextureQuality, TextureSource, prepare_for_gpu};

const FLUSH_BYTES: u64 = 16 << 20;

struct Request {
    slot: u32,
    path: String,
}

pub(crate) struct Uploaded {
    pub texture: wgpu::Texture,
    pub bytes: u64,
}

pub(crate) struct Loaded {
    pub slot: u32,
    pub path: String,
    pub result: Result<Uploaded, TextureError>,
    pub load_time: Duration,
}

pub(crate) struct Loader {
    req_tx: Option<Sender<Request>>,
    res_rx: Receiver<Loaded>,
    stop: Arc<AtomicBool>,
    /// Requested but not yet received.
    pub pending: usize,
}

impl Loader {
    pub fn new(
        source: Arc<dyn TextureSource>,
        gpu: (wgpu::Device, wgpu::Queue),
        threads: usize,
        bc_supported: bool,
        quality: TextureQuality,
    ) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<Request>();
        let (res_tx, res_rx) = mpsc::channel::<Loaded>();
        let req_rx = Arc::new(Mutex::new(req_rx));
        let stop = Arc::new(AtomicBool::new(false));
        let unflushed = Arc::new(AtomicU64::new(0));
        for i in 0..threads.max(1) {
            let unflushed = Arc::clone(&unflushed);
            let req_rx = Arc::clone(&req_rx);
            let res_tx = res_tx.clone();
            let source = Arc::clone(&source);
            let stop = Arc::clone(&stop);
            let (device, queue) = gpu.clone();
            // Not joined: a worker may be inside a slow load; it exits after the current image.
            let _ = std::thread::Builder::new()
                .name(format!("tmf-render-tex{i}"))
                .spawn(move || {
                    loop {
                        let req = {
                            let Ok(rx) = req_rx.lock() else { return };
                            match rx.recv() {
                                Ok(r) => r,
                                Err(_) => return,
                            }
                        };
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let t0 = Instant::now();
                        let result = source.load(&req.path).and_then(|img| {
                            let p = prepare_for_gpu(img, bc_supported, quality).map_err(TextureError::Failed)?;
                            let texture = crate::renderer::upload_texture(&device, &queue, &p, &req.path);
                            let bytes = p.bytes() as u64;
                            if unflushed.fetch_add(bytes, Ordering::Relaxed) + bytes >= FLUSH_BYTES {
                                unflushed.store(0, Ordering::Relaxed);
                                queue.submit(std::iter::empty());
                            }
                            Ok(Uploaded { texture, bytes })
                        });
                        let msg = Loaded {
                            slot: req.slot,
                            path: req.path,
                            result,
                            load_time: t0.elapsed(),
                        };
                        if res_tx.send(msg).is_err() {
                            return;
                        }
                    }
                });
        }
        Loader {
            req_tx: Some(req_tx),
            res_rx,
            stop,
            pending: 0,
        }
    }

    pub fn request(&mut self, slot: u32, path: String) {
        if let Some(tx) = &self.req_tx
            && tx.send(Request { slot, path }).is_ok()
        {
            self.pending += 1;
        }
    }

    pub fn try_recv(&mut self) -> Option<Loaded> {
        let r = self.res_rx.try_recv().ok();
        if r.is_some() {
            self.pending -= 1;
        }
        r
    }

    pub fn recv_timeout(&mut self, d: Duration) -> Option<Loaded> {
        match self.res_rx.recv_timeout(d) {
            Ok(r) => {
                self.pending -= 1;
                Some(r)
            }
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => None,
        }
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.req_tx = None;
    }
}
