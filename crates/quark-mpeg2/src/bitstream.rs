//! Fast big-endian bitstream reader and writer for ISO/IEC 13818-2 MPEG-2 video.

/// Fast big-endian MPEG-2 bitstream reader.
#[derive(Debug, Clone)]
pub struct BitReaderBe<'a> {
    data: &'a [u8],
    pub bit_pos: usize,
}

impl<'a> BitReaderBe<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    pub fn eof(&self) -> bool {
        self.bit_pos >= self.data.len() * 8
    }

    pub fn bits_remaining(&self) -> usize {
        (self.data.len() * 8).saturating_sub(self.bit_pos)
    }

    #[inline]
    pub fn peek_bits(&self, n: usize) -> u32 {
        if n == 0 {
            return 0;
        }
        let byte_idx = self.bit_pos >> 3;
        let bit_off = self.bit_pos & 7;
        // Load up to 5 bytes into a u64 (covers any peek up to 32 bits in O(1))
        let mut acc: u64 = 0;
        let avail = self.data.len().saturating_sub(byte_idx).min(5);
        for i in 0..avail {
            acc |= u64::from(self.data[byte_idx + i]) << (56 - i * 8);
        }
        ((acc << bit_off) >> (64 - n)) as u32
    }

    #[inline]
    pub fn skip_bits(&mut self, n: usize) {
        self.bit_pos = (self.bit_pos + n).min(self.data.len() * 8);
    }

    #[inline]
    pub fn read_bits(&mut self, n: usize) -> u32 {
        let v = self.peek_bits(n);
        self.skip_bits(n);
        v
    }

    #[inline]
    pub fn read_bit(&mut self) -> bool {
        self.read_bits(1) != 0
    }

    pub fn byte_align(&mut self) {
        let rem = self.bit_pos & 7;
        if rem != 0 {
            self.skip_bits(8 - rem);
        }
    }
}

/// Fast big-endian MPEG-2 bitstream writer.
#[derive(Debug, Default, Clone)]
pub struct BitWriterBe {
    out: Vec<u8>,
    acc: u64,
    bits_in_acc: u32,
}

impl BitWriterBe {
    pub fn with_capacity(bytes: usize) -> Self {
        Self {
            out: Vec::with_capacity(bytes),
            acc: 0,
            bits_in_acc: 0,
        }
    }

    #[inline]
    pub fn write_bits(&mut self, val: u32, n: usize) {
        debug_assert!(n <= 32);
        if n == 0 {
            return;
        }
        let n32 = n as u32;
        let mask = if n32 == 32 {
            u64::from(u32::MAX)
        } else {
            (1u64 << n32) - 1
        };
        self.acc = (self.acc << n32) | (u64::from(val) & mask);
        self.bits_in_acc += n32;
        while self.bits_in_acc >= 8 {
            self.bits_in_acc -= 8;
            self.out.push((self.acc >> self.bits_in_acc) as u8);
        }
    }

    #[inline]
    pub fn write_bit(&mut self, bit: bool) {
        self.write_bits(u32::from(bit), 1);
    }

    pub fn byte_align(&mut self) {
        if self.bits_in_acc > 0 {
            let pad = 8 - self.bits_in_acc;
            self.write_bits(0, pad as usize);
        }
    }

    pub fn write_start_code(&mut self, code: u8) {
        self.byte_align();
        self.out.extend_from_slice(&[0x00, 0x00, 0x01, code]);
    }

    pub fn write_bytes_aligned(&mut self, bytes: &[u8]) {
        self.byte_align();
        self.out.extend_from_slice(bytes);
    }

    pub fn bit_len(&self) -> usize {
        self.out.len() * 8 + (self.bits_in_acc as usize)
    }

    pub fn byte_len(&self) -> usize {
        self.out.len() + usize::from(self.bits_in_acc > 0)
    }

    pub fn into_bytes(mut self) -> Vec<u8> {
        self.byte_align();
        self.out
    }
}
