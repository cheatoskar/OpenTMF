//! Bounds-checked reading and writing, little endian.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireError {
    Truncated,
    /// Bytes left over behind a complete message.
    Trailing,
    /// A number outside its allowed range.
    Range,
    /// Not UTF-8, too long or with control characters.
    Text,
    /// Unknown message or packet type.
    Kind,
}

pub type Wire<T> = Result<T, WireError>;

#[derive(Clone, Copy, Debug)]
pub struct Reader<'a> {
    buf: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Reader<'a> {
        Reader { buf }
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn bytes(&mut self, n: usize) -> Wire<&'a [u8]> {
        if n > self.buf.len() {
            return Err(WireError::Truncated);
        }
        let (head, tail) = self.buf.split_at(n);
        self.buf = tail;
        Ok(head)
    }

    pub fn array<const N: usize>(&mut self) -> Wire<[u8; N]> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.bytes(N)?);
        Ok(out)
    }

    pub fn u8(&mut self) -> Wire<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn u16(&mut self) -> Wire<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub fn u32(&mut self) -> Wire<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn u64(&mut self) -> Wire<u64> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    pub fn flag(&mut self) -> Wire<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(WireError::Range),
        }
    }

    /// Session time in ms, 40 bits (34 years).
    pub fn time(&mut self) -> Wire<u64> {
        let b = self.array::<5>()?;
        Ok(u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], 0, 0, 0]))
    }

    pub fn i24(&mut self) -> Wire<i32> {
        let b = self.array::<3>()?;
        Ok(i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8)
    }

    pub fn varint(&mut self) -> Wire<u32> {
        let mut v = 0u32;
        for shift in (0..35).step_by(7) {
            let b = self.u8()?;
            let part = u32::from(b & 0x7f);
            if shift == 28 && part > 0x0f {
                return Err(WireError::Range);
            }
            v |= part << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(WireError::Range)
    }

    /// `None` is written as `u32::MAX`.
    pub fn opt_u32(&mut self) -> Wire<Option<u32>> {
        Ok(Some(self.u32()?).filter(|v| *v != u32::MAX))
    }

    pub fn text(&mut self, max_bytes: usize) -> Wire<String> {
        let n = usize::from(self.u8()?);
        if n > max_bytes {
            return Err(WireError::Text);
        }
        let s = std::str::from_utf8(self.bytes(n)?).map_err(|_| WireError::Text)?;
        if s.chars().any(char::is_control) {
            return Err(WireError::Text);
        }
        Ok(s.to_owned())
    }

    pub fn rest(&mut self) -> &'a [u8] {
        std::mem::take(&mut self.buf)
    }

    pub fn end(self) -> Wire<()> {
        if self.buf.is_empty() { Ok(()) } else { Err(WireError::Trailing) }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Writer {
    pub buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Writer {
        Writer::default()
    }

    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(b);
        self
    }

    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.bytes(&[v])
    }

    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.bytes(&v.to_le_bytes())
    }

    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.bytes(&v.to_le_bytes())
    }

    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.bytes(&v.to_le_bytes())
    }

    pub fn flag(&mut self, v: bool) -> &mut Self {
        self.u8(u8::from(v))
    }

    pub fn time(&mut self, ms: u64) -> &mut Self {
        self.bytes(&ms.min((1 << 40) - 1).to_le_bytes()[..5])
    }

    /// Clamped to 24 bits.
    pub fn i24(&mut self, v: i32) -> &mut Self {
        self.bytes(&v.clamp(-0x80_0000, 0x7f_ffff).to_le_bytes()[..3])
    }

    pub fn varint(&mut self, mut v: u32) -> &mut Self {
        while v >= 0x80 {
            self.u8(v as u8 | 0x80);
            v >>= 7;
        }
        self.u8(v as u8)
    }

    pub fn opt_u32(&mut self, v: Option<u32>) -> &mut Self {
        self.u32(v.unwrap_or(u32::MAX))
    }

    /// Cut at a character boundary to `max_bytes` (at most 255); control characters are left out.
    pub fn text(&mut self, s: &str, max_bytes: usize) -> &mut Self {
        let mut out = String::new();
        for c in s.chars().filter(|c| !c.is_control()) {
            if out.len() + c.len_utf8() > max_bytes.min(255) {
                break;
            }
            out.push(c);
        }
        self.u8(out.len() as u8).bytes(out.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_round_trip() {
        let mut w = Writer::new();
        w.u8(7).u16(65_000).u32(4_000_000_000).u64(u64::MAX).time(1 << 39).flag(true).opt_u32(None).opt_u32(Some(5));
        for v in [0, 1, -1, 0x7f_ffff, -0x80_0000] {
            w.i24(v);
        }
        for v in [0, 127, 128, 300_000, u32::MAX] {
            w.varint(v);
        }
        let mut r = Reader::new(&w.buf);
        assert_eq!((r.u8(), r.u16(), r.u32(), r.u64()), (Ok(7), Ok(65_000), Ok(4_000_000_000), Ok(u64::MAX)));
        assert_eq!((r.time(), r.flag(), r.opt_u32(), r.opt_u32()), (Ok(1 << 39), Ok(true), Ok(None), Ok(Some(5))));
        for v in [0, 1, -1, 0x7f_ffff, -0x80_0000] {
            assert_eq!(r.i24(), Ok(v));
        }
        for v in [0, 127, 128, 300_000, u32::MAX] {
            assert_eq!(r.varint(), Ok(v));
        }
        assert_eq!(r.end(), Ok(()));
    }

    #[test]
    fn bad_bytes_are_errors() {
        assert_eq!(Reader::new(&[1]).u16(), Err(WireError::Truncated));
        assert_eq!(Reader::new(&[2]).flag(), Err(WireError::Range));
        assert_eq!(Reader::new(&[0xff; 9]).varint(), Err(WireError::Range));
        assert_eq!(Reader::new(&[0xff, 0xff, 0xff, 0xff, 0x1f]).varint(), Err(WireError::Range));
        assert_eq!(Reader::new(&[3, b'a', b'b']).text(8), Err(WireError::Truncated));
        assert_eq!(Reader::new(&[2, 0xff, 0xfe]).text(8), Err(WireError::Text));
        assert_eq!(Reader::new(&[2, b'a', 0x1b]).text(8), Err(WireError::Text));
        assert_eq!(Reader::new(&[9, b'a']).text(8), Err(WireError::Text));
        assert_eq!(Reader::new(&[0]).end(), Err(WireError::Trailing));
    }

    #[test]
    fn text_is_cut_at_a_character() {
        let mut w = Writer::new();
        w.text("äöü\n", 5);
        assert_eq!(Reader::new(&w.buf).text(5).as_deref(), Ok("äö"));
    }
}
