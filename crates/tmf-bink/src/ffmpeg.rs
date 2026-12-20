//! Frame decoding through an external `ffmpeg` (the one the video export uses; not linked, not shipped).
//! Fallback only: the native decoder (`crate::native`) handles every stock file.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;

use crate::{Error, Header};

/// Decoded frames the stream reader may run ahead of playback.
pub(crate) const STREAM_AHEAD: usize = 4;

fn command(path: &Path) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut c = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

/// A runnable ffmpeg with the `binkvideo` decoder.
#[derive(Clone, Debug)]
pub struct Ffmpeg {
    path: PathBuf,
}

impl Ffmpeg {
    /// Explicit path, then `TMF_FFMPEG` / config / data folder (tmf-paths), then `ffmpeg` on PATH.
    pub fn locate(explicit: Option<&Path>) -> Option<Ffmpeg> {
        let mut list: Vec<PathBuf> = explicit.map(Path::to_path_buf).into_iter().collect();
        list.extend(
            tmf_paths::ffmpeg_candidates()
                .into_iter()
                .filter(|p| p.is_file()),
        );
        list.push(PathBuf::from(if cfg!(windows) {
            "ffmpeg.exe"
        } else {
            "ffmpeg"
        }));
        list.into_iter().find_map(|p| Self::probe(&p))
    }

    /// `Some` when `path` starts and lists the Bink video decoder.
    pub fn probe(path: &Path) -> Option<Ffmpeg> {
        let out = command(path)
            .args(["-hide_banner", "-decoders"])
            .stdin(Stdio::null())
            .output()
            .ok()?;
        let list = String::from_utf8_lossy(&out.stdout);
        (out.status.success() && list.split_whitespace().any(|w| w == "binkvideo")).then(|| {
            Ffmpeg {
                path: path.to_path_buf(),
            }
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// [`Ffmpeg::locate`] once per process (probing starts a process); never on Android.
    pub fn shared() -> Option<&'static Ffmpeg> {
        static FOUND: std::sync::OnceLock<Option<Ffmpeg>> = std::sync::OnceLock::new();
        FOUND
            .get_or_init(|| {
                if cfg!(target_os = "android") {
                    return None;
                }
                let f = Ffmpeg::locate(None);
                if f.is_none() {
                    eprintln!("Bink videos: no ffmpeg with the binkvideo decoder, screens stay still");
                }
                f
            })
            .as_ref()
    }

    /// `gray`: header flag bit 17. ffmpeg leaves the chroma planes of such files at 0, which turns RGB green;
    /// the luma alone is the picture.
    fn spawn(&self, data: &Arc<[u8]>, gray: bool) -> Result<(Child, ChildStdout, JoinHandle<()>), Error> {
        let mut child = command(&self.path)
            .args([
                "-hide_banner",
                "-nostdin",
                "-v",
                "error",
                "-f",
                "bink",
                "-i",
                "pipe:0",
            ])
            .args(if gray { &["-vf", "format=gray"][..] } else { &[][..] })
            .args([
                "-map", "0:v:0", "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Error::Ffmpeg(format!("{}: {e}", self.path.display())))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| Error::Ffmpeg("no stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::Ffmpeg("no stdout".into()))?;
        let data = Arc::clone(data);
        // A separate writer keeps ffmpeg from blocking on a full stdout while we are still writing.
        let writer = std::thread::Builder::new()
            .name("tmf-bink-in".into())
            .spawn(move || {
                let _ = stdin.write_all(&data);
            })
            .map_err(|e| Error::Ffmpeg(e.to_string()))?;
        Ok((child, stdout, writer))
    }

    /// Every frame of one loop, RGBA8, rows top to bottom, frames back to back.
    pub fn decode_all(&self, data: &Arc<[u8]>, header: &Header) -> Result<Vec<u8>, Error> {
        let (mut child, mut stdout, writer) = self.spawn(data, header.grayscale())?;
        let mut rgba = Vec::with_capacity(header.rgba_bytes() as usize);
        let read = stdout.read_to_end(&mut rgba);
        let status = child.wait();
        let _ = writer.join();
        read.map_err(|e| Error::Ffmpeg(e.to_string()))?;
        let status = status.map_err(|e| Error::Ffmpeg(e.to_string()))?;
        let want = header.rgba_bytes() as usize;
        if !status.success() || rgba.len() != want {
            return Err(Error::Ffmpeg(format!(
                "ffmpeg exit {:?}, {} of {want} bytes ({} frames of {}x{})",
                status.code(),
                rgba.len(),
                header.frames,
                header.width,
                header.height
            )));
        }
        Ok(rgba)
    }

    /// Endless looping decode on a background thread; for clips too large to keep decoded.
    pub fn stream(&self, data: Arc<[u8]>, header: &Header) -> Result<FrameStream, Error> {
        let (tx, rx) = sync_channel::<Vec<u8>>(STREAM_AHEAD);
        let stop = Arc::new(AtomicBool::new(false));
        let ff = self.clone();
        let frame_bytes = header.frame_bytes();
        // Fail early (missing binary) instead of on the reader thread.
        let gray = header.grayscale();
        let first = self.spawn(&data, gray)?;
        let flag = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("tmf-bink-stream".into())
            .spawn(move || stream_loop(ff, data, gray, first, frame_bytes, &tx, &flag))
            .map_err(|e| Error::Ffmpeg(e.to_string()))?;
        Ok(FrameStream::new(rx, stop, thread))
    }
}

type Running = (Child, ChildStdout, JoinHandle<()>);

fn stream_loop(
    ff: Ffmpeg,
    data: Arc<[u8]>,
    gray: bool,
    first: Running,
    frame_bytes: usize,
    tx: &SyncSender<Vec<u8>>,
    stop: &AtomicBool,
) {
    let mut next = Some(first);
    while !stop.load(Ordering::Relaxed) {
        let Some((mut child, mut stdout, writer)) = next.take().or_else(|| ff.spawn(&data, gray).ok())
        else {
            return;
        };
        let mut frames = 0u64;
        loop {
            let mut buf = vec![0u8; frame_bytes];
            if stdout.read_exact(&mut buf).is_err() {
                break;
            }
            frames += 1;
            let mut item = buf;
            // Blocking send is the back-pressure; poll so a stop request is still seen.
            loop {
                match tx.try_send(item) {
                    Ok(()) => break,
                    Err(TrySendError::Full(back)) => {
                        if stop.load(Ordering::Relaxed) {
                            let _ = child.kill();
                            let _ = child.wait();
                            return;
                        }
                        item = back;
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                    Err(TrySendError::Disconnected(_)) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }
                }
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        let _ = writer.join();
        if frames == 0 {
            return;
        }
    }
}

/// Frames of an endless loop in playback order, decoded on a worker thread; dropping it stops the worker.
pub struct FrameStream {
    rx: Option<Receiver<Vec<u8>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl FrameStream {
    pub(crate) fn new(rx: Receiver<Vec<u8>>, stop: Arc<AtomicBool>, thread: JoinHandle<()>) -> FrameStream {
        FrameStream { rx: Some(rx), stop, thread: Some(thread) }
    }

    /// The next decoded frame, if one is ready.
    pub fn try_next(&self) -> Option<Vec<u8>> {
        self.rx.as_ref()?.try_recv().ok()
    }

    /// Waits for the next frame; `None` when the stream ended (decoder failed).
    pub fn next_blocking(&self) -> Option<Vec<u8>> {
        self.rx.as_ref()?.recv().ok()
    }
}

impl Drop for FrameStream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // A worker blocked on a full channel sees the disconnect.
        drop(self.rx.take());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
