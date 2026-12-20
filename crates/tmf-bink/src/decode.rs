//! Frames of a Bink file through the native decoder ([`crate::native`]), looping like the ffmpeg path
//! (fresh decoder state at every loop start).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::sync_channel;

use crate::ffmpeg::STREAM_AHEAD;
use crate::native::{Decoder, video_packet};
use crate::{Error, FrameStream, Header};

pub struct NativeFrames {
    data: Arc<[u8]>,
    header: Header,
    dec: Decoder,
    next: u32,
}

impl NativeFrames {
    /// Fails for revisions the native decoder does not handle (Bink 1 `b`) and for broken headers.
    pub fn new(data: Arc<[u8]>) -> Result<NativeFrames, Error> {
        let header = crate::check(&data)?;
        let dec = Decoder::new(&header)?;
        Ok(NativeFrames {
            data,
            header,
            dec,
            next: 0,
        })
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Index of the frame the next [`NativeFrames::decode_next`] decodes.
    pub fn position(&self) -> u32 {
        self.next
    }

    /// Decodes the next frame (wrapping to frame 0 after the last) and returns its index; the picture is in
    /// [`NativeFrames::decoder`]. On a broken frame the previous picture stays.
    pub fn decode_next(&mut self) -> Result<u32, Error> {
        if self.next >= self.header.frames {
            self.next = 0;
        }
        if self.next == 0 {
            self.dec.reset();
        }
        let i = self.next;
        self.next += 1;
        let packet = video_packet(&self.data, &self.header, i)?;
        self.dec.decode(packet)?;
        Ok(i)
    }

    pub fn decoder(&self) -> &Decoder {
        &self.dec
    }

    /// RGBA8 of the current picture into `out` (`frame_bytes` long); `false` before the first good frame.
    pub fn rgba(&self, out: &mut [u8]) -> bool {
        let Some(p) = self.dec.picture() else { return false };
        crate::yuv::to_rgba(p, self.dec.width(), self.dec.height(), self.header.grayscale(), out);
        true
    }

    /// Every frame of one loop as RGBA8, frames back to back (broken frames repeat the previous picture).
    pub fn decode_all(mut self) -> Result<Vec<u8>, Error> {
        let n = self.header.frame_bytes();
        let mut all = vec![0u8; n * self.header.frames as usize];
        let mut errors = 0u32;
        for f in 0..self.header.frames as usize {
            if let Err(e) = self.decode_next() {
                errors += 1;
                if f == 0 || errors > self.header.frames / 4 {
                    return Err(e);
                }
            }
            self.rgba(&mut all[f * n..(f + 1) * n]);
        }
        Ok(all)
    }
}

/// Endless looping decode on a worker thread, [`STREAM_AHEAD`] frames ahead of playback; the blocking send
/// paces the decoder to the consumer, which pulls frames at the file's frame rate ([`crate::Playback`]).
pub(crate) fn stream(mut frames: NativeFrames) -> Result<FrameStream, Error> {
    let (tx, rx) = sync_channel::<Vec<u8>>(STREAM_AHEAD);
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let n = frames.header.frame_bytes();
    let thread = std::thread::Builder::new()
        .name("tmf-bink-native".into())
        .spawn(move || {
            let mut failed_in_a_row = 0u32;
            while !flag.load(Ordering::Relaxed) {
                match frames.decode_next() {
                    Ok(_) => failed_in_a_row = 0,
                    Err(e) => {
                        failed_in_a_row += 1;
                        if failed_in_a_row == 1 {
                            eprintln!("Bink video: frame {}: {e}", frames.position().saturating_sub(1));
                        }
                        if failed_in_a_row > frames.header.frames {
                            return;
                        }
                    }
                }
                let mut buf = vec![0u8; n];
                // Before the first good picture there is nothing to show.
                if frames.rgba(&mut buf) && tx.send(buf).is_err() {
                    return;
                }
            }
        })
        .map_err(|e| Error::Io(e.to_string()))?;
    Ok(FrameStream::new(rx, stop, thread))
}

#[cfg(test)]
mod tests {
    use crate::Header;
    use crate::native::Decoder;

    /// LSB-first bit writer, the order the decoder reads.
    #[derive(Default)]
    struct BitWriter {
        bytes: Vec<u8>,
        bits: usize,
    }

    impl BitWriter {
        fn put(&mut self, n: u32, v: u32) {
            for i in 0..n {
                if self.bits.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                let last = self.bytes.len() - 1;
                self.bytes[last] |= ((v.checked_shr(i).unwrap_or(0) & 1) as u8) << (self.bits % 8);
                self.bits += 1;
            }
        }

        fn align32(&mut self) {
            while !self.bits.is_multiple_of(32) {
                self.put(1, 0);
            }
        }
    }

    /// One plane of `blocks_x * blocks_y` 8x8 fill blocks of `color`, identity Huffman trees.
    fn fill_plane(w: &mut BitWriter, blocks_x: u32, blocks_y: u32, sub_len: u32, color: u8) {
        w.put(4 * 23, 0);
        for row in 0..blocks_y {
            w.put(10, blocks_x);
            w.put(1, 1);
            w.put(4, 6);
            if row == 0 {
                w.put(sub_len, 0);
            }
            w.put(10, blocks_x);
            w.put(1, 1);
            w.put(4, u32::from(color >> 4));
            w.put(4, u32::from(color & 15));
            if row == 0 {
                w.put(10 * 6, 0);
            }
        }
        w.align32();
    }

    fn fill_frame(y: u8, u: u8, v: u8) -> Vec<u8> {
        let mut w = BitWriter::default();
        w.put(32, 0);
        fill_plane(&mut w, 2, 2, 10, y);
        // Revision i stores V before U.
        fill_plane(&mut w, 1, 1, 9, v);
        fill_plane(&mut w, 1, 1, 9, u);
        w.bytes
    }

    fn header(w: u32, h: u32) -> Header {
        Header::parse(&crate::header::synthetic(b'i', 1, w, h, (30, 1), 0, 0)).unwrap()
    }

    #[test]
    fn fill_blocks_decode_to_flat_planes() {
        let mut d = Decoder::new(&header(16, 16)).unwrap();
        d.decode(&fill_frame(235, 90, 200)).unwrap();
        let p = d.picture().unwrap();
        for row in 0..16 {
            assert!(p.data[0][row * p.stride[0]..][..16].iter().all(|&b| b == 235));
        }
        for row in 0..8 {
            assert!(p.data[1][row * p.stride[1]..][..8].iter().all(|&b| b == 90));
            assert!(p.data[2][row * p.stride[2]..][..8].iter().all(|&b| b == 200));
        }
    }

    #[test]
    fn rgb_matches_libswscale_samples() {
        let mut d = Decoder::new(&header(16, 16)).unwrap();
        let mut rgba = vec![0u8; 16 * 16 * 4];
        // (Y, U, V) -> RGB as `ffmpeg -pix_fmt rgba` gives it.
        for ((y, u, v), want) in [
            ((235, 128, 128), [255, 255, 255]),
            ((16, 128, 128), [0, 0, 0]),
            ((89, 115, 149), [118, 72, 58]),
        ] {
            d.decode(&fill_frame(y, u, v)).unwrap();
            crate::yuv::to_rgba(d.picture().unwrap(), 16, 16, false, &mut rgba);
            assert_eq!(&rgba[..3], &want, "{y} {u} {v}");
        }
        crate::yuv::to_rgba(d.picture().unwrap(), 16, 16, true, &mut rgba);
        assert_eq!(&rgba[..4], &[85, 85, 85, 255]);
    }

    #[test]
    fn broken_packets_fail_without_panicking() {
        let good = fill_frame(100, 120, 140);
        let mut d = Decoder::new(&header(48, 40)).unwrap();
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for i in 0..3000 {
            let len = (next() % 700) as usize;
            let mut packet: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            if i % 2 == 0 {
                packet = good.clone();
                for _ in 0..1 + next() % 8 {
                    let at = (next() as usize) % packet.len();
                    packet[at] ^= 1 << (next() % 8);
                }
            }
            let _ = d.decode(&packet);
        }
    }
}
