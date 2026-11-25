//! Big-endian binary reader and writer helpers for DVD-Video tables.

use crate::{SECTOR_SIZE, SpecError, SpecResult};

/// Bounds-checked big-endian binary reader.
#[derive(Debug, Clone)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn seek(&mut self, offset: usize, context: &'static str) -> SpecResult<()> {
        if offset > self.data.len() {
            return Err(SpecError::OutOfBounds {
                context,
                offset,
                len: self.data.len(),
            });
        }
        self.pos = offset;
        Ok(())
    }

    pub fn skip(&mut self, count: usize, context: &'static str) -> SpecResult<()> {
        let next = self.pos.checked_add(count).ok_or(SpecError::OutOfBounds {
            context,
            offset: usize::MAX,
            len: self.data.len(),
        })?;
        if next > self.data.len() {
            return Err(SpecError::UnexpectedEof {
                context,
                offset: self.pos,
                needed: count,
                available: self.remaining(),
            });
        }
        self.pos = next;
        Ok(())
    }

    pub fn read_bytes(&mut self, count: usize, context: &'static str) -> SpecResult<&'a [u8]> {
        if self.remaining() < count {
            return Err(SpecError::UnexpectedEof {
                context,
                offset: self.pos,
                needed: count,
                available: self.remaining(),
            });
        }
        let slice = &self.data[self.pos..self.pos + count];
        self.pos += count;
        Ok(slice)
    }

    pub fn read_array<const N: usize>(&mut self, context: &'static str) -> SpecResult<[u8; N]> {
        let bytes = self.read_bytes(N, context)?;
        let mut out = [0u8; N];
        out.copy_from_slice(bytes);
        Ok(out)
    }

    pub fn read_u8(&mut self, context: &'static str) -> SpecResult<u8> {
        Ok(self.read_array::<1>(context)?[0])
    }

    pub fn read_u16(&mut self, context: &'static str) -> SpecResult<u16> {
        Ok(u16::from_be_bytes(self.read_array::<2>(context)?))
    }

    pub fn read_u32(&mut self, context: &'static str) -> SpecResult<u32> {
        Ok(u32::from_be_bytes(self.read_array::<4>(context)?))
    }

    pub fn read_u64(&mut self, context: &'static str) -> SpecResult<u64> {
        Ok(u64::from_be_bytes(self.read_array::<8>(context)?))
    }

    pub fn sub_reader(&self, offset: usize, context: &'static str) -> SpecResult<Self> {
        if offset > self.data.len() {
            return Err(SpecError::OutOfBounds {
                context,
                offset,
                len: self.data.len(),
            });
        }
        Ok(Self::new(&self.data[offset..]))
    }
}

/// Big-endian binary writer with sector alignment helpers.
#[derive(Debug, Default, Clone)]
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub fn into_vec(self) -> Vec<u8> {
        self.buf
    }

    pub fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn write_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    pub fn write_zeros(&mut self, count: usize) {
        self.buf.resize(self.buf.len() + count, 0);
    }

    /// Pads the buffer with zero bytes up to the next 2048-byte DVD sector boundary.
    pub fn pad_to_sector(&mut self) {
        let rem = self.buf.len() % SECTOR_SIZE;
        if rem != 0 {
            self.write_zeros(SECTOR_SIZE - rem);
        }
    }

    /// Ensures the buffer is at least `target_len` bytes, padding with zeros if shorter.
    pub fn pad_to_len(&mut self, target_len: usize) {
        if self.buf.len() < target_len {
            self.buf.resize(target_len, 0);
        }
    }

    /// Patches a big-endian `u16` at an existing offset.
    pub fn patch_u16(&mut self, offset: usize, v: u16) {
        self.buf[offset..offset + 2].copy_from_slice(&v.to_be_bytes());
    }

    /// Patches a big-endian `u32` at an existing offset.
    pub fn patch_u32(&mut self, offset: usize, v: u32) {
        self.buf[offset..offset + 4].copy_from_slice(&v.to_be_bytes());
    }
}

/// Converts a 2-digit BCD byte (0x00..=0x99) to binary (0..=99).
pub fn bcd_to_u8(bcd: u8, context: &'static str) -> SpecResult<u8> {
    let hi = (bcd >> 4) & 0x0F;
    let lo = bcd & 0x0F;
    if hi > 9 || lo > 9 {
        return Err(SpecError::InvalidField {
            context,
            message: format!("invalid BCD byte 0x{bcd:02X}"),
        });
    }
    Ok(hi * 10 + lo)
}

/// Converts binary (0..=99) to a 2-digit BCD byte.
pub fn u8_to_bcd(val: u8) -> u8 {
    debug_assert!(val <= 99);
    ((val / 10) << 4) | (val % 10)
}
