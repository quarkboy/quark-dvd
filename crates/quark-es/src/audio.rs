//! Elementary audio stream parsers & DVD-Video compliance validators (AC-3, MP2, LPCM, DTS).

use quark_spec::types::{AudioAttributes, AudioCodingMode};

use crate::{ComplianceIssue, EsError, EsResult, IssueSeverity};

/// Maximum DVD-Video AC-3 bitrate (448 kbps).
pub const MAX_DVD_AC3_BITRATE_KBPS: u32 = 448;

/// Maximum DVD-Video LPCM bitrate (6,144 kbps).
pub const MAX_DVD_LPCM_BITRATE_KBPS: u32 = 6_144;

/// Maximum DVD-Video DTS bitrate (1,536 kbps).
pub const MAX_DVD_DTS_BITRATE_KBPS: u32 = 1_536;

/// Single elementary audio frame (or LPCM packetization unit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFrame {
    pub offset: usize,
    pub len: usize,
    /// Duration in 90 kHz clock ticks (e.g., AC-3 = 2880 ticks = 32 ms, MP2 = 2160 ticks = 24 ms).
    pub duration_ticks: u32,
}

/// Parsed audio stream metadata + frame table.
#[derive(Debug, Clone)]
pub struct AudioStreamInfo {
    pub coding_mode: AudioCodingMode,
    pub sample_rate_hz: u32,
    pub bitrate_kbps: u32,
    pub channels: u8,
    pub bits_per_sample: u8,
    pub frames: Vec<AudioFrame>,
    pub total_duration_ticks: u64,
    pub issues: Vec<ComplianceIssue>,
}

impl AudioStreamInfo {
    pub fn to_audio_attributes(&self, language_code: [u8; 2]) -> AudioAttributes {
        AudioAttributes {
            coding_mode: self.coding_mode,
            multichannel_ext: false,
            language_present: language_code != [0; 2],
            application_mode: 0,
            quantization: match self.bits_per_sample {
                20 => 1,
                24 => 2,
                _ => 0,
            },
            sample_rate_khz: if self.sample_rate_hz == 96_000 {
                96
            } else {
                48
            },
            channels: self.channels,
            language_code,
            code_extension: 1,
            application_info: 0,
        }
    }

    pub fn is_dvd_compliant(&self) -> bool {
        !self
            .issues
            .iter()
            .any(|i| i.severity == IssueSeverity::Error)
    }
}

/// ATSC A/52 AC-3 frame sizes in 16-bit words for 48 kHz (`frmsizecod` 0..38).
const AC3_FRAME_WORDS_48K: [usize; 38] = [
    64, 64, 80, 80, 96, 96, 112, 112, 128, 128, 160, 160, 192, 192, 224, 224, 256, 256, 320, 320,
    384, 384, 448, 448, 512, 512, 640, 640, 768, 768, 896, 896, 1024, 1024, 1152, 1152, 1280, 1280,
];

const AC3_BITRATES_KBPS: [u32; 19] = [
    32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640,
];

/// Returns the coded length of a 48 kHz AC-3 syncframe from its first five bytes.
pub fn ac3_frame_bytes_48khz(header: &[u8]) -> Option<usize> {
    if !header.starts_with(&[0x0b, 0x77]) || *header.get(4)? >> 6 != 0 {
        return None;
    }
    AC3_FRAME_WORDS_48K
        .get(usize::from(header[4] & 0x3f))
        .map(|words| words * 2)
}

/// Parses an AC-3 (Dolby Digital) elementary stream (`.ac3`) and validates DVD-Video compliance.
pub fn analyze_ac3(data: &[u8]) -> EsResult<AudioStreamInfo> {
    if data.len() < 7 || data[0] != 0x0B || data[1] != 0x77 {
        return Err(EsError::InvalidStream {
            kind: "AC-3",
            message: "missing AC-3 syncword 0x0B77 at start of stream".to_string(),
        });
    }

    let mut issues = Vec::new();
    let fscod = (data[4] >> 6) & 0x03;
    let frmsizecod = usize::from(data[4] & 0x3F);
    let sample_rate_hz = match fscod {
        0 => 48_000,
        1 => 44_100,
        2 => 32_000,
        _ => 0,
    };
    if sample_rate_hz != 48_000 {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-AUD-001",
            message: format!(
                "AC-3 sample rate {sample_rate_hz} Hz is illegal (DVD requires 48000 Hz)"
            ),
        });
    }
    if frmsizecod >= AC3_FRAME_WORDS_48K.len() {
        return Err(EsError::InvalidStream {
            kind: "AC-3",
            message: format!("invalid AC-3 frmsizecod {frmsizecod}"),
        });
    }
    let bitrate_kbps = AC3_BITRATES_KBPS[frmsizecod / 2];
    if bitrate_kbps > MAX_DVD_AC3_BITRATE_KBPS {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-AUD-002",
            message: format!(
                "AC-3 bitrate {bitrate_kbps} kbps exceeds DVD-Video maximum {MAX_DVD_AC3_BITRATE_KBPS} kbps"
            ),
        });
    }

    let acmod = (data[6] >> 5) & 0x07;
    let lfe_offset = 51
        + 2 * usize::from(acmod & 1 != 0 && acmod != 1)
        + 2 * usize::from(acmod & 4 != 0)
        + 2 * usize::from(acmod == 2);
    let lfe = read_bits_be(data, lfe_offset, 1) as u8;
    let channels = lfe
        + match acmod {
            1 => 1,
            3 | 4 => 3,
            5 | 6 => 4,
            7 => 5,
            _ => 2,
        };

    let mut frames = Vec::new();
    let mut pos = 0usize;
    while pos + 7 <= data.len() {
        if data[pos] != 0x0B || data[pos + 1] != 0x77 {
            issues.push(ComplianceIssue {
                severity: IssueSeverity::Error,
                code: "ES-AUD-003",
                message: format!("lost AC-3 frame sync at byte offset 0x{pos:X}"),
            });
            break;
        }
        let code = usize::from(data[pos + 4] & 0x3F);
        if code >= AC3_FRAME_WORDS_48K.len() {
            break;
        }
        let frame_bytes = AC3_FRAME_WORDS_48K[code] * 2;
        if pos + frame_bytes > data.len() {
            issues.push(ComplianceIssue {
                severity: IssueSeverity::Warning,
                code: "ES-AUD-004",
                message: format!("truncated trailing AC-3 frame at offset 0x{pos:X}"),
            });
            break;
        }
        // 1536 samples @ 48 kHz = 32 ms = 2880 ticks in 90 kHz clock
        frames.push(AudioFrame {
            offset: pos,
            len: frame_bytes,
            duration_ticks: 2880,
        });
        pos += frame_bytes;
    }

    let total_duration_ticks = frames.iter().map(|f| u64::from(f.duration_ticks)).sum();
    Ok(AudioStreamInfo {
        coding_mode: AudioCodingMode::Ac3,
        sample_rate_hz,
        bitrate_kbps,
        channels,
        bits_per_sample: 16,
        frames,
        total_duration_ticks,
        issues,
    })
}

/// MPEG-1 Layer II bitrates (kbps) for bitrate index 1..14.
const MP2_BITRATES_KBPS: [u32; 16] = [
    0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 0,
];

/// Parses an MPEG-1 Layer II (`.mp2`/`.mpa`) audio elementary stream and validates DVD compliance.
pub fn analyze_mp2(data: &[u8]) -> EsResult<AudioStreamInfo> {
    if data.len() < 4 || data[0] != 0xFF || (data[1] & 0xFE) != 0xFC {
        return Err(EsError::InvalidStream {
            kind: "MP2",
            message: "missing MPEG-1 Layer II sync header (0xFFFC/0xFFFD)".to_string(),
        });
    }

    let mut issues = Vec::new();
    let br_idx = usize::from(data[2] >> 4);
    let sr_idx = (data[2] >> 2) & 0x03;
    let sample_rate_hz = match sr_idx {
        0 => 44_100,
        1 => 48_000,
        2 => 32_000,
        _ => 0,
    };
    if sample_rate_hz != 48_000 {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-AUD-010",
            message: format!(
                "MP2 sample rate {sample_rate_hz} Hz is illegal (DVD requires 48000 Hz)"
            ),
        });
    }
    let bitrate_kbps = MP2_BITRATES_KBPS[br_idx];
    if bitrate_kbps == 0 {
        return Err(EsError::InvalidStream {
            kind: "MP2",
            message: "invalid/free MP2 bitrate index".to_string(),
        });
    }
    let channels = if ((data[3] >> 6) & 0x03) == 3 { 1 } else { 2 };

    let mut frames = Vec::new();
    let mut pos = 0usize;
    while pos + 4 <= data.len() {
        if data[pos] != 0xFF || (data[pos + 1] & 0xFE) != 0xFC {
            issues.push(ComplianceIssue {
                severity: IssueSeverity::Error,
                code: "ES-AUD-011",
                message: format!("lost MP2 frame sync at byte offset 0x{pos:X}"),
            });
            break;
        }
        let b_idx = usize::from(data[pos + 2] >> 4);
        let pad = usize::from((data[pos + 2] >> 1) & 1);
        let kbps = MP2_BITRATES_KBPS[b_idx] as usize;
        if kbps == 0 || sample_rate_hz == 0 {
            break;
        }
        let frame_len = (144 * kbps * 1000) / (sample_rate_hz as usize) + pad;
        if pos + frame_len > data.len() {
            break;
        }
        // 1152 samples @ 48 kHz = 24 ms = 2160 ticks in 90 kHz clock
        frames.push(AudioFrame {
            offset: pos,
            len: frame_len,
            duration_ticks: 2160,
        });
        pos += frame_len;
    }

    let total_duration_ticks = frames.iter().map(|f| u64::from(f.duration_ticks)).sum();
    Ok(AudioStreamInfo {
        coding_mode: AudioCodingMode::Mpeg1,
        sample_rate_hz,
        bitrate_kbps,
        channels,
        bits_per_sample: 16,
        frames,
        total_duration_ticks,
        issues,
    })
}

/// Parses a PCM WAV file and validates DVD-Video LPCM compliance (48/96 kHz, 16/20/24-bit, <= 6.144 Mbps).
pub fn analyze_wav_lpcm(data: &[u8]) -> EsResult<AudioStreamInfo> {
    if data.len() < 44 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err(EsError::InvalidStream {
            kind: "WAV/LPCM",
            message: "not a RIFF/WAVE file".to_string(),
        });
    }
    let invalid = |message: &str| EsError::InvalidStream {
        kind: "WAV/LPCM",
        message: message.into(),
    };
    let end = usize::try_from(8 + u64::from(u32::from_le_bytes(data[4..8].try_into().unwrap())))
        .map_err(|_| invalid("RIFF size overflow"))?;
    if end > data.len() {
        return Err(invalid("truncated RIFF container"));
    }
    let mut fmt = None;
    let mut samples = None;
    let mut pos = 12;
    while pos + 8 <= end {
        let size = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let start = pos + 8;
        let next = start
            .checked_add(size)
            .filter(|&n| n <= end)
            .ok_or_else(|| invalid("truncated RIFF chunk"))?;
        match &data[pos..pos + 4] {
            b"fmt " => fmt = Some(&data[start..next]),
            b"data" if samples.is_none() => samples = Some(start..next),
            b"data" => return Err(invalid("multiple WAVE data chunks")),
            _ => (),
        }
        pos = next + size % 2;
    }
    let fmt = fmt
        .filter(|v| v.len() >= 16)
        .ok_or_else(|| invalid("missing WAVE format chunk"))?;
    let samples = samples.ok_or_else(|| invalid("missing WAVE data chunk"))?;
    let u16_at = |off| u16::from_le_bytes(fmt[off..off + 2].try_into().unwrap());
    let channels = u8::try_from(u16_at(2)).map_err(|_| invalid("invalid WAVE channel count"))?;
    let sample_rate_hz = u32::from_le_bytes(fmt[4..8].try_into().unwrap());
    let container_bits = u16_at(14);
    let valid_bits = match u16_at(0) {
        1 => container_bits,
        0xfffe if fmt.len() >= 40 && u16_at(16) >= 22 && fmt[24..40] == crate::lpcm::PCM_GUID => {
            u16_at(18)
        }
        _ => return Err(invalid("unsupported WAVE format")),
    };
    let bits_per_sample = u8::try_from(valid_bits).map_err(|_| invalid("invalid sample depth"))?;
    let sample_bytes = usize::from(container_bits.div_ceil(8));
    let align = sample_bytes * usize::from(channels);
    if !matches!(bits_per_sample, 16 | 20 | 24)
        || sample_bytes != usize::from(bits_per_sample.div_ceil(8))
        || valid_bits > container_bits
        || align == 0
        || align != usize::from(u16_at(12))
        || !samples.len().is_multiple_of(align)
    {
        return Err(invalid(
            "unsupported PCM container width or block alignment",
        ));
    }
    let bitrate_kbps =
        (u64::from(sample_rate_hz) * u64::from(channels) * u64::from(bits_per_sample) / 1000)
            as u32;
    let mut issues = Vec::new();
    if !matches!(sample_rate_hz, 48_000 | 96_000) {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-AUD-020",
            message: format!(
                "LPCM sample rate {sample_rate_hz} Hz is illegal (DVD requires 48000 or 96000 Hz)"
            ),
        });
    }
    if !matches!(bits_per_sample, 16 | 20 | 24) {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-AUD-021",
            message: format!(
                "LPCM bit depth {bits_per_sample} is illegal (DVD requires 16, 20, or 24-bit)"
            ),
        });
    }
    if channels == 0 || channels > 8 {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-AUD-022",
            message: format!("LPCM channel count {channels} out of range 1..=8"),
        });
    }
    if bitrate_kbps > MAX_DVD_LPCM_BITRATE_KBPS {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-AUD-023",
            message: format!(
                "LPCM bitrate {bitrate_kbps} kbps exceeds DVD-Video limit {MAX_DVD_LPCM_BITRATE_KBPS} kbps"
            ),
        });
    }

    // DVD LPCM audio access units are 1/600 second = 150 ticks in 90 kHz clock
    let bytes_per_unit = ((sample_rate_hz / 600) as usize) * align;
    let mut frames = Vec::new();
    if bytes_per_unit != 0 {
        for offset in samples.clone().step_by(bytes_per_unit) {
            let len = (samples.end - offset).min(bytes_per_unit);
            frames.push(AudioFrame {
                offset,
                len,
                duration_ticks: ((len / align) as u64 * 90_000 / u64::from(sample_rate_hz)) as u32,
            });
        }
    }

    let total_duration_ticks = frames.iter().map(|f| u64::from(f.duration_ticks)).sum();
    Ok(AudioStreamInfo {
        coding_mode: AudioCodingMode::Lpcm,
        sample_rate_hz,
        bitrate_kbps,
        channels,
        bits_per_sample,
        frames,
        total_duration_ticks,
        issues,
    })
}

/// DTS core sample rate table (`SFREQ` 4-bit index, ETSI TS 102 114).
const DTS_SAMPLE_RATES_HZ: [u32; 16] = [
    0, 8_000, 16_000, 32_000, 0, 0, 11_025, 22_050, 44_100, 0, 0, 12_000, 24_000, 48_000, 0, 0,
];

/// DTS core transmission bitrate table in kbps (`RATE` 5-bit index, ETSI TS 102 114).
const DTS_BITRATES_KBPS: [u32; 32] = [
    32, 56, 64, 96, 112, 128, 192, 224, 256, 320, 384, 448, 512, 576, 640, 768, 960, 1024, 1152,
    1280, 1344, 1408, 1411, 1472, 1536, 1920, 2048, 3072, 3840, 0, 0, 0,
];

fn read_bits_be(data: &[u8], bit_offset: usize, count: usize) -> u32 {
    let mut val = 0u32;
    for i in 0..count {
        let pos = bit_offset + i;
        let byte = data.get(pos / 8).copied().unwrap_or(0);
        let bit = (byte >> (7 - (pos % 8))) & 1;
        val = (val << 1) | u32::from(bit);
    }
    val
}

/// Parses a big-endian DTS Core elementary stream (`.dts`, sync `0x7FFE8001`) and validates
/// DVD-Video compliance (48 kHz, bitrate ≤ 1536 kbps).
pub fn analyze_dts(data: &[u8]) -> EsResult<AudioStreamInfo> {
    if data.len() < 12 || data[0..4] != [0x7F, 0xFE, 0x80, 0x01] {
        return Err(EsError::InvalidStream {
            kind: "DTS",
            message: "missing big-endian DTS core syncword 0x7FFE8001".to_string(),
        });
    }

    let mut issues = Vec::new();
    let nblks = read_bits_be(data, 39, 7);
    let fsize = read_bits_be(data, 46, 14) as usize + 1;
    let amode = read_bits_be(data, 60, 6);
    let sfreq_idx = read_bits_be(data, 66, 4) as usize;
    let rate_idx = read_bits_be(data, 70, 5) as usize;

    let sample_rate_hz = DTS_SAMPLE_RATES_HZ[sfreq_idx];
    let bitrate_kbps = DTS_BITRATES_KBPS[rate_idx];
    if sample_rate_hz != 48_000 {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-AUD-030",
            message: format!(
                "DTS sample rate {sample_rate_hz} Hz is illegal (DVD requires 48000 Hz)"
            ),
        });
    }
    if bitrate_kbps > MAX_DVD_DTS_BITRATE_KBPS {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-AUD-031",
            message: format!(
                "DTS bitrate {bitrate_kbps} kbps exceeds DVD-Video limit {MAX_DVD_DTS_BITRATE_KBPS} kbps"
            ),
        });
    }
    if fsize < 96 {
        return Err(EsError::InvalidStream {
            kind: "DTS",
            message: format!("invalid DTS core frame size {fsize}"),
        });
    }

    let channels = match amode {
        0 => 1,
        5 | 6 => 3,
        7 | 8 => 4,
        9 => 5,
        10..=15 => 6,
        _ => 2,
    };

    let mut frames = Vec::new();
    let mut pos = 0usize;
    while pos + 12 <= data.len() {
        if data[pos..pos + 4] != [0x7F, 0xFE, 0x80, 0x01] {
            issues.push(ComplianceIssue {
                severity: IssueSeverity::Error,
                code: "ES-AUD-032",
                message: format!("lost DTS frame sync at byte offset 0x{pos:X}"),
            });
            break;
        }
        let f_nblks = read_bits_be(&data[pos..], 39, 7);
        let f_bytes = read_bits_be(&data[pos..], 46, 14) as usize + 1;
        if f_bytes < 96 || pos + f_bytes > data.len() {
            break;
        }
        let samples = (f_nblks + 1) * 32;
        let duration_ticks = if sample_rate_hz > 0 {
            ((u64::from(samples) * 90_000) / u64::from(sample_rate_hz)) as u32
        } else {
            ((u64::from((nblks + 1) * 32) * 90_000) / 48_000) as u32
        };
        frames.push(AudioFrame {
            offset: pos,
            len: f_bytes,
            duration_ticks: duration_ticks.max(1),
        });
        pos += f_bytes;
    }

    let total_duration_ticks = frames.iter().map(|f| u64::from(f.duration_ticks)).sum();
    Ok(AudioStreamInfo {
        coding_mode: AudioCodingMode::Dts,
        sample_rate_hz,
        bitrate_kbps,
        channels,
        bits_per_sample: 24,
        frames,
        total_duration_ticks,
        issues,
    })
}

/// Auto-detects and analyzes an elementary audio stream (`AC-3`, `MP2`, `WAV/LPCM`, or `DTS`).
pub fn analyze_audio_auto(data: &[u8]) -> EsResult<AudioStreamInfo> {
    if data.len() >= 2 && data[0] == 0x0B && data[1] == 0x77 {
        analyze_ac3(data)
    } else if data.len() >= 4 && data[0..4] == [0x7F, 0xFE, 0x80, 0x01] {
        analyze_dts(data)
    } else if data.len() >= 2 && data[0] == 0xFF && (data[1] & 0xFE) == 0xFC {
        analyze_mp2(data)
    } else if data.len() >= 12 && &data[0..4] == b"RIFF" && &data[8..12] == b"WAVE" {
        analyze_wav_lpcm(data)
    } else {
        Err(EsError::InvalidStream {
            kind: "Audio",
            message: "unrecognized elementary audio format (supported: AC-3, DTS, MP2, WAV/LPCM)"
                .to_string(),
        })
    }
}

/// Generates a synthetic 48 kHz 768 kbps 5.1 DTS core stream for testing.
pub fn build_synthetic_dts_stream(frame_count: usize) -> Vec<u8> {
    // 512 samples/frame (NBLKS=15), 1006 bytes/frame (FSIZE=1005), AMODE=9 (5ch), SFREQ=13 (48kHz), RATE=15 (768kbps)
    const FRAME_BYTES: usize = 1006;
    let mut out = Vec::with_capacity(frame_count * FRAME_BYTES);
    for _ in 0..frame_count {
        let mut frame = vec![0u8; FRAME_BYTES];
        frame[0..4].copy_from_slice(&[0x7F, 0xFE, 0x80, 0x01]);
        // Bits 32..39: FTYPE=1, SHORT=31, CPF=0 -> 0b1111_1100 = 0xFC (7 bits)
        // Bits 39..46: NBLKS=15 (0b0001111)
        // Bits 46..60: FSIZE=1005 (0b00_0011_1110_1101)
        // Bits 60..66: AMODE=9 (0b001001)
        // Bits 66..70: SFREQ=13 (0b1101)
        // Bits 70..75: RATE=15 (0b01111)
        let write_bits = |buf: &mut [u8], bit_off: usize, count: usize, val: u32| {
            for i in 0..count {
                let b = (val >> (count - 1 - i)) & 1;
                let pos = bit_off + i;
                if b != 0 {
                    buf[pos / 8] |= 1 << (7 - (pos % 8));
                }
            }
        };
        write_bits(&mut frame, 32, 1, 1);
        write_bits(&mut frame, 33, 5, 31);
        write_bits(&mut frame, 38, 1, 0);
        write_bits(&mut frame, 39, 7, 15);
        write_bits(&mut frame, 46, 14, (FRAME_BYTES as u32) - 1);
        write_bits(&mut frame, 60, 6, 9);
        write_bits(&mut frame, 66, 4, 13);
        write_bits(&mut frame, 70, 5, 15);
        out.extend_from_slice(&frame);
    }
    out
}

/// Generates a tiny, spec-compliant synthetic 48 kHz 192 kbps stereo AC-3 stream for testing.
pub fn build_synthetic_ac3_stream(frame_count: usize) -> Vec<u8> {
    // frmsizecod = 20 -> 192 kbps @ 48 kHz -> 384 words = 768 bytes per frame
    const FRAME_BYTES: usize = 768;
    let mut out = Vec::with_capacity(frame_count * FRAME_BYTES);
    for _ in 0..frame_count {
        let mut frame = vec![0u8; FRAME_BYTES];
        frame[0] = 0x0B;
        frame[1] = 0x77;
        frame[4] = 20; // fscod=0 (48kHz), frmsizecod=20 (192kbps)
        frame[5] = 0x40; // bsid=8, bsmod=0
        frame[6] = 0x40; // acmod=2 (2/0 stereo)
        out.extend_from_slice(&frame);
    }
    out
}
