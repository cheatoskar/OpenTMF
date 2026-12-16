//! Encoder thread with a bounded queue and a buffer pool: the renderer keeps working on the next
//! frame while the previous one is encoded; when the encoder is slower, `submit` blocks.

use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::encoder::{EncodeSummary, VideoEncoder};
use crate::error::{Result, VideoError};

type SharedError = Arc<Mutex<Option<VideoError>>>;

pub struct EncodeWorker {
    tx: Option<SyncSender<Vec<u8>>>,
    free: Receiver<Vec<u8>>,
    handle: Option<JoinHandle<Result<EncodeSummary>>>,
    error: SharedError,
    frame_bytes: usize,
    allocated: usize,
    max_buffers: usize,
}

impl EncodeWorker {
    /// `depth` frames wait in the queue; `depth + 2` buffers exist (one being filled, one being encoded).
    pub fn spawn(mut encoder: Box<dyn VideoEncoder>, frame_bytes: usize, depth: usize) -> Self {
        let (tx, rx) = sync_channel::<Vec<u8>>(depth.max(1));
        let (free_tx, free) = std::sync::mpsc::channel::<Vec<u8>>();
        let error: SharedError = Arc::new(Mutex::new(None));
        let worker_error = error.clone();
        let handle = std::thread::Builder::new()
            .name("tmf-video-encode".into())
            .spawn(move || {
                for buf in rx {
                    if worker_error.lock().unwrap().is_none()
                        && let Err(e) = encoder.write_frame(&buf) {
                            *worker_error.lock().unwrap() = Some(e);
                        }
                    let _ = free_tx.send(buf);
                }
                match worker_error.lock().unwrap().take() {
                    Some(e) => {
                        encoder.abort();
                        Err(e)
                    }
                    None => encoder.finish(),
                }
            })
            .expect("spawn encoder thread");
        Self { tx: Some(tx), free, handle: Some(handle), error, frame_bytes, allocated: 0, max_buffers: depth.max(1) + 2 }
    }

    fn check(&self) -> Result<()> {
        let slot = self.error.lock().unwrap();
        match slot.as_ref() {
            // The failure stays for `finish`, which reports the original error.
            Some(e) => Err(VideoError::Encode(e.to_string())),
            None => Ok(()),
        }
    }

    /// A zeroed-or-recycled buffer of `frame_bytes`; blocks while all buffers are in flight.
    pub fn acquire(&mut self) -> Result<Vec<u8>> {
        self.check()?;
        match self.free.try_recv() {
            Ok(b) => Ok(b),
            Err(TryRecvError::Empty) if self.allocated < self.max_buffers => {
                self.allocated += 1;
                Ok(vec![0; self.frame_bytes])
            }
            Err(_) => {
                let b = self.free.recv().map_err(|_| VideoError::Encode("encoder thread ended".into()))?;
                self.check()?;
                Ok(b)
            }
        }
    }

    pub fn submit(&mut self, frame: Vec<u8>) -> Result<()> {
        self.check()?;
        self.tx
            .as_ref()
            .ok_or_else(|| VideoError::Encode("worker closed".into()))?
            .send(frame)
            .map_err(|_| VideoError::Encode("encoder thread ended".into()))
    }

    /// Closes the queue, waits for the remaining frames and finalises the file.
    pub fn finish(mut self) -> Result<EncodeSummary> {
        drop(self.tx.take());
        self.handle.take().expect("handle").join().map_err(|_| VideoError::Encode("encoder thread panicked".into()))?
    }

    /// Stops after the current frame and removes the partial output.
    pub fn abort(mut self) {
        *self.error.lock().unwrap() = Some(VideoError::Cancelled);
        drop(self.tx.take());
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for EncodeWorker {
    fn drop(&mut self) {
        if self.handle.is_some() {
            *self.error.lock().unwrap() = Some(VideoError::Cancelled);
            drop(self.tx.take());
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::accum::OutputFormat;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    struct Mock {
        seen: Arc<AtomicUsize>,
        fail_at: Option<usize>,
        delay: Duration,
    }

    impl VideoEncoder for Mock {
        fn input_format(&self) -> OutputFormat {
            OutputFormat::Rgb8
        }
        fn write_frame(&mut self, frame: &[u8]) -> Result<()> {
            std::thread::sleep(self.delay);
            let n = self.seen.fetch_add(1, Ordering::SeqCst);
            assert_eq!(frame[0] as usize, n % 256, "frames arrive in order");
            if self.fail_at == Some(n) {
                return Err(VideoError::Encode("boom".into()));
            }
            Ok(())
        }
        fn finish(self: Box<Self>) -> Result<EncodeSummary> {
            Ok(EncodeSummary { frames: self.seen.load(Ordering::SeqCst) as u64, output: PathBuf::new(), ..Default::default() })
        }
        fn abort(self: Box<Self>) {}
        fn description(&self) -> String {
            "mock".into()
        }
    }

    #[test]
    fn frames_arrive_in_order_and_buffers_are_recycled() {
        let seen = Arc::new(AtomicUsize::new(0));
        let mut w = EncodeWorker::spawn(Box::new(Mock { seen: seen.clone(), fail_at: None, delay: Duration::from_millis(1) }), 8, 2);
        for i in 0..40usize {
            let mut b = w.acquire().unwrap();
            b[0] = (i % 256) as u8;
            w.submit(b).unwrap();
        }
        assert!(w.allocated <= 4);
        assert_eq!(w.finish().unwrap().frames, 40);
    }

    #[test]
    fn queue_is_bounded() {
        let seen = Arc::new(AtomicUsize::new(0));
        let mut w = EncodeWorker::spawn(Box::new(Mock { seen: seen.clone(), fail_at: None, delay: Duration::from_millis(30) }), 8, 1);
        let t = std::time::Instant::now();
        for i in 0..6usize {
            let mut b = w.acquire().unwrap();
            b[0] = i as u8;
            w.submit(b).unwrap();
        }
        // 6 frames at 30 ms with room for 3 buffers: the producer had to wait for the encoder
        assert!(t.elapsed() >= Duration::from_millis(60), "{:?}", t.elapsed());
        w.finish().unwrap();
    }

    #[test]
    fn encoder_errors_surface() {
        let seen = Arc::new(AtomicUsize::new(0));
        let mut w = EncodeWorker::spawn(Box::new(Mock { seen, fail_at: Some(2), delay: Duration::ZERO }), 8, 1);
        let mut failed = false;
        for i in 0..50usize {
            let r = w.acquire().and_then(|mut b| {
                b[0] = (i % 256) as u8;
                w.submit(b)
            });
            if r.is_err() {
                failed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(failed);
        assert!(w.finish().is_err());
    }
}
