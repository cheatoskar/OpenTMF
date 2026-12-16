//! Decryption "with feedback": the reader of a GBX reports values (class IDs etc.) while parsing
//! that enter the decryption of the following 256-byte page.
//!
//! Port of the static-solid archive byte stream (mode: encrypted feedback payload)
//! from ForeverValidator (`src/format/static_solid/static_solid_archive_byte_stream.cpp`,
//! `static_solid_archive_feedback.cpp`, MIT). The window sizes (4 bytes uncompressed,
//! 0x400 bytes output / 0x100 bytes input page with zlib) determine *when* a new page is
//! read, and thereby which feedback enters which page. They are therefore taken over
//! exactly.

use flate2::{Decompress, FlushDecompress, Status};

use crate::crypto::CbcReader;
use crate::{Error, Result};

const OUTPUT_WINDOW: usize = 0x400;
const ENCRYPTED_PAGE: usize = 0x100;

/// Description of the payload being streamed.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PayloadInfo {
    pub compressed: bool,
    pub compressed_size: u32,
    pub uncompressed_size: u32,
    /// Vehicle tunings: feedback is deferred until the next compressed page.
    pub defer_feedback: bool,
}

#[expect(
    clippy::large_enum_variant,
    reason = "one stream per file, short-lived; boxing would only add indirection"
)]
enum Source<'a> {
    /// Unencrypted file: fully decoded up front, feedback is ignored.
    Decoded,
    Encrypted {
        reader: CbcReader<'a>,
        inflate: Option<Box<Decompress>>,
        page: Box<[u8; ENCRYPTED_PAGE]>,
        page_len: usize,
        page_pos: usize,
        compressed_read: u32,
        window: Box<[u8; OUTPUT_WINDOW]>,
        win_off: usize,
        win_count: usize,
        eof: bool,
        queued: Vec<u32>,
    },
}

/// A decoding read stream over a pak file that accepts feedback.
pub struct PayloadStream<'a> {
    info: PayloadInfo,
    src: Source<'a>,
    decoded: Vec<u8>,
    offset: usize,
    failed: bool,
    feedback_count: u32,
    /// (pack, path) for the optional access log, set only while `TMF_PAK_TRACE` is active.
    pub(crate) trace: Option<Box<(String, String)>>,
}

impl Drop for PayloadStream<'_> {
    fn drop(&mut self) {
        if let Some(t) = &self.trace {
            crate::trace::stream(&t.0, &t.1, self.offset, self.len());
        }
    }
}

impl<'a> PayloadStream<'a> {
    /// Stream over already decoded bytes (feedback is ignored), e.g. for loose GBX files.
    pub fn decoded(bytes: Vec<u8>) -> Self {
        let n = bytes.len() as u32;
        Self {
            info: PayloadInfo {
                compressed: false,
                compressed_size: n,
                uncompressed_size: n,
                defer_feedback: false,
            },
            src: Source::Decoded,
            decoded: bytes,
            offset: 0,
            failed: false,
            feedback_count: 0,
            trace: None,
        }
    }

    pub(crate) fn encrypted(info: PayloadInfo, reader: CbcReader<'a>) -> Self {
        let inflate = info.compressed.then(|| Box::new(Decompress::new(true)));
        Self {
            info,
            src: Source::Encrypted {
                reader,
                inflate,
                page: Box::new([0; ENCRYPTED_PAGE]),
                page_len: 0,
                page_pos: 0,
                compressed_read: 0,
                window: Box::new([0; OUTPUT_WINDOW]),
                win_off: 0,
                win_count: 0,
                eof: false,
                queued: Vec::new(),
            },
            decoded: Vec::with_capacity((info.uncompressed_size as usize).min(4096)),
            offset: 0,
            failed: false,
            feedback_count: 0,
            trace: None,
        }
    }

    /// Whether the file is encrypted (only then does feedback have an effect).
    pub fn is_encrypted(&self) -> bool {
        matches!(self.src, Source::Encrypted { .. })
    }

    /// Size of the unpacked file.
    pub fn len(&self) -> usize {
        self.info.uncompressed_size as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Current read position.
    pub fn offset(&self) -> usize {
        self.offset
    }

    /// Number of reported feedback values.
    pub fn feedback_count(&self) -> u32 {
        self.feedback_count
    }

    /// Bytes of the packed payload read (decrypted) so far.
    pub fn encrypted_bytes_read(&self) -> u32 {
        match &self.src {
            Source::Encrypted {
                compressed_read, ..
            } => *compressed_read,
            Source::Decoded => self.info.compressed_size,
        }
    }

    /// Bytes produced so far (decrypted, unpacked).
    pub fn produced(&self) -> &[u8] {
        &self.decoded
    }

    /// Reports a feedback value.
    pub fn feedback_u32(&mut self, value: u32) {
        self.feedback_count += 1;
        let defer = self.info.defer_feedback;
        if let Source::Encrypted { reader, queued, .. } = &mut self.src {
            if defer {
                queued.push(value);
            } else {
                reader.mix_feedback_word(value);
            }
        }
    }

    fn fail(&mut self, msg: &str) -> Error {
        self.failed = true;
        Error::Decode(format!("{msg} (offset {})", self.offset))
    }

    /// Produces the next bytes in the output window.
    fn fill_window(&mut self) -> Result<bool> {
        if self.failed {
            return Err(Error::Decode("stream already failed".into()));
        }
        let info = self.info;
        let Source::Encrypted {
            reader,
            inflate,
            page,
            page_len,
            page_pos,
            compressed_read,
            window,
            win_off,
            win_count,
            eof,
            queued,
        } = &mut self.src
        else {
            return Ok(false);
        };
        *win_off = 0;
        *win_count = 0;
        let Some(z) = inflate.as_mut() else {
            // Uncompressed: always decrypt 4 bytes at a time.
            if *compressed_read >= info.uncompressed_size {
                return Ok(false);
            }
            let n = (info.uncompressed_size - *compressed_read).min(4) as usize;
            if !reader.read(&mut window[..n]) {
                self.failed = true;
                return Err(Error::Decode("ciphertext too short".into()));
            }
            *compressed_read += n as u32;
            *win_count = n;
            if *compressed_read >= info.uncompressed_size {
                *eof = true;
            }
            return Ok(true);
        };
        while *win_count < OUTPUT_WINDOW && !*eof {
            if *page_pos >= *page_len {
                if *compressed_read >= info.compressed_size {
                    break;
                }
                // Encrypted compressed page (vehicle variant prefetches it)
                for v in queued.drain(..) {
                    reader.mix_feedback_word(v);
                }
                let n =
                    (info.compressed_size - *compressed_read).min(ENCRYPTED_PAGE as u32) as usize;
                if !reader.read(&mut page[..n]) {
                    self.failed = true;
                    return Err(Error::Decode("ciphertext too short".into()));
                }
                *compressed_read += n as u32;
                *page_len = n;
                *page_pos = 0;
                if n == 0 {
                    self.failed = true;
                    return Err(Error::Decode("empty page".into()));
                }
            }
            let before_in = z.total_in();
            let before_out = z.total_out();
            let status = z.decompress(
                &page[*page_pos..*page_len],
                &mut window[*win_count..OUTPUT_WINDOW],
                FlushDecompress::Sync,
            );
            let used_in = (z.total_in() - before_in) as usize;
            let made = (z.total_out() - before_out) as usize;
            *page_pos += used_in;
            *win_count += made;
            match status {
                Ok(Status::StreamEnd) => {
                    *eof = true;
                    break;
                }
                Ok(Status::Ok) => {}
                Ok(Status::BufError) | Err(_) => {
                    self.failed = true;
                    return Err(Error::Decode(match status {
                        Err(e) => format!("zlib: {e}"),
                        _ => "zlib: no progress".into(),
                    }));
                }
            }
            if made == 0 && *page_pos >= *page_len && *compressed_read >= info.compressed_size {
                break;
            }
        }
        Ok(*win_count != 0)
    }

    /// Reads exactly `out.len()` bytes from the current position.
    pub fn read(&mut self, out: &mut [u8]) -> Result<()> {
        if self.offset + out.len() > self.len() {
            return Err(self.fail("read past end of file"));
        }
        let mut written = 0;
        while written < out.len() {
            if self.offset < self.decoded.len() {
                let take = (self.decoded.len() - self.offset).min(out.len() - written);
                out[written..written + take]
                    .copy_from_slice(&self.decoded[self.offset..self.offset + take]);
                self.offset += take;
                written += take;
                continue;
            }
            let need_fill = match &self.src {
                Source::Encrypted {
                    win_off, win_count, ..
                } => win_off >= win_count,
                Source::Decoded => return Err(self.fail("end of file")),
            };
            if need_fill && !self.fill_window()? {
                return Err(self.fail("data ends prematurely"));
            }
            let Source::Encrypted {
                window,
                win_off,
                win_count,
                ..
            } = &mut self.src
            else {
                unreachable!()
            };
            let take = (*win_count - *win_off).min(out.len() - written);
            out[written..written + take].copy_from_slice(&window[*win_off..*win_off + take]);
            self.decoded
                .extend_from_slice(&window[*win_off..*win_off + take]);
            *win_off += take;
            self.offset += take;
            written += take;
        }
        Ok(())
    }

        /// Makes sure at least `size` bytes are produced, without
        /// changing the position.
    pub fn ensure(&mut self, size: usize) -> Result<()> {
        if size > self.len() {
            return Err(self.fail("ensure past end of file"));
        }
        if size <= self.decoded.len() {
            return Ok(());
        }
        let saved = self.offset;
        self.offset = self.decoded.len();
        let r = self.skip(size - self.decoded.len());
        self.offset = saved;
        r
    }

    pub fn skip(&mut self, mut n: usize) -> Result<()> {
        let mut scratch = [0u8; 128];
        while n > 0 {
            let take = n.min(scratch.len());
            self.read(&mut scratch[..take])?;
            n -= take;
        }
        Ok(())
    }

    pub fn read_u32(&mut self) -> Result<u32> {
        let mut b = [0u8; 4];
        self.read(&mut b)?;
        Ok(u32::from_le_bytes(b))
    }

    pub fn peek_u32(&mut self) -> Result<u32> {
        self.ensure(self.offset + 4)?;
        Ok(u32::from_le_bytes(
            self.decoded[self.offset..self.offset + 4]
                .try_into()
                .unwrap(),
        ))
    }

    /// Reads a GBX string (u32 length + bytes).
    pub fn read_string(&mut self) -> Result<String> {
        let n = self.read_u32()? as usize;
        if n > 0x0fff_ffff {
            return Err(self.fail("string too long"));
        }
        let mut v = vec![0u8; n];
        self.read(&mut v)?;
        Ok(String::from_utf8_lossy(&v).into_owned())
    }

    /// Reads the rest without further feedback, checks completeness
    /// and returns the whole decoded file.
    pub fn finish(mut self) -> Result<Vec<u8>> {
        let rest = self.len() - self.offset;
        self.decoded.reserve(self.len().saturating_sub(self.decoded.len()));
        self.skip(rest)?;
        let needs_more = matches!(
            &self.src,
            Source::Encrypted {
                inflate: Some(_),
                eof: false,
                ..
            }
        );
        // Run the window fill once more (e.g. for the Adler checksum): must not produce
        // anything more.
        if needs_more && self.fill_window()? {
            return Err(Error::Decode("more data than declared".into()));
        }
        if let Source::Encrypted {
            inflate: Some(z),
            eof,
            page_pos,
            page_len,
            compressed_read,
            ..
        } = &self.src
            && (!*eof
                || z.total_out() != u64::from(self.info.uncompressed_size)
                || *compressed_read != self.info.compressed_size
                || page_pos != page_len)
        {
            return Err(Error::Decode(format!(
                "zlib stream incomplete (eof={eof}, out={}/{}, in={compressed_read}/{})",
                z.total_out(),
                self.info.uncompressed_size,
                self.info.compressed_size
            )));
        }
        Ok(std::mem::take(&mut self.decoded))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::tests::encrypt;
    use crate::crypto::{PakKey, mix_feedback};
    use std::io::Write as _;

    fn key() -> PakKey {
        PakKey::from_key_string("00112233445566778899AABBCCDDEEFF")
    }

    fn fb(word: u32) -> (u32, u32) {
        let mut s = (0, 0);
        mix_feedback(&mut s, &word.to_le_bytes());
        s
    }

    fn info(compressed: bool, csize: usize, usize_: usize) -> PayloadInfo {
        PayloadInfo {
            compressed,
            compressed_size: csize as u32,
            uncompressed_size: usize_ as u32,
            defer_feedback: false,
        }
    }

    #[test]
    fn uncompressed_with_feedback() {
        let plain: Vec<u8> = (0..700u32).map(|i| (i * 31 + 7) as u8).collect();
        // After 16 bytes the reader reports the value 0x0902b000; it takes effect from page 1 (byte 256).
        let enc = encrypt(&plain, [3; 8], &key(), &[(0, 0), fb(0x0902_b000), (0, 0)]);
        let r = CbcReader::new(&enc, 8, &key()).unwrap();
        let mut s = PayloadStream::encrypted(info(false, plain.len(), plain.len()), r);
        let mut head = [0u8; 16];
        s.read(&mut head).unwrap();
        s.feedback_u32(0x0902_b000);
        assert_eq!(s.feedback_count(), 1);
        let out = s.finish().unwrap();
        assert_eq!(out, plain);
    }

    #[test]
    fn uncompressed_without_feedback_corrupts_page_start() {
        let plain: Vec<u8> = (0..700u32).map(|i| (i * 31 + 7) as u8).collect();
        let enc = encrypt(&plain, [3; 8], &key(), &[(0, 0), fb(0x0902_b000), (0, 0)]);
        let r = CbcReader::new(&enc, 8, &key()).unwrap();
        let s = PayloadStream::encrypted(info(false, plain.len(), plain.len()), r);
        let out = s.finish().unwrap();
        assert_ne!(out[256..264], plain[256..264]);
        assert_eq!(out[264..], plain[264..]);
    }

    fn compressible(n: usize) -> Vec<u8> {
        // compresses well, but not trivially
        let mut x = 12345u32;
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                ((x >> 16) % 3) as u8
            })
            .collect()
    }

    #[test]
    fn zlib_pages_with_feedback() {
        let plain = compressible(40_000);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&plain).unwrap();
        let packed = z.finish().unwrap();
        assert!(
            packed.len() > 3 * ENCRYPTED_PAGE,
            "test needs several pages"
        );
        // How many pages does the first output window (0x400 bytes) need? Feedback reported after
        // that affects the next page read.
        let probe_enc = encrypt(&packed, [5; 8], &key(), &[]);
        let mut probe = PayloadStream::encrypted(
            info(true, packed.len(), plain.len()),
            CbcReader::new(&probe_enc, 8, &key()).unwrap(),
        );
        probe.read(&mut [0u8; 1]).unwrap();
        let next_page = probe.encrypted_bytes_read() as usize / ENCRYPTED_PAGE;
        assert!(next_page >= 1 && next_page * ENCRYPTED_PAGE < packed.len());
        let mut feedback = vec![(0, 0); next_page + 1];
        feedback[next_page] = fb(0x1234_5678);
        let enc = encrypt(&packed, [5; 8], &key(), &feedback);
        let r = CbcReader::new(&enc, 8, &key()).unwrap();
        let mut s = PayloadStream::encrypted(info(true, packed.len(), plain.len()), r);
        let mut first = [0u8; 1];
        s.read(&mut first).unwrap();
        s.feedback_u32(0x1234_5678);
        let out = s.finish().unwrap();
        assert_eq!(out, plain);
    }

    #[test]
    fn zlib_wrong_feedback_fails() {
        let plain = compressible(40_000);
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&plain).unwrap();
        let packed = z.finish().unwrap();
        let enc = encrypt(&packed, [5; 8], &key(), &[(0, 0), fb(0x1234_5678)]);
        let r = CbcReader::new(&enc, 8, &key()).unwrap();
        let s = PayloadStream::encrypted(info(true, packed.len(), plain.len()), r);
        // without feedback: zlib error or wrong data, but no crash
        if let Ok(out) = s.finish() {
            assert_ne!(out, plain);
        }
    }

    #[test]
    fn peek_and_ensure_do_not_move() {
        let plain: Vec<u8> = (0..64u8).collect();
        let enc = encrypt(&plain, [1; 8], &key(), &[]);
        let r = CbcReader::new(&enc, 8, &key()).unwrap();
        let mut s = PayloadStream::encrypted(info(false, 64, 64), r);
        assert_eq!(s.peek_u32().unwrap(), u32::from_le_bytes([0, 1, 2, 3]));
        s.ensure(40).unwrap();
        assert_eq!(s.offset(), 0);
        assert_eq!(s.produced().len(), 40);
        assert_eq!(s.read_u32().unwrap(), u32::from_le_bytes([0, 1, 2, 3]));
        assert!(s.ensure(65).is_err());
    }
}
