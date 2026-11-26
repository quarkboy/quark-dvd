//! DVD LPCM sample packing and little-endian PCM WAVE interchange.
use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LpcmFormat {
    pub bits: u8,
    pub channels: u8,
    pub rate: u32,
}

impl LpcmFormat {
    pub fn from_dvd_header(header: u8) -> io::Result<Self> {
        let bits = 16 + (header >> 6) * 4;
        let rate = match (header >> 4) & 3 {
            0 => 48_000,
            1 => 96_000,
            _ => return Err(io::Error::other("invalid DVD LPCM sample rate")),
        };
        if bits > 24 {
            return Err(io::Error::other("invalid DVD LPCM quantization"));
        }
        Ok(Self {
            bits,
            channels: (header & 7) + 1,
            rate,
        })
    }

    fn group_samples(self) -> usize {
        if self.bits == 16 {
            1
        } else if self.channels == 1 {
            2
        } else {
            4
        }
    }

    pub fn packed_group_bytes(self) -> usize {
        self.group_samples() * usize::from(self.bits) / 8
    }

    /// Packs complete sample groups, zero-padding the last group when needed.
    pub fn pack(self, wav: &[u8], dvd: &mut Vec<u8>) {
        if self.bits == 16 {
            for &[lo, hi] in wav.as_chunks::<2>().0 {
                dvd.extend_from_slice(&[hi, lo]);
            }
            return;
        }
        let count = self.group_samples();
        let start = dvd.len();
        for bytes in wav.chunks(count * 3) {
            let mut samples = [0u8; 12];
            samples[..bytes.len()].copy_from_slice(bytes);
            let group = &samples[..count * 3];
            for &[_, mid, hi] in group.as_chunks::<3>().0 {
                dvd.extend_from_slice(&[hi, mid]);
            }
            if self.bits == 24 {
                dvd.extend(group.as_chunks::<3>().0.iter().map(|s| s[0]));
            } else {
                dvd.extend(
                    group
                        .as_chunks::<6>()
                        .0
                        .iter()
                        .map(|s| (s[0] & 0xf0) | (s[3] >> 4)),
                );
            }
        }
        // Complete the channel block, including when its last frame spans multiple packing groups.
        let channels = usize::from(self.channels);
        let frames_per_block = match channels {
            1 | 3 | 5 | 6 | 7 => 4,
            2 => 2,
            _ => 1,
        };
        let block_bytes = frames_per_block * channels * usize::from(self.bits) / 8;
        if block_bytes != 0 {
            dvd.resize(start + (dvd.len() - start).next_multiple_of(block_bytes), 0);
        }
    }

    /// Converts a whole number of DVD sample groups to little-endian WAVE samples.
    pub fn unpack(self, dvd: &[u8], wav: &mut Vec<u8>) {
        for group in dvd.chunks_exact(self.packed_group_bytes()) {
            let count = self.group_samples();
            for i in 0..count {
                if self.bits == 24 {
                    wav.push(group[count * 2 + i]);
                }
                if self.bits == 20 {
                    let pair = group[count * 2 + i / 2];
                    wav.push(if i % 2 == 0 { pair & 0xf0 } else { pair << 4 });
                }
                wav.extend_from_slice(&[group[i * 2 + 1], group[i * 2]]);
            }
        }
    }

    /// WAVE_FORMAT_EXTENSIBLE preserves 20 valid bits in a 24-bit container.
    pub fn wave_header(self, data_len: u32) -> io::Result<Vec<u8>> {
        let container = u16::from(self.bits.div_ceil(8)) * 8;
        let align = u16::from(self.channels) * container / 8;
        let riff = data_len
            .checked_add(60 + data_len % 2)
            .ok_or_else(|| io::Error::other("track exceeds RIFF size limit"))?;
        let mut out = Vec::with_capacity(68);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff.to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&0xfffeu16.to_le_bytes());
        out.extend_from_slice(&u16::from(self.channels).to_le_bytes());
        out.extend_from_slice(&self.rate.to_le_bytes());
        out.extend_from_slice(&(self.rate * u32::from(align)).to_le_bytes());
        out.extend_from_slice(&align.to_le_bytes());
        out.extend_from_slice(&container.to_le_bytes());
        out.extend_from_slice(&22u16.to_le_bytes());
        out.extend_from_slice(&u16::from(self.bits).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&PCM_GUID);
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        Ok(out)
    }
}
pub(crate) const PCM_GUID: [u8; 16] = [
    1, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71,
];
