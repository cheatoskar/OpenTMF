//! Native decoder against ffmpeg on a real file: every frame as YUV planes (`-pix_fmt yuv420p`) and as RGBA
//! (`-pix_fmt rgba`, gray files through `format=gray` like the playback fallback). Used by `bink-compare` and the
//! real-data test.

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Instant;

use crate::{Error, Ffmpeg, Header, NativeFrames};

#[derive(Clone, Debug, Default)]
pub struct Diff {
    /// Largest absolute byte difference.
    pub max: u8,
    pub bytes: u64,
    /// Frames with at least one differing byte.
    pub frames: u32,
    /// Differing bytes by size 1, 2, 3 or more (index 0 unused).
    pub hist: [u64; 4],
}

impl Diff {
    fn add(&mut self, a: &[u8], b: &[u8]) {
        let mut any = false;
        for (&x, &y) in a.iter().zip(b) {
            let d = x.abs_diff(y);
            if d != 0 {
                any = true;
                self.bytes += 1;
                self.max = self.max.max(d);
                self.hist[usize::from(d).min(3)] += 1;
            }
        }
        self.frames += u32::from(any);
    }
}

#[derive(Clone, Debug)]
pub struct Comparison {
    pub header: Header,
    pub yuv: Diff,
    pub rgba: Diff,
    /// Frames the native decoder rejected.
    pub errors: u32,
    /// Native decode time per frame (YUV only), milliseconds.
    pub decode_ms: f64,
    /// Native YUV to RGBA time per frame, milliseconds.
    pub convert_ms: f64,
}

impl Comparison {
    pub fn identical(&self) -> bool {
        self.errors == 0 && self.yuv.bytes == 0 && self.rgba.bytes == 0
    }
}

fn ffmpeg_raw(ff: &Path, file: &Path, pix_fmt: &str, gray: bool) -> Result<Vec<u8>, Error> {
    let mut c = Command::new(ff);
    c.args(["-hide_banner", "-nostdin", "-v", "error", "-f", "bink", "-i"])
        .arg(file);
    if gray {
        c.args(["-vf", "format=gray"]);
    }
    let out = c
        .args(["-map", "0:v:0", "-f", "rawvideo", "-pix_fmt", pix_fmt, "pipe:1"])
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| Error::Ffmpeg(e.to_string()))?;
    if !out.status.success() {
        return Err(Error::Ffmpeg(String::from_utf8_lossy(&out.stderr).into_owned()));
    }
    Ok(out.stdout)
}

pub fn compare_with_ffmpeg(ff: &Ffmpeg, file: &Path) -> Result<Comparison, Error> {
    let data: Arc<[u8]> = std::fs::read(file)
        .map_err(|e| Error::Io(format!("{}: {e}", file.display())))?
        .into();
    let mut nf = NativeFrames::new(data)?;
    let h = nf.header().clone();
    let (w, ht) = (h.width as usize, h.height as usize);
    let (cw, ch) = (w.div_ceil(2), ht.div_ceil(2));
    let yuv_frame = w * ht + 2 * cw * ch;
    let ff_yuv = ffmpeg_raw(ff.path(), file, "yuv420p", false)?;
    let ff_rgba = ffmpeg_raw(ff.path(), file, "rgba", h.grayscale())?;
    let frames = h.frames as usize;
    let n = h.frame_bytes();
    if ff_yuv.len() != frames * yuv_frame || ff_rgba.len() != frames * n {
        return Err(Error::Ffmpeg(format!(
            "{} / {} bytes for {frames} frames",
            ff_yuv.len(),
            ff_rgba.len()
        )));
    }
    let mut cmp = Comparison {
        header: h.clone(),
        yuv: Diff::default(),
        rgba: Diff::default(),
        errors: 0,
        decode_ms: 0.0,
        convert_ms: 0.0,
    };
    let mut rgba = vec![0u8; n];
    let mut yuv = vec![0u8; yuv_frame];
    let (mut decode, mut convert) = (0.0, 0.0);
    for f in 0..frames {
        let t = Instant::now();
        if nf.decode_next().is_err() {
            cmp.errors += 1;
        }
        decode += t.elapsed().as_secs_f64();
        let Some(p) = nf.decoder().picture() else { continue };
        let mut o = 0;
        for (plane, (pw, ph)) in [(w, ht), (cw, ch), (cw, ch)].into_iter().enumerate() {
            for row in 0..ph {
                let s = row * p.stride[plane];
                yuv[o..o + pw].copy_from_slice(&p.data[plane][s..s + pw]);
                o += pw;
            }
        }
        cmp.yuv.add(&yuv, &ff_yuv[f * yuv_frame..(f + 1) * yuv_frame]);
        let t = Instant::now();
        nf.rgba(&mut rgba);
        convert += t.elapsed().as_secs_f64();
        cmp.rgba.add(&rgba, &ff_rgba[f * n..(f + 1) * n]);
    }
    cmp.decode_ms = decode * 1000.0 / frames as f64;
    cmp.convert_ms = convert * 1000.0 / frames as f64;
    Ok(cmp)
}

/// Every `.bik` below `dir`, sorted.
pub fn bink_files(dir: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    collect(dir, &mut out);
    out
}

fn collect(path: &Path, out: &mut Vec<std::path::PathBuf>) {
    if path.is_dir() {
        let mut entries: Vec<_> = std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();
        for e in entries {
            collect(&e, out);
        }
    } else if crate::is_bink_path(&path.to_string_lossy()) {
        out.push(path.to_path_buf());
    }
}
