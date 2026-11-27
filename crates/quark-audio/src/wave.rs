use std::io::{self, Read, Seek, SeekFrom};

pub(crate) struct Wave {
    pub channels: usize,
    pub sample_bytes: usize,
    pub samples: usize,
}

fn invalid(reason: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

impl Wave {
    /// Locate the data chunk without loading an entire soundtrack into memory.
    pub fn read<R: Read + Seek>(input: &mut R) -> io::Result<Self> {
        let mut riff = [0u8; 12];
        input.read_exact(&mut riff)?;
        if &riff[..4] != b"RIFF" || &riff[8..] != b"WAVE" {
            return Err(invalid("expected a RIFF/WAVE PCM file"));
        }
        let end = 8 + u64::from(u32::from_le_bytes(riff[4..8].try_into().unwrap()));
        if end > input.seek(SeekFrom::End(0))? {
            return Err(invalid("truncated WAVE file"));
        }
        let mut pos = 12;
        let mut format = None;
        let mut data = None;
        while pos < end {
            if end - pos < 8 {
                return Err(invalid("truncated chunk header"));
            }
            input.seek(SeekFrom::Start(pos))?;
            let mut header = [0u8; 8];
            input.read_exact(&mut header)?;
            let size = u32::from_le_bytes(header[4..].try_into().unwrap());
            let start = pos + 8;
            pos = start + u64::from(size) + u64::from(size & 1);
            if pos > end {
                return Err(invalid("truncated WAVE chunk"));
            }
            match &header[..4] {
                b"fmt " => {
                    if format.is_some() || size < 16 {
                        return Err(invalid("invalid WAVE format chunk"));
                    }
                    let mut f = [0u8; 40];
                    let len = (size as usize).min(f.len());
                    input.read_exact(&mut f[..len])?;
                    let word = |i| u16::from_le_bytes([f[i], f[i + 1]]);
                    let dword = |i| u32::from_le_bytes(f[i..i + 4].try_into().unwrap());
                    let channels = usize::from(word(2));
                    let bits = word(14);
                    let mask = match word(0) {
                        1 => 0,
                        0xfffe
                            if size >= 40
                                && word(16) >= 22
                                && u32::from(word(16)) + 18 <= size
                                && word(18) > 0
                                && word(18) <= bits
                                && f[24..40]
                                    == [
                                        1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113,
                                    ] =>
                        {
                            dword(20)
                        }
                        _ => return Err(invalid("expected integer PCM WAVE")),
                    };
                    if dword(4) != 48_000 {
                        return Err(invalid("prepare the WAV at 48 kHz before encoding"));
                    }
                    if !matches!(bits, 16 | 24 | 32) {
                        return Err(invalid("expected 16-, 24-, or 32-bit integer PCM"));
                    }
                    match (channels, mask) {
                        (1, 0 | 4) | (2, 0 | 3) | (6, 0x3f | 0x60f) => {}
                        _ => {
                            return Err(invalid(
                                "expected mono, stereo, or 5.1 WAVE with a side or rear speaker mask",
                            ));
                        }
                    }
                    let sample_bytes = usize::from(bits / 8);
                    if usize::from(word(12)) != channels * sample_bytes
                        || dword(8) != 48_000 * u32::from(word(12))
                    {
                        return Err(invalid("inconsistent PCM stride or byte rate"));
                    }
                    format = Some((channels, sample_bytes));
                }
                b"data" if data.is_none() => data = Some((start, size)),
                b"data" => return Err(invalid("multiple data chunks")),
                _ => {}
            }
        }
        let (channels, sample_bytes) = format.ok_or_else(|| invalid("missing WAVE format"))?;
        let (offset, length) = data.ok_or_else(|| invalid("missing PCM data"))?;
        let stride = channels * sample_bytes;
        if length == 0 || !(length as usize).is_multiple_of(stride) {
            return Err(invalid("empty or incomplete PCM sample frame"));
        }
        input.seek(SeekFrom::Start(offset))?;
        Ok(Self {
            channels,
            sample_bytes,
            samples: length as usize / stride,
        })
    }
}
