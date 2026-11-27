//! Complete ISO/IEC 13818-2 Annex B VLC tables (encoder + decoder) and DVD-Video
//! quantization matrices (MPEG Standard + custom Fox1, Avamat6, QLB, and Anime matrices).

#![allow(
    clippy::unusual_byte_groupings,
    clippy::unreadable_literal,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::match_same_arms
)]

use std::sync::LazyLock;

use crate::bitstream::{BitReaderBe, BitWriterBe};

/// Quantization matrix preset for DVD-Video MPEG-2 encoding.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum QuantMatrixPreset {
    /// Default adapted MPEG matrix (standard MPEG intra + gentle 16..33 non-intra, best all-around 2–8 Mbps).
    #[default]
    HcMpeg,
    /// ISO/IEC 13818-2 standard MPEG-2 intra & flat-16 non-intra matrices.
    MpegDefault,
    /// Custom general-purpose DVD quantization matrix.
    Hc,
    /// High-bitrate sharp cinema matrix (Fox1 / high-detail preservation, 6–9.8 Mbps).
    Fox1,
    /// Balanced mid-bitrate DVD matrix (Avamat6-style, 3.5–6 Mbps).
    Avamat6,
    /// Low-bitrate smooth matrix (QLB-style, 2–4 Mbps, minimizes mosquito noise).
    Qlb,
    /// Specialized 2D Anime / Cel-Shaded CG matrix (flat high-freq intra 8..32 prevents ink-line ringing; clean 16..20 inter).
    Anime,
}

impl QuantMatrixPreset {
    /// All built-in quantization matrix presets in UI display order.
    pub const ALL: &'static [Self] = &[
        Self::HcMpeg,
        Self::MpegDefault,
        Self::Hc,
        Self::Fox1,
        Self::Avamat6,
        Self::Qlb,
        Self::Anime,
    ];

    /// Stable machine identifier used in CLI flags, `.quark.json`, and Studio IPC.
    pub const fn id(self) -> &'static str {
        match self {
            Self::HcMpeg => "hc-mpeg",
            Self::MpegDefault => "mpeg-default",
            Self::Hc => "hc",
            Self::Fox1 => "fox1",
            Self::Avamat6 => "avamat6",
            Self::Qlb => "qlb",
            Self::Anime => "anime",
        }
    }

    /// Human-readable display label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::HcMpeg => "Quark Balanced (Default)",
            Self::MpegDefault => "MPEG-2 Standard (ISO 13818-2)",
            Self::Hc => "DVD General Purpose",
            Self::Fox1 => "Fox1 (High-Bitrate Cinema)",
            Self::Avamat6 => "Avamat6 (Mid-Bitrate Balanced)",
            Self::Qlb => "QLB (Low-Bitrate Smooth)",
            Self::Anime => "Anime / 2D Cel-Shaded",
        }
    }

    /// Short description of when to use this preset.
    pub const fn description(self) -> &'static str {
        match self {
            Self::HcMpeg => {
                "Standard intra + gentle 16..33 non-intra roll-off; best all-around 2–8 Mbps."
            }
            Self::MpegDefault => {
                "ISO/IEC 13818-2 standard intra matrix and flat-16 non-intra matrix."
            }
            Self::Hc => "General-purpose DVD matrix tuned for balanced detail and compression.",
            Self::Fox1 => "High-detail preservation for 6–9.8 Mbps cinema masters.",
            Self::Avamat6 => "Balanced mid-bitrate DVD matrix for 3.5–6 Mbps encodes.",
            Self::Qlb => "Smooth low-bitrate matrix for 2–4 Mbps; minimizes mosquito noise.",
            Self::Anime => {
                "Flat high-freq intra prevents ink-line ringing; clean inter preserves flat cel fills."
            }
        }
    }

    /// Parses a preset from its string ID (accepts common aliases).
    pub fn from_id(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "hc-mpeg" | "hcmpeg" | "balanced" => Some(Self::HcMpeg),
            "mpeg-default" | "mpeg" | "mpegstd" | "standard" | "default" => Some(Self::MpegDefault),
            "hc" | "general" => Some(Self::Hc),
            "fox1" | "fox" => Some(Self::Fox1),
            "avamat6" | "avamat" => Some(Self::Avamat6),
            "qlb" => Some(Self::Qlb),
            "anime" | "cel" | "cg" => Some(Self::Anime),
            _ => None,
        }
    }

    pub fn matrices(self) -> ([u8; 64], [u8; 64]) {
        match self {
            Self::HcMpeg => (DEFAULT_INTRA_QM, HC_MPEG_NON_INTRA_QM),
            Self::MpegDefault => (DEFAULT_INTRA_QM, DEFAULT_NON_INTRA_QM),
            Self::Hc => (HC_INTRA_QM, HC_NON_INTRA_QM),
            Self::Fox1 => (FOX1_INTRA_QM, FOX1_NON_INTRA_QM),
            Self::Avamat6 => (AVAMAT6_INTRA_QM, AVAMAT6_NON_INTRA_QM),
            Self::Qlb => (QLB_INTRA_QM, QLB_NON_INTRA_QM),
            Self::Anime => (ANIME_INTRA_QM, ANIME_NON_INTRA_QM),
        }
    }
}

/// Specialized Anime / Cel-Shaded CG intra matrix (flat high freqs `24..32` preserve crisp 1–2px ink lines without Gibbs ringing).
pub const ANIME_INTRA_QM: [u8; 64] = [
    8, 16, 18, 20, 22, 24, 24, 24, 16, 16, 18, 20, 22, 24, 24, 24, 18, 18, 20, 22, 24, 26, 26, 26,
    20, 20, 22, 24, 26, 28, 28, 28, 22, 22, 24, 26, 28, 30, 30, 30, 24, 24, 26, 28, 30, 30, 32, 32,
    24, 24, 26, 28, 30, 32, 32, 32, 24, 24, 26, 28, 30, 32, 32, 32,
];

/// Specialized Anime / Cel-Shaded CG non-intra matrix (clean `16..20` preserves flat cel fills without mosquito noise).
pub const ANIME_NON_INTRA_QM: [u8; 64] = [
    16, 16, 16, 16, 17, 17, 18, 18, 16, 16, 16, 17, 17, 18, 18, 18, 16, 16, 17, 17, 18, 18, 18, 19,
    16, 17, 17, 18, 18, 18, 19, 19, 17, 17, 18, 18, 18, 19, 19, 20, 17, 18, 18, 18, 19, 19, 20, 20,
    18, 18, 18, 19, 19, 20, 20, 20, 18, 18, 19, 19, 20, 20, 20, 20,
];

/// Adapted MPEG non-intra matrix (16..33 gentle high-frequency roll-off).
pub const HC_MPEG_NON_INTRA_QM: [u8; 64] = [
    16, 17, 18, 19, 20, 21, 22, 23, 17, 18, 19, 20, 21, 22, 23, 24, 18, 19, 20, 21, 22, 23, 24, 25,
    19, 20, 21, 22, 23, 24, 26, 27, 20, 21, 22, 23, 25, 26, 27, 28, 21, 22, 23, 24, 26, 27, 28, 30,
    22, 23, 24, 26, 27, 28, 30, 31, 23, 24, 25, 27, 28, 30, 31, 33,
];

/// General-purpose custom DVD intra quantization matrix.
pub const HC_INTRA_QM: [u8; 64] = [
    8, 9, 13, 20, 23, 27, 29, 34, 9, 11, 16, 23, 26, 29, 34, 39, 12, 16, 21, 25, 28, 33, 39, 45,
    15, 20, 25, 28, 33, 38, 44, 52, 19, 24, 28, 33, 38, 43, 51, 60, 23, 27, 32, 38, 42, 49, 58, 68,
    27, 31, 37, 42, 48, 57, 67, 77, 30, 36, 41, 47, 55, 65, 76, 87,
];

/// General-purpose custom DVD non-intra quantization matrix.
pub const HC_NON_INTRA_QM: [u8; 64] = [
    16, 16, 18, 20, 22, 24, 27, 30, 16, 17, 19, 22, 24, 27, 30, 34, 18, 19, 22, 24, 27, 30, 34, 39,
    20, 22, 24, 27, 30, 34, 39, 45, 22, 24, 27, 30, 34, 39, 45, 52, 24, 27, 30, 34, 39, 45, 52, 60,
    27, 30, 34, 39, 45, 52, 60, 69, 30, 34, 39, 45, 52, 60, 69, 79,
];

/// Default ISO/IEC 13818-2 intra quantization matrix (Table 7-1, raster order).
pub const DEFAULT_INTRA_QM: [u8; 64] = [
    8, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37, 19, 22, 26, 27, 29, 34, 34, 38,
    22, 22, 26, 27, 29, 34, 37, 40, 22, 26, 27, 29, 32, 35, 40, 48, 26, 27, 29, 32, 35, 40, 48, 58,
    26, 27, 29, 34, 38, 46, 56, 69, 27, 29, 35, 38, 46, 56, 69, 83,
];

/// Default ISO/IEC 13818-2 non-intra quantization matrix (flat 16).
pub const DEFAULT_NON_INTRA_QM: [u8; 64] = [16; 64];

/// High-bitrate film detail preservation matrix (Fox1-style).
pub const FOX1_INTRA_QM: [u8; 64] = [
    8, 8, 9, 11, 13, 13, 14, 17, 8, 8, 11, 12, 13, 14, 17, 18, 9, 11, 13, 13, 14, 17, 17, 19, 11,
    11, 13, 13, 14, 17, 18, 20, 11, 13, 13, 14, 16, 17, 20, 24, 13, 13, 14, 16, 17, 20, 24, 29, 13,
    14, 14, 17, 19, 23, 28, 34, 14, 14, 17, 19, 23, 28, 34, 41,
];

pub const FOX1_NON_INTRA_QM: [u8; 64] = [
    8, 8, 8, 9, 9, 9, 9, 10, 8, 8, 9, 9, 9, 9, 10, 10, 8, 9, 9, 9, 9, 10, 10, 10, 9, 9, 9, 9, 10,
    10, 10, 10, 9, 9, 9, 10, 10, 10, 10, 11, 9, 9, 10, 10, 10, 10, 11, 11, 9, 10, 10, 10, 10, 11,
    11, 12, 10, 10, 10, 10, 11, 11, 12, 12,
];

/// Balanced DVD-Video mid-bitrate matrix (Avamat6-style).
pub const AVAMAT6_INTRA_QM: [u8; 64] = [
    8, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37, 19, 22, 26, 27, 29, 34, 37, 40,
    22, 22, 26, 27, 29, 34, 38, 42, 22, 26, 27, 29, 32, 36, 42, 50, 26, 27, 29, 32, 36, 42, 50, 62,
    26, 27, 29, 35, 40, 48, 60, 74, 27, 29, 35, 40, 48, 60, 74, 90,
];

pub const AVAMAT6_NON_INTRA_QM: [u8; 64] = [
    16, 17, 18, 19, 20, 21, 22, 23, 17, 18, 19, 20, 21, 22, 23, 24, 18, 19, 20, 21, 22, 23, 24, 25,
    19, 20, 21, 22, 23, 24, 26, 27, 20, 21, 22, 23, 25, 26, 27, 28, 21, 22, 23, 24, 26, 27, 28, 30,
    22, 23, 24, 26, 27, 28, 30, 31, 23, 24, 25, 27, 28, 30, 31, 33,
];

/// Low-bitrate smooth matrix (QLB-style).
pub const QLB_INTRA_QM: [u8; 64] = [
    8, 16, 19, 22, 26, 27, 29, 34, 16, 16, 22, 24, 27, 29, 34, 37, 19, 22, 26, 27, 29, 34, 34, 38,
    22, 22, 26, 27, 29, 34, 37, 40, 22, 26, 27, 29, 32, 35, 40, 48, 26, 27, 29, 32, 35, 40, 48, 58,
    26, 27, 29, 34, 38, 46, 56, 69, 27, 29, 35, 38, 46, 56, 69, 83,
];

pub const QLB_NON_INTRA_QM: [u8; 64] = [
    16, 17, 18, 19, 20, 21, 22, 23, 17, 18, 19, 20, 21, 22, 23, 25, 18, 19, 20, 21, 22, 23, 24, 26,
    19, 20, 21, 22, 23, 24, 26, 28, 20, 21, 22, 23, 24, 26, 28, 30, 21, 22, 23, 24, 26, 28, 30, 32,
    22, 23, 24, 26, 28, 30, 32, 35, 23, 24, 26, 28, 30, 32, 35, 38,
];

/// MPEG-2 zig-zag scan order (`scan[0]`, Table 7-2).
pub const SCAN_ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// MPEG-2 alternate scan order (`scan[1]`, Table 7-3).
pub const SCAN_ALTERNATE: [usize; 64] = [
    0, 8, 16, 24, 1, 9, 2, 10, 17, 25, 32, 40, 48, 56, 57, 49, 41, 33, 26, 18, 3, 11, 4, 12, 19,
    27, 34, 42, 50, 58, 35, 43, 51, 59, 20, 28, 5, 13, 6, 14, 21, 29, 36, 44, 52, 60, 37, 45, 53,
    61, 22, 30, 7, 15, 23, 31, 38, 46, 54, 62, 39, 47, 55, 63,
];

/// MPEG-2 non-linear quantizer scale table (Table 7-6, `q_scale_type == 1`).
pub const NON_LINEAR_QSCALE: [i32; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 18, 20, 22, 24, 28, 32, 36, 40, 44, 48, 52, 56, 64,
    72, 80, 88, 96, 104, 112,
];

/// Computes `quantiser_scale` from 5-bit `quantiser_scale_code` (`1..=31`).
#[inline]
pub fn quant_scale(code: usize, non_linear: bool, is_mpeg2: bool) -> i32 {
    if is_mpeg2 && non_linear {
        NON_LINEAR_QSCALE[code.clamp(1, 31)]
    } else {
        (code.clamp(1, 31) as i32) * 2
    }
}

/// Decoded macroblock mode flags from Tables B.2 / B.3 / B.4.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MbType {
    pub quant: bool,
    pub motion_forward: bool,
    pub motion_backward: bool,
    pub pattern: bool,
    pub intra: bool,
}

/// Table B.1: `macroblock_address_increment` (1..=33).
pub const MB_ADDR_INC_TABLE: &[(u32, usize, usize)] = &[
    (0b1, 1, 1),
    (0b011, 3, 2),
    (0b010, 3, 3),
    (0b0011, 4, 4),
    (0b0010, 4, 5),
    (0b00011, 5, 6),
    (0b00010, 5, 7),
    (0b0000111, 7, 8),
    (0b0000110, 7, 9),
    (0b00001011, 8, 10),
    (0b00001010, 8, 11),
    (0b00001001, 8, 12),
    (0b00001000, 8, 13),
    (0b00000111, 8, 14),
    (0b00000110, 8, 15),
    (0b0000010111, 10, 16),
    (0b0000010110, 10, 17),
    (0b0000010101, 10, 18),
    (0b0000010100, 10, 19),
    (0b0000010011, 10, 20),
    (0b0000010010, 10, 21),
    (0b00000100011, 11, 22),
    (0b00000100010, 11, 23),
    (0b00000100001, 11, 24),
    (0b00000100000, 11, 25),
    (0b00000011111, 11, 26),
    (0b00000011110, 11, 27),
    (0b00000011101, 11, 28),
    (0b00000011100, 11, 29),
    (0b00000011011, 11, 30),
    (0b00000011010, 11, 31),
    (0b00000011001, 11, 32),
    (0b00000011000, 11, 33),
];

pub fn decode_mb_addr_inc(br: &mut BitReaderBe<'_>) -> Option<usize> {
    let mut total = 0usize;
    loop {
        if br.eof() {
            return None;
        }
        if br.peek_bits(11) == 0b000_0000_1111 {
            br.skip_bits(11);
            continue;
        }
        if br.peek_bits(11) == 0b000_0000_1000 {
            br.skip_bits(11);
            total += 33;
            continue;
        }
        for &(code, len, val) in MB_ADDR_INC_TABLE {
            if br.peek_bits(len) == code {
                br.skip_bits(len);
                return Some(total + val);
            }
        }
        return None;
    }
}

pub fn encode_mb_addr_inc(bw: &mut BitWriterBe, mut inc: usize) {
    while inc > 33 {
        bw.write_bits(0b000_0000_1000, 11);
        inc -= 33;
    }
    let (code, len, _) = MB_ADDR_INC_TABLE[inc.saturating_sub(1).min(32)];
    bw.write_bits(code, len);
}

/// Decodes `macroblock_type` for picture coding type `1` (I), `2` (P), or `3` (B).
pub fn decode_mb_type(br: &mut BitReaderBe<'_>, pic_type: u8) -> Option<MbType> {
    match pic_type {
        1 => {
            let b0 = br.read_bit();
            if b0 {
                Some(MbType {
                    intra: true,
                    ..MbType::default()
                })
            } else if br.read_bit() {
                Some(MbType {
                    quant: true,
                    intra: true,
                    ..MbType::default()
                })
            } else {
                None
            }
        }
        2 => {
            // Table B.3 (P-pictures)
            if br.peek_bits(1) == 0b1 {
                br.skip_bits(1);
                Some(MbType {
                    motion_forward: true,
                    pattern: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(2) == 0b01 {
                br.skip_bits(2);
                Some(MbType {
                    pattern: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(3) == 0b001 {
                br.skip_bits(3);
                Some(MbType {
                    motion_forward: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(5) == 0b00011 {
                br.skip_bits(5);
                Some(MbType {
                    intra: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(5) == 0b00010 {
                br.skip_bits(5);
                Some(MbType {
                    quant: true,
                    motion_forward: true,
                    pattern: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(5) == 0b00001 {
                br.skip_bits(5);
                Some(MbType {
                    quant: true,
                    pattern: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(6) == 0b000001 {
                br.skip_bits(6);
                Some(MbType {
                    quant: true,
                    intra: true,
                    ..MbType::default()
                })
            } else {
                None
            }
        }
        3 => {
            // Table B.4 (B-pictures)
            if br.peek_bits(2) == 0b10 {
                br.skip_bits(2);
                Some(MbType {
                    motion_forward: true,
                    motion_backward: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(2) == 0b11 {
                br.skip_bits(2);
                Some(MbType {
                    motion_forward: true,
                    motion_backward: true,
                    pattern: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(3) == 0b010 {
                br.skip_bits(3);
                Some(MbType {
                    motion_backward: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(3) == 0b011 {
                br.skip_bits(3);
                Some(MbType {
                    motion_backward: true,
                    pattern: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(4) == 0b0010 {
                br.skip_bits(4);
                Some(MbType {
                    motion_forward: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(4) == 0b0011 {
                br.skip_bits(4);
                Some(MbType {
                    motion_forward: true,
                    pattern: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(5) == 0b00011 {
                br.skip_bits(5);
                Some(MbType {
                    intra: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(5) == 0b00010 {
                br.skip_bits(5);
                Some(MbType {
                    quant: true,
                    motion_forward: true,
                    motion_backward: true,
                    pattern: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(6) == 0b000011 {
                br.skip_bits(6);
                Some(MbType {
                    quant: true,
                    motion_forward: true,
                    pattern: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(6) == 0b000010 {
                br.skip_bits(6);
                Some(MbType {
                    quant: true,
                    motion_backward: true,
                    pattern: true,
                    ..MbType::default()
                })
            } else if br.peek_bits(6) == 0b000001 {
                br.skip_bits(6);
                Some(MbType {
                    quant: true,
                    intra: true,
                    ..MbType::default()
                })
            } else {
                None
            }
        }
        _ => None,
    }
}

pub fn encode_mb_type(bw: &mut BitWriterBe, pic_type: u8, t: MbType) {
    match pic_type {
        1 => {
            if t.quant {
                bw.write_bits(0b01, 2);
            } else {
                bw.write_bits(0b1, 1);
            }
        }
        2 => match (t.quant, t.motion_forward, t.pattern, t.intra) {
            (false, true, true, false) => bw.write_bits(0b1, 1),
            (false, false, true, false) => bw.write_bits(0b01, 2),
            (false, true, false, false) => bw.write_bits(0b001, 3),
            (false, false, false, true) => bw.write_bits(0b00011, 5),
            (true, true, true, false) => bw.write_bits(0b00010, 5),
            (true, false, true, false) => bw.write_bits(0b00001, 5),
            (true, false, false, true) => bw.write_bits(0b000001, 6),
            _ => bw.write_bits(0b00011, 5),
        },
        3 => match (
            t.quant,
            t.motion_forward,
            t.motion_backward,
            t.pattern,
            t.intra,
        ) {
            (false, true, true, false, false) => bw.write_bits(0b10, 2),
            (false, true, true, true, false) => bw.write_bits(0b11, 2),
            (false, false, true, false, false) => bw.write_bits(0b010, 3),
            (false, false, true, true, false) => bw.write_bits(0b011, 3),
            (false, true, false, false, false) => bw.write_bits(0b0010, 4),
            (false, true, false, true, false) => bw.write_bits(0b0011, 4),
            (false, false, false, false, true) => bw.write_bits(0b00011, 5),
            (true, true, true, true, false) => bw.write_bits(0b00010, 5),
            (true, true, false, true, false) => bw.write_bits(0b000011, 6),
            (true, false, true, true, false) => bw.write_bits(0b000010, 6),
            (true, false, false, false, true) => bw.write_bits(0b000001, 6),
            _ => bw.write_bits(0b00011, 5),
        },
        _ => {}
    }
}

/// Complete 64-entry ISO/IEC 13818-2 Table B.9 (`coded_block_pattern`) — exact prefix-free codes.
pub const CBP_EXACT_64: &[(u32, usize, u8)] = &[
    (0b111, 3, 60),
    (0b1101, 4, 4),
    (0b1100, 4, 8),
    (0b1011, 4, 16),
    (0b1010, 4, 32),
    (0b10011, 5, 12),
    (0b10010, 5, 48),
    (0b10001, 5, 20),
    (0b10000, 5, 40),
    (0b01111, 5, 28),
    (0b01110, 5, 44),
    (0b01101, 5, 52),
    (0b01100, 5, 56),
    (0b01011, 5, 1),
    (0b01010, 5, 61),
    (0b01001, 5, 2),
    (0b01000, 5, 62),
    (0b001111, 6, 24),
    (0b001110, 6, 36),
    (0b001101, 6, 3),
    (0b001100, 6, 63),
    (0b0010111, 7, 5),
    (0b0010110, 7, 9),
    (0b0010101, 7, 17),
    (0b0010100, 7, 33),
    (0b0010011, 7, 6),
    (0b0010010, 7, 10),
    (0b0010001, 7, 18),
    (0b0010000, 7, 34),
    (0b00011111, 8, 7),
    (0b00011110, 8, 11),
    (0b00011101, 8, 19),
    (0b00011100, 8, 35),
    (0b00011011, 8, 13),
    (0b00011010, 8, 49),
    (0b00011001, 8, 21),
    (0b00011000, 8, 41),
    (0b00010111, 8, 14),
    (0b00010110, 8, 50),
    (0b00010101, 8, 22),
    (0b00010100, 8, 42),
    (0b00010011, 8, 15),
    (0b00010010, 8, 51),
    (0b00010001, 8, 23),
    (0b00010000, 8, 43),
    (0b00001111, 8, 25),
    (0b00001110, 8, 37),
    (0b00001101, 8, 26),
    (0b00001100, 8, 38),
    (0b00001011, 8, 29),
    (0b00001010, 8, 45),
    (0b00001001, 8, 53),
    (0b00001000, 8, 57),
    (0b00000111, 8, 30),
    (0b00000110, 8, 46),
    (0b00000101, 8, 54),
    (0b00000100, 8, 58),
    (0b000000111, 9, 31),
    (0b000000110, 9, 47),
    (0b000000101, 9, 55),
    (0b000000100, 9, 59),
    (0b000000011, 9, 27),
    (0b000000010, 9, 39),
    (0b000000001, 9, 0),
];

pub fn decode_cbp(br: &mut BitReaderBe<'_>) -> Option<u8> {
    for &(code, len, cbp) in CBP_EXACT_64 {
        if br.peek_bits(len) == code {
            br.skip_bits(len);
            return Some(cbp);
        }
    }
    None
}

pub fn encode_cbp(bw: &mut BitWriterBe, cbp: u8) {
    for &(code, len, val) in CBP_EXACT_64 {
        if val == (cbp & 0x3F) {
            bw.write_bits(code, len);
            return;
        }
    }
}

/// Table B.10: `motion_code` (`-16..=+16`, unsigned magnitude `1..=16` followed by sign bit).
pub const MOTION_CODE_MAG: &[(u32, usize, i32)] = &[
    (0b01, 2, 1),
    (0b001, 3, 2),
    (0b0001, 4, 3),
    (0b000011, 6, 4),
    (0b0000101, 7, 5),
    (0b0000100, 7, 6),
    (0b0000011, 7, 7),
    (0b000001011, 9, 8),
    (0b000001010, 9, 9),
    (0b000001001, 9, 10),
    (0b0000010001, 10, 11),
    (0b0000010000, 10, 12),
    (0b0000001111, 10, 13),
    (0b0000001110, 10, 14),
    (0b0000001101, 10, 15),
    (0b0000001100, 10, 16),
];

pub fn decode_motion_code(br: &mut BitReaderBe<'_>) -> Option<i32> {
    if br.peek_bits(1) == 1 {
        br.skip_bits(1);
        return Some(0);
    }
    for &(code, len, mag) in MOTION_CODE_MAG {
        if br.peek_bits(len) == code {
            br.skip_bits(len);
            let sign = br.read_bit();
            return Some(if sign { -mag } else { mag });
        }
    }
    None
}

pub fn encode_motion_code(bw: &mut BitWriterBe, val: i32) {
    if val == 0 {
        bw.write_bits(1, 1);
        return;
    }
    let mag = val.abs().clamp(1, 16);
    let (code, len, _) = MOTION_CODE_MAG[(mag - 1) as usize];
    bw.write_bits(code, len);
    bw.write_bit(val < 0);
}

/// Table B.12: `dct_dc_size_luminance` (`0..=11`).
pub const DC_SIZE_LUM: [(u32, usize); 12] = [
    (0b100, 3),
    (0b00, 2),
    (0b01, 2),
    (0b101, 3),
    (0b110, 3),
    (0b1110, 4),
    (0b11110, 5),
    (0b111110, 6),
    (0b1111110, 7),
    (0b11111110, 8),
    (0b111111110, 9),
    (0b111111111, 9),
];

/// Table B.13: `dct_dc_size_chrominance` (`0..=11`).
pub const DC_SIZE_CHROM: [(u32, usize); 12] = [
    (0b00, 2),
    (0b01, 2),
    (0b10, 2),
    (0b110, 3),
    (0b1110, 4),
    (0b11110, 5),
    (0b111110, 6),
    (0b1111110, 7),
    (0b11111110, 8),
    (0b111111110, 9),
    (0b1111111110, 10),
    (0b1111111111, 10),
];

pub fn decode_dc_size_lum(br: &mut BitReaderBe<'_>) -> Option<usize> {
    for (val, &(code, len)) in DC_SIZE_LUM.iter().enumerate() {
        if br.peek_bits(len) == code {
            br.skip_bits(len);
            return Some(val);
        }
    }
    None
}

pub fn decode_dc_size_chrom(br: &mut BitReaderBe<'_>) -> Option<usize> {
    for (val, &(code, len)) in DC_SIZE_CHROM.iter().enumerate() {
        if br.peek_bits(len) == code {
            br.skip_bits(len);
            return Some(val);
        }
    }
    None
}

pub fn encode_dc_diff(bw: &mut BitWriterBe, diff: i32, is_luma: bool) {
    let abs = diff.unsigned_abs();
    let size = if abs == 0 {
        0usize
    } else {
        (32 - abs.leading_zeros() as usize).min(11)
    };
    let (code, len) = if is_luma {
        DC_SIZE_LUM[size]
    } else {
        DC_SIZE_CHROM[size]
    };
    bw.write_bits(code, len);
    if size > 0 {
        let bits = if diff > 0 {
            diff as u32
        } else {
            (diff + ((1 << size) - 1)) as u32
        };
        bw.write_bits(bits, size);
    }
}

/// Decoded AC / Non-Intra DCT coefficient token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcToken {
    Eob,
    Coeff { run: usize, level: i32 },
}

/// Complete ISO/IEC 13818-2 Table B.14 (112 entries, verified against real MPEG-2 streams).
pub const B14_TABLE: &[(u32, usize, usize, i32)] = &[
    (0b11, 2, 0, 1),
    (0b011, 3, 1, 1),
    (0b0100, 4, 0, 2),
    (0b0101, 4, 2, 1),
    (0b00101, 5, 0, 3),
    (0b00111, 5, 3, 1),
    (0b00110, 5, 4, 1),
    (0b000110, 6, 1, 2),
    (0b000111, 6, 5, 1),
    (0b000101, 6, 6, 1),
    (0b000100, 6, 7, 1),
    (0b0000110, 7, 0, 4),
    (0b0000100, 7, 2, 2),
    (0b0000111, 7, 8, 1),
    (0b0000101, 7, 9, 1),
    (0b00100110, 8, 0, 5),
    (0b00100001, 8, 0, 6),
    (0b00100101, 8, 1, 3),
    (0b00100100, 8, 3, 2),
    (0b00100111, 8, 10, 1),
    (0b00100011, 8, 11, 1),
    (0b00100010, 8, 12, 1),
    (0b00100000, 8, 13, 1),
    (0b0000001010, 10, 0, 7),
    (0b0000001100, 10, 1, 4),
    (0b0000001011, 10, 2, 3),
    (0b0000001111, 10, 4, 2),
    (0b0000001001, 10, 5, 2),
    (0b0000001110, 10, 14, 1),
    (0b0000001101, 10, 15, 1),
    (0b0000001000, 10, 16, 1),
    (0b000000011101, 12, 0, 8),
    (0b000000011000, 12, 0, 9),
    (0b000000010011, 12, 0, 10),
    (0b000000010000, 12, 0, 11),
    (0b000000011011, 12, 1, 5),
    (0b000000010100, 12, 2, 4),
    (0b000000011100, 12, 3, 3),
    (0b000000010010, 12, 4, 3),
    (0b000000011110, 12, 6, 2),
    (0b000000010101, 12, 7, 2),
    (0b000000010001, 12, 8, 2),
    (0b000000011111, 12, 17, 1),
    (0b000000011010, 12, 18, 1),
    (0b000000011001, 12, 19, 1),
    (0b000000010111, 12, 20, 1),
    (0b000000010110, 12, 21, 1),
    (0b0000000011010, 13, 0, 12),
    (0b0000000011001, 13, 0, 13),
    (0b0000000011000, 13, 0, 14),
    (0b0000000010111, 13, 0, 15),
    (0b0000000010110, 13, 1, 6),
    (0b0000000010101, 13, 1, 7),
    (0b0000000010100, 13, 2, 5),
    (0b0000000010011, 13, 3, 4),
    (0b0000000010010, 13, 5, 3),
    (0b0000000010001, 13, 9, 2),
    (0b0000000010000, 13, 10, 2),
    (0b0000000011111, 13, 22, 1),
    (0b0000000011110, 13, 23, 1),
    (0b0000000011101, 13, 24, 1),
    (0b0000000011100, 13, 25, 1),
    (0b0000000011011, 13, 26, 1),
    (0b00000000011111, 14, 0, 16),
    (0b00000000011110, 14, 0, 17),
    (0b00000000011101, 14, 0, 18),
    (0b00000000011100, 14, 0, 19),
    (0b00000000011011, 14, 0, 20),
    (0b00000000011010, 14, 0, 21),
    (0b00000000011001, 14, 0, 22),
    (0b00000000011000, 14, 0, 23),
    (0b00000000010111, 14, 0, 24),
    (0b00000000010110, 14, 0, 25),
    (0b00000000010101, 14, 0, 26),
    (0b00000000010100, 14, 0, 27),
    (0b00000000010011, 14, 0, 28),
    (0b00000000010010, 14, 0, 29),
    (0b00000000010001, 14, 0, 30),
    (0b00000000010000, 14, 0, 31),
    (0b000000000011111, 15, 1, 8),
    (0b000000000011110, 15, 1, 9),
    (0b000000000011101, 15, 1, 10),
    (0b000000000011100, 15, 1, 11),
    (0b000000000011011, 15, 1, 12),
    (0b000000000011010, 15, 1, 13),
    (0b000000000011001, 15, 1, 14),
    (0b000000000011000, 15, 0, 32),
    (0b000000000010111, 15, 0, 33),
    (0b000000000010110, 15, 0, 34),
    (0b000000000010101, 15, 0, 35),
    (0b000000000010100, 15, 0, 36),
    (0b000000000010011, 15, 0, 37),
    (0b000000000010010, 15, 0, 38),
    (0b000000000010001, 15, 0, 39),
    (0b000000000010000, 15, 0, 40),
    (0b0000000000011111, 16, 27, 1),
    (0b0000000000011110, 16, 28, 1),
    (0b0000000000011101, 16, 29, 1),
    (0b0000000000011100, 16, 30, 1),
    (0b0000000000011011, 16, 31, 1),
    (0b0000000000011010, 16, 11, 2),
    (0b0000000000011001, 16, 12, 2),
    (0b0000000000011000, 16, 13, 2),
    (0b0000000000010111, 16, 14, 2),
    (0b0000000000010110, 16, 15, 2),
    (0b0000000000010101, 16, 16, 2),
    (0b0000000000010100, 16, 6, 3),
    (0b0000000000010011, 16, 1, 15),
    (0b0000000000010010, 16, 1, 16),
    (0b0000000000010001, 16, 1, 17),
    (0b0000000000010000, 16, 1, 18),
];

/// Complete 111-entry ISO/IEC 13818-2 Table B.15 (`intra_vlc_format == 1`, 2–16 bits, verified bit-exact against ffmpeg).
pub const B15_TABLE: &[(u32, usize, usize, i32)] = &[
    // 2–8-bit codes (36 entries)
    (0b10, 2, 0, 1),
    (0b010, 3, 1, 1),
    (0b110, 3, 0, 2),
    (0b0111, 4, 0, 3),
    (0b00101, 5, 2, 1),
    (0b00110, 5, 1, 2),
    (0b00111, 5, 3, 1),
    (0b11100, 5, 0, 4),
    (0b11101, 5, 0, 5),
    (0b000100, 6, 0, 7),
    (0b000101, 6, 0, 6),
    (0b000110, 6, 4, 1),
    (0b000111, 6, 5, 1),
    (0b0000100, 7, 7, 1),
    (0b0000101, 7, 8, 1),
    (0b0000110, 7, 6, 1),
    (0b0000111, 7, 2, 2),
    (0b1111000, 7, 9, 1),
    (0b1111001, 7, 1, 3),
    (0b1111010, 7, 10, 1),
    (0b1111011, 7, 0, 8),
    (0b1111100, 7, 0, 9),
    (0b00100000, 8, 1, 5),
    (0b00100001, 8, 11, 1),
    (0b00100010, 8, 0, 11),
    (0b00100011, 8, 0, 10),
    (0b00100100, 8, 13, 1),
    (0b00100101, 8, 12, 1),
    (0b00100110, 8, 3, 2),
    (0b00100111, 8, 1, 4),
    (0b11111010, 8, 0, 12),
    (0b11111011, 8, 0, 13),
    (0b11111100, 8, 2, 3),
    (0b11111101, 8, 4, 2),
    (0b11111110, 8, 0, 14),
    (0b11111111, 8, 0, 15),
    // 9–10-bit codes (5 entries)
    (0b000000100, 9, 5, 2),
    (0b000000101, 9, 14, 1),
    (0b000000111, 9, 15, 1),
    (0b0000001100, 10, 2, 4),
    (0b0000001101, 10, 16, 1),
    // 12-bit codes (10 entries)
    (0b000000010001, 12, 8, 2),
    (0b000000010010, 12, 4, 3),
    (0b000000010101, 12, 7, 2),
    (0b000000010110, 12, 21, 1),
    (0b000000010111, 12, 20, 1),
    (0b000000011001, 12, 19, 1),
    (0b000000011010, 12, 18, 1),
    (0b000000011100, 12, 3, 3),
    (0b000000011110, 12, 6, 2),
    (0b000000011111, 12, 17, 1),
    // 13-bit codes (12 entries)
    (0b0000000010000, 13, 10, 2),
    (0b0000000010001, 13, 9, 2),
    (0b0000000010010, 13, 5, 3),
    (0b0000000010011, 13, 3, 4),
    (0b0000000010100, 13, 2, 5),
    (0b0000000010101, 13, 1, 7),
    (0b0000000010110, 13, 1, 6),
    (0b0000000011011, 13, 26, 1),
    (0b0000000011100, 13, 25, 1),
    (0b0000000011101, 13, 24, 1),
    (0b0000000011110, 13, 23, 1),
    (0b0000000011111, 13, 22, 1),
    // 14-bit codes (16 entries)
    (0b00000000011111, 14, 0, 16),
    (0b00000000011110, 14, 0, 17),
    (0b00000000011101, 14, 0, 18),
    (0b00000000011100, 14, 0, 19),
    (0b00000000011011, 14, 0, 20),
    (0b00000000011010, 14, 0, 21),
    (0b00000000011001, 14, 0, 22),
    (0b00000000011000, 14, 0, 23),
    (0b00000000010111, 14, 0, 24),
    (0b00000000010110, 14, 0, 25),
    (0b00000000010101, 14, 0, 26),
    (0b00000000010100, 14, 0, 27),
    (0b00000000010011, 14, 0, 28),
    (0b00000000010010, 14, 0, 29),
    (0b00000000010001, 14, 0, 30),
    (0b00000000010000, 14, 0, 31),
    // 15-bit codes (16 entries)
    (0b000000000011111, 15, 1, 8),
    (0b000000000011110, 15, 1, 9),
    (0b000000000011101, 15, 1, 10),
    (0b000000000011100, 15, 1, 11),
    (0b000000000011011, 15, 1, 12),
    (0b000000000011010, 15, 1, 13),
    (0b000000000011001, 15, 1, 14),
    (0b000000000011000, 15, 0, 32),
    (0b000000000010111, 15, 0, 33),
    (0b000000000010110, 15, 0, 34),
    (0b000000000010101, 15, 0, 35),
    (0b000000000010100, 15, 0, 36),
    (0b000000000010011, 15, 0, 37),
    (0b000000000010010, 15, 0, 38),
    (0b000000000010001, 15, 0, 39),
    (0b000000000010000, 15, 0, 40),
    // 16-bit codes (16 entries)
    (0b0000000000011111, 16, 27, 1),
    (0b0000000000011110, 16, 28, 1),
    (0b0000000000011101, 16, 29, 1),
    (0b0000000000011100, 16, 30, 1),
    (0b0000000000011011, 16, 31, 1),
    (0b0000000000011010, 16, 11, 2),
    (0b0000000000011001, 16, 12, 2),
    (0b0000000000011000, 16, 13, 2),
    (0b0000000000010111, 16, 14, 2),
    (0b0000000000010110, 16, 15, 2),
    (0b0000000000010101, 16, 16, 2),
    (0b0000000000010100, 16, 6, 3),
    (0b0000000000010011, 16, 1, 15),
    (0b0000000000010010, 16, 1, 16),
    (0b0000000000010001, 16, 1, 17),
    (0b0000000000010000, 16, 1, 18),
];

fn decode_escape(br: &mut BitReaderBe<'_>, is_mpeg2: bool) -> AcToken {
    let run = br.read_bits(6) as usize;
    let level = if is_mpeg2 {
        let raw = br.read_bits(12) as i32;
        if raw >= 2048 { raw - 4096 } else { raw }
    } else {
        let raw = br.read_bits(8) as i32;
        if raw == 0 {
            br.read_bits(8) as i32
        } else if raw == 128 {
            br.read_bits(8) as i32 - 256
        } else if raw > 128 {
            raw - 256
        } else {
            raw
        }
    };
    AcToken::Coeff { run, level }
}

/// Decodes a Table B.14 coefficient (`first_non_intra = true` uses `1s` for `(0, ±1)` and forbids EOB).
pub fn decode_ac_b14(
    br: &mut BitReaderBe<'_>,
    is_mpeg2: bool,
    first_non_intra: bool,
) -> Option<AcToken> {
    if first_non_intra {
        if br.peek_bits(1) == 1 {
            br.skip_bits(1);
            let sign = br.read_bit();
            return Some(AcToken::Coeff {
                run: 0,
                level: if sign { -1 } else { 1 },
            });
        }
    } else if br.peek_bits(2) == 0b10 {
        br.skip_bits(2);
        return Some(AcToken::Eob);
    }
    if br.peek_bits(6) == 0b00_0001 {
        br.skip_bits(6);
        return Some(decode_escape(br, is_mpeg2));
    }
    for &(code, len, run, abs_lvl) in B14_TABLE {
        if first_non_intra && len == 2 {
            continue;
        }
        if br.peek_bits(len) == code {
            br.skip_bits(len);
            let sign = br.read_bit();
            let level = if sign { -abs_lvl } else { abs_lvl };
            return Some(AcToken::Coeff { run, level });
        }
    }
    None
}

pub fn decode_ac_b15(br: &mut BitReaderBe<'_>) -> Option<AcToken> {
    if br.peek_bits(4) == 0b0110 {
        br.skip_bits(4);
        return Some(AcToken::Eob);
    }
    if br.peek_bits(6) == 0b00_0001 {
        br.skip_bits(6);
        return Some(decode_escape(br, true));
    }
    for &(code, len, run, abs_lvl) in B15_TABLE {
        if br.peek_bits(len) == code {
            br.skip_bits(len);
            let sign = br.read_bit();
            let level = if sign { -abs_lvl } else { abs_lvl };
            return Some(AcToken::Coeff { run, level });
        }
    }
    None
}

/// Maximum run and level covered by Tables B.14 & B.15 (`run <= 31`, `abs_lvl <= 40`).
const AC_LUT_RUNS: usize = 32;
const AC_LUT_LVLS: usize = 41;
const AC_LUT_SIZE: usize = AC_LUT_RUNS * AC_LUT_LVLS;

/// Packed O(1) lookup entry: `(code, len_without_sign)` where `len == 0` means Escape (24 bits).
static B14_ENCODE_LUT: LazyLock<[(u16, u8); AC_LUT_SIZE]> = LazyLock::new(|| {
    let mut lut = [(0u16, 0u8); AC_LUT_SIZE];
    for &(code, len, run, lvl) in B14_TABLE {
        if run < AC_LUT_RUNS && (lvl as usize) < AC_LUT_LVLS {
            lut[run * AC_LUT_LVLS + (lvl as usize)] = (code as u16, len as u8);
        }
    }
    lut
});

static B15_ENCODE_LUT: LazyLock<[(u16, u8); AC_LUT_SIZE]> = LazyLock::new(|| {
    let mut lut = [(0u16, 0u8); AC_LUT_SIZE];
    for &(code, len, run, lvl) in B15_TABLE {
        if run < AC_LUT_RUNS && (lvl as usize) < AC_LUT_LVLS {
            lut[run * AC_LUT_LVLS + (lvl as usize)] = (code as u16, len as u8);
        }
    }
    lut
});

/// O(1) bit-length lookup tables (including sign bit; `24` = MPEG-2 Escape).
static B14_BITLEN_LUT: LazyLock<[u8; AC_LUT_SIZE]> = LazyLock::new(|| {
    let mut lut = [24u8; AC_LUT_SIZE];
    for &(_, len, run, lvl) in B14_TABLE {
        if run < AC_LUT_RUNS && (lvl as usize) < AC_LUT_LVLS {
            lut[run * AC_LUT_LVLS + (lvl as usize)] = (len + 1) as u8;
        }
    }
    lut
});

static B15_BITLEN_LUT: LazyLock<[u8; AC_LUT_SIZE]> = LazyLock::new(|| {
    let mut lut = [24u8; AC_LUT_SIZE];
    for &(_, len, run, lvl) in B15_TABLE {
        if run < AC_LUT_RUNS && (lvl as usize) < AC_LUT_LVLS {
            lut[run * AC_LUT_LVLS + (lvl as usize)] = (len + 1) as u8;
        }
    }
    lut
});

/// Returns the exact MPEG-2 Table B.14 bit length (including sign bit) in O(1) time.
#[inline]
pub fn ac_bit_len_b14(run: usize, abs_lvl: i32, first_non_intra: bool) -> u32 {
    if first_non_intra && run == 0 && abs_lvl == 1 {
        return 2;
    }
    if run < AC_LUT_RUNS && abs_lvl > 0 && (abs_lvl as usize) < AC_LUT_LVLS {
        u32::from(B14_BITLEN_LUT[run * AC_LUT_LVLS + (abs_lvl as usize)])
    } else {
        24
    }
}

/// Returns the exact MPEG-2 Table B.15 bit length (including sign bit) in O(1) time.
#[inline]
pub fn ac_bit_len_b15(run: usize, abs_lvl: i32) -> u32 {
    if run < AC_LUT_RUNS && abs_lvl > 0 && (abs_lvl as usize) < AC_LUT_LVLS {
        u32::from(B15_BITLEN_LUT[run * AC_LUT_LVLS + (abs_lvl as usize)])
    } else {
        24
    }
}

/// Encodes a Table B.14 run/level pair (MPEG-2 format) in O(1) time.
#[inline]
pub fn encode_ac_b14(bw: &mut BitWriterBe, run: usize, level: i32, first_non_intra: bool) {
    let abs_lvl = level.abs();
    let sign = level < 0;
    if first_non_intra && run == 0 && abs_lvl == 1 {
        bw.write_bits(1, 1);
        bw.write_bit(sign);
        return;
    }
    if run < AC_LUT_RUNS && abs_lvl > 0 && (abs_lvl as usize) < AC_LUT_LVLS {
        let (code, len) = B14_ENCODE_LUT[run * AC_LUT_LVLS + (abs_lvl as usize)];
        if len != 0 {
            bw.write_bits(u32::from(code), usize::from(len));
            bw.write_bit(sign);
            return;
        }
    }
    // MPEG-2 Escape: `000001` + 6-bit run + 12-bit signed two's complement level
    bw.write_bits(0b00_0001, 6);
    bw.write_bits((run & 0x3F) as u32, 6);
    let clamped = level.clamp(-2047, 2047);
    bw.write_bits((clamped as u32) & 0x0FFF, 12);
}

pub fn encode_eob_b14(bw: &mut BitWriterBe) {
    bw.write_bits(0b10, 2);
}

/// Encodes a Table B.15 intra AC run/level pair (`intra_vlc_format = 1`, MPEG-2) in O(1) time.
#[inline]
pub fn encode_ac_b15(bw: &mut BitWriterBe, run: usize, level: i32) {
    let abs_lvl = level.abs();
    let sign = level < 0;
    if run < AC_LUT_RUNS && abs_lvl > 0 && (abs_lvl as usize) < AC_LUT_LVLS {
        let (code, len) = B15_ENCODE_LUT[run * AC_LUT_LVLS + (abs_lvl as usize)];
        if len != 0 {
            bw.write_bits(u32::from(code), usize::from(len));
            bw.write_bit(sign);
            return;
        }
    }
    // MPEG-2 Escape (`000001` + 6-bit run + 12-bit signed two's complement level) — identical in B.14 & B.15
    bw.write_bits(0b00_0001, 6);
    bw.write_bits((run & 0x3F) as u32, 6);
    let clamped = level.clamp(-2047, 2047);
    bw.write_bits((clamped as u32) & 0x0FFF, 12);
}

pub fn encode_eob_b15(bw: &mut BitWriterBe) {
    bw.write_bits(0b0110, 4);
}
