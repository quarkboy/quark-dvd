//! MPEG-2 / MPEG-1 elementary video stream parser and DVD-Video compliance validator.

use quark_spec::types::{
    AspectRatio, PictureSize, VideoAttributes, VideoCodingMode, VideoStandard,
};

use crate::{ComplianceIssue, EsError, EsResult, IssueSeverity};

/// Maximum DVD-Video elementary video bitrate (9.80 Mbps = 24,500 * 400 bps).
pub const MAX_DVD_VIDEO_BITRATE_BPS: u32 = 9_800_000;

/// Maximum DVD-Video VBV buffer size in 16,384-bit units (`112 * 16384 bits = 224 KiB`).
pub const MAX_DVD_VBV_BUFFER_UNITS: u16 = 112;

/// Picture coding type (`I`, `P`, `B`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureType {
    I = 1,
    P = 2,
    B = 3,
}

/// Metadata for a single coded picture inside a GOP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PictureInfo {
    /// Byte offset of the `0x00000100` picture start code in the elementary stream.
    pub offset: usize,
    /// Byte length up to the next picture/GOP/sequence header.
    pub byte_len: usize,
    pub coding_type: PictureType,
    pub temporal_reference: u16,
    pub repeat_first_field: bool,
    pub top_field_first: bool,
    /// Display duration in 90 kHz ticks (2 fields or 3 fields when RFF pulldown is active).
    pub duration_ticks: u32,
}

/// Metadata for a single Group of Pictures (GOP).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GopInfo {
    /// Byte offset of the GOP start (including preceding Sequence Header if present).
    pub start_offset: usize,
    /// Exclusive byte offset of the end of this GOP.
    pub end_offset: usize,
    /// Whether this GOP is preceded by an MPEG Sequence Header (`0x000001B3`).
    pub has_sequence_header: bool,
    pub closed_gop: bool,
    pub broken_link: bool,
    pub pictures: Vec<PictureInfo>,
    /// Total display duration of this GOP in 90 kHz ticks.
    pub duration_ticks: u32,
}

/// Parsed summary and GOP index of an MPEG-1/MPEG-2 elementary video stream.
#[derive(Debug, Clone)]
pub struct Mpeg2VideoInfo {
    pub is_mpeg2: bool,
    pub width: u16,
    pub height: u16,
    pub aspect_ratio: AspectRatio,
    pub frame_rate_code: u8,
    pub standard: VideoStandard,
    pub bitrate_bps: u32,
    pub vbv_buffer_units: u16,
    pub gops: Vec<GopInfo>,
    pub total_frames: usize,
    pub total_duration_ticks: u64,
    pub line21_cc_field1: bool,
    pub line21_cc_field2: bool,
    pub issues: Vec<ComplianceIssue>,
}

impl Mpeg2VideoInfo {
    /// Converts parsed stream parameters into DVD-Video `VideoAttributes`.
    pub fn to_video_attributes(&self) -> VideoAttributes {
        let picture_size = match (self.width, self.height) {
            (704, _) => PictureSize::Cropped704,
            (352, 480 | 576) => PictureSize::HalfD1,
            (352, 240 | 288) => PictureSize::Sif352,
            _ => PictureSize::Full720,
        };
        VideoAttributes {
            coding_mode: if self.is_mpeg2 {
                VideoCodingMode::Mpeg2
            } else {
                VideoCodingMode::Mpeg1
            },
            standard: self.standard,
            aspect_ratio: self.aspect_ratio,
            permit_pan_scan: false,
            permit_letterbox: self.aspect_ratio == AspectRatio::Ratio16x9,
            line21_cc_field1: self.line21_cc_field1,
            line21_cc_field2: self.line21_cc_field2,
            cbr: false,
            picture_size,
            letterboxed: false,
            film_mode: self.frame_rate_code == 1,
        }
    }

    pub fn is_dvd_compliant(&self) -> bool {
        !self
            .issues
            .iter()
            .any(|i| i.severity == IssueSeverity::Error)
    }
}

/// Parses an MPEG-1/MPEG-2 elementary video stream (`.m2v` / `.m1v`) and checks DVD-Video compliance.
pub fn analyze_mpeg2_video(data: &[u8]) -> EsResult<Mpeg2VideoInfo> {
    let start_codes = scan_start_codes(data);
    if start_codes.is_empty() {
        return Err(EsError::InvalidStream {
            kind: "MPEG-2 Video",
            message: "no MPEG start codes (0x000001xx) found".to_string(),
        });
    }

    let mut is_mpeg2 = false;
    let mut width = 0u16;
    let mut height = 0u16;
    let mut aspect_ratio = AspectRatio::Reserved(0);
    let mut frame_rate_code = 0u8;
    let mut bitrate_bps = 0u32;
    let mut vbv_buffer_units = 0u16;
    let mut seq_found = false;

    let mut gops: Vec<GopInfo> = Vec::new();
    let mut fractional_ticks = 0;
    let mut pending_seq_offset: Option<usize> = None;
    let mut current_gop: Option<GopInfo> = None;

    for (idx, &(pos, code)) in start_codes.iter().enumerate() {
        let next_pos = start_codes.get(idx + 1).map_or(data.len(), |&(p, _)| p);
        let payload = &data[pos + 4..next_pos];

        match code {
            // Sequence Header (0xB3)
            0xB3 => {
                if payload.len() >= 8 {
                    let w = (u16::from(payload[0]) << 4) | u16::from(payload[1] >> 4);
                    let h = (u16::from(payload[1] & 0x0F) << 8) | u16::from(payload[2]);
                    let ar_code = payload[3] >> 4;
                    let fr_code = payload[3] & 0x0F;
                    let br_raw = (u32::from(payload[4]) << 10)
                        | (u32::from(payload[5]) << 2)
                        | u32::from(payload[6] >> 6);
                    let vbv_raw =
                        (u16::from(payload[6] & 0x1F) << 5) | u16::from((payload[7] >> 3) & 0x1F);

                    if !seq_found {
                        width = w;
                        height = h;
                        aspect_ratio = match ar_code {
                            2 => AspectRatio::Ratio4x3,
                            3 => AspectRatio::Ratio16x9,
                            other => AspectRatio::Reserved(other),
                        };
                        frame_rate_code = fr_code;
                        bitrate_bps = if br_raw == 0x3_FFFF {
                            MAX_DVD_VIDEO_BITRATE_BPS
                        } else {
                            br_raw.saturating_mul(400)
                        };
                        vbv_buffer_units = vbv_raw;
                        seq_found = true;
                    }
                    // Close previous GOP before a new sequence header
                    if let Some(mut g) = current_gop.take() {
                        g.end_offset = pos;
                        finalize_gop(&mut g, frame_rate_code, &mut fractional_ticks);
                        gops.push(g);
                    }
                    pending_seq_offset = Some(pos);
                }
            }
            // Extension Start Code (0xB5)
            0xB5 => {
                if !payload.is_empty() {
                    let ext_id = payload[0] >> 4;
                    if ext_id == 1 {
                        is_mpeg2 = true;
                    } else if ext_id == 8
                        && payload.len() >= 4
                        && let Some(gop) = current_gop.as_mut()
                        && let Some(pic) = gop.pictures.last_mut()
                    {
                        let tff = (payload[3] & 0x80) != 0;
                        let rff = (payload[3] & 0x02) != 0;
                        pic.top_field_first = tff;
                        pic.repeat_first_field = rff;
                    }
                }
            }
            // GOP Header (0xB8)
            0xB8 => {
                if let Some(mut g) = current_gop.take() {
                    g.end_offset = pos;
                    finalize_gop(&mut g, frame_rate_code, &mut fractional_ticks);
                    gops.push(g);
                }
                let (closed_gop, broken_link) = if payload.len() >= 4 {
                    ((payload[3] & 0x40) != 0, (payload[3] & 0x20) != 0)
                } else {
                    (false, false)
                };
                let (start_offset, has_sequence_header) = match pending_seq_offset.take() {
                    Some(seq_pos) => (seq_pos, true),
                    None => (pos, false),
                };
                current_gop = Some(GopInfo {
                    start_offset,
                    end_offset: data.len(),
                    has_sequence_header,
                    closed_gop,
                    broken_link,
                    pictures: Vec::new(),
                    duration_ticks: 0,
                });
            }
            // Picture Header (0x00)
            0x00 if payload.len() >= 2 => {
                let temporal_reference =
                    (u16::from(payload[0]) << 2) | u16::from((payload[1] >> 6) & 0x03);
                let ptype_bits = (payload[1] >> 3) & 0x07;
                let coding_type = match ptype_bits {
                    1 => PictureType::I,
                    2 => PictureType::P,
                    3 => PictureType::B,
                    _ => continue,
                };
                // If a stream has no explicit GOP header (e.g. single still I-frame), synthesize a GOP
                if current_gop.is_none() {
                    let (start_offset, has_sequence_header) = match pending_seq_offset.take() {
                        Some(seq_pos) => (seq_pos, true),
                        None => (pos, false),
                    };
                    current_gop = Some(GopInfo {
                        start_offset,
                        end_offset: data.len(),
                        has_sequence_header,
                        closed_gop: true,
                        broken_link: false,
                        pictures: Vec::new(),
                        duration_ticks: 0,
                    });
                }
                if let Some(gop) = current_gop.as_mut() {
                    if let Some(prev) = gop.pictures.last_mut() {
                        prev.byte_len = pos.saturating_sub(prev.offset);
                    }
                    gop.pictures.push(PictureInfo {
                        offset: pos,
                        byte_len: next_pos.saturating_sub(pos),
                        coding_type,
                        temporal_reference,
                        repeat_first_field: false,
                        top_field_first: true,
                        duration_ticks: 0,
                    });
                }
            }
            _ => {}
        }
    }

    if let Some(mut g) = current_gop.take() {
        g.end_offset = data.len();
        finalize_gop(&mut g, frame_rate_code, &mut fractional_ticks);
        gops.push(g);
    }

    if !seq_found {
        return Err(EsError::InvalidStream {
            kind: "MPEG-2 Video",
            message: "no MPEG Sequence Header (0x000001B3) found".to_string(),
        });
    }

    let standard = if matches!(height, 576 | 288) || frame_rate_code == 3 {
        VideoStandard::Pal
    } else {
        VideoStandard::Ntsc
    };

    let mut issues = Vec::new();
    validate_mpeg2_compliance(
        width,
        height,
        aspect_ratio,
        frame_rate_code,
        standard,
        bitrate_bps,
        vbv_buffer_units,
        &gops,
        &mut issues,
    );

    let total_frames = gops.iter().map(|g| g.pictures.len()).sum();
    let total_duration_ticks = gops.iter().map(|g| u64::from(g.duration_ticks)).sum();

    let (line21_cc_field1, line21_cc_field2) = crate::cc::detect_mpeg2_line21_cc(data);

    Ok(Mpeg2VideoInfo {
        is_mpeg2,
        width,
        height,
        aspect_ratio,
        frame_rate_code,
        standard,
        bitrate_bps,
        vbv_buffer_units,
        gops,
        total_frames,
        total_duration_ticks,
        line21_cc_field1,
        line21_cc_field2,
        issues,
    })
}

fn finalize_gop(gop: &mut GopInfo, frame_rate_code: u8, fractional_ticks: &mut u32) {
    for picture in &mut gop.pictures {
        let eighths =
            *fractional_ticks + picture_tick_eighths(frame_rate_code, picture.repeat_first_field);
        picture.duration_ticks = eighths / 8;
        *fractional_ticks = eighths % 8;
    }
    if let Some(last) = gop.pictures.last_mut() {
        last.byte_len = gop.end_offset.saturating_sub(last.offset);
    }
    gop.duration_ticks = gop.pictures.iter().map(|p| p.duration_ticks).sum();
}

/// Returns frame display duration in 90 kHz ticks.
pub fn frame_duration_ticks(frame_rate_code: u8, repeat_first_field: bool) -> u32 {
    (picture_tick_eighths(frame_rate_code, repeat_first_field) + 3) / 8
}

// An eighth of a 90 kHz tick represents both NTSC film frames and repeated
// fields exactly. Carry the remainder across pictures, including GOP boundaries.
fn picture_tick_eighths(frame_rate_code: u8, repeat_first_field: bool) -> u32 {
    field_duration_eighths(frame_rate_code).unwrap_or(12_012)
        * if repeat_first_field { 3 } else { 2 }
}

/// Display duration of one MPEG field in eighths of a 90 kHz tick.
pub fn field_duration_eighths(frame_rate_code: u8) -> Option<u32> {
    Some(match frame_rate_code {
        1 => 15_015,
        2 => 15_000,
        3 => 14_400,
        4 => 12_012,
        5 => 12_000,
        6 => 7_200,
        7 => 6_006,
        8 => 6_000,
        _ => return None,
    })
}

#[allow(clippy::too_many_arguments)]
fn validate_mpeg2_compliance(
    width: u16,
    height: u16,
    aspect_ratio: AspectRatio,
    frame_rate_code: u8,
    standard: VideoStandard,
    bitrate_bps: u32,
    vbv_buffer_units: u16,
    gops: &[GopInfo],
    issues: &mut Vec<ComplianceIssue>,
) {
    let valid_res = match standard {
        VideoStandard::Ntsc => matches!((width, height), (720 | 704 | 352, 480) | (352, 240)),
        VideoStandard::Pal => matches!((width, height), (720 | 704 | 352, 576) | (352, 288)),
    };
    if !valid_res {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-VID-001",
            message: format!("resolution {width}x{height} is not legal for {standard:?} DVD-Video"),
        });
    }
    if !matches!(aspect_ratio, AspectRatio::Ratio4x3 | AspectRatio::Ratio16x9) {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-VID-002",
            message: format!(
                "aspect ratio {aspect_ratio:?} is not legal for DVD-Video (must be 4:3 or 16:9)"
            ),
        });
    }
    let valid_fps = match standard {
        VideoStandard::Ntsc => matches!(frame_rate_code, 1 | 4),
        VideoStandard::Pal => frame_rate_code == 3,
    };
    if !valid_fps {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-VID-003",
            message: format!(
                "frame rate code {frame_rate_code} is not legal for {standard:?} DVD-Video"
            ),
        });
    }
    if bitrate_bps > MAX_DVD_VIDEO_BITRATE_BPS {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-VID-004",
            message: format!(
                "max video bitrate {bitrate_bps} bps exceeds DVD-Video 9.80 Mbps limit"
            ),
        });
    }
    if vbv_buffer_units > MAX_DVD_VBV_BUFFER_UNITS {
        issues.push(ComplianceIssue {
            severity: IssueSeverity::Error,
            code: "ES-VID-005",
            message: format!(
                "VBV buffer size {vbv_buffer_units} units exceeds DVD-Video max {MAX_DVD_VBV_BUFFER_UNITS} (224 KiB)"
            ),
        });
    }

    let max_fields: usize = match standard {
        VideoStandard::Ntsc => 36, // 18 frames max
        VideoStandard::Pal => 30,  // 15 frames max
    };
    for (idx, gop) in gops.iter().enumerate() {
        let fields: usize = gop
            .pictures
            .iter()
            .map(|p| if p.repeat_first_field { 3 } else { 2 })
            .sum();
        if fields > max_fields {
            issues.push(ComplianceIssue {
                severity: IssueSeverity::Error,
                code: "ES-VID-006",
                message: format!(
                    "GOP {idx} has {fields} display fields (max {max_fields} for {standard:?})"
                ),
            });
        }
        if idx == 0 && !gop.has_sequence_header {
            issues.push(ComplianceIssue {
                severity: IssueSeverity::Error,
                code: "ES-VID-007",
                message: "first GOP is missing an MPEG Sequence Header (0x000001B3)".to_string(),
            });
        }
    }
}

fn scan_start_codes(data: &[u8]) -> Vec<(usize, u8)> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 3 < data.len() {
        if data[i] == 0x00 && data[i + 1] == 0x00 && data[i + 2] == 0x01 {
            out.push((i, data[i + 3]));
            i += 4;
        } else {
            i += 1;
        }
    }
    out
}

/// Generates a tiny, 100% spec-compliant synthetic MPEG-2 elementary video stream for testing.
pub fn build_synthetic_mpeg2_stream(
    standard: VideoStandard,
    gop_count: usize,
    frames_per_gop: usize,
) -> Vec<u8> {
    let (w, h, fr_code) = match standard {
        VideoStandard::Ntsc => (720u16, 480u16, 4u8), // 29.97 fps
        VideoStandard::Pal => (720u16, 576u16, 3u8),  // 25.00 fps
    };
    let bitrate_units = 15_000u32; // 6.0 Mbps
    let vbv = 112u16; // 224 KiB

    let mut out = Vec::new();
    for _g in 0..gop_count {
        // Sequence Header (0x000001B3)
        out.extend_from_slice(&[0x00, 0x00, 0x01, 0xB3]);
        out.push((w >> 4) as u8);
        out.push((((w & 0x0F) as u8) << 4) | ((h >> 8) as u8 & 0x0F));
        out.push((h & 0xFF) as u8);
        out.push((3 << 4) | (fr_code & 0x0F)); // 16:9 + frame rate
        out.push((bitrate_units >> 10) as u8);
        out.push((bitrate_units >> 2) as u8);
        out.push((((bitrate_units & 0x03) as u8) << 6) | 0x20 | ((vbv >> 5) as u8 & 0x1F));
        out.push(((vbv & 0x1F) as u8) << 3);

        // Sequence Extension (0x000001B5, ext_id = 1 -> MPEG-2 Main Profile @ Main Level)
        out.extend_from_slice(&[0x00, 0x00, 0x01, 0xB5, 0x14, 0x82, 0x00, 0x01, 0x00, 0x00]);

        // GOP Header (0x000001B8, closed_gop = 1)
        out.extend_from_slice(&[0x00, 0x00, 0x01, 0xB8, 0x00, 0x08, 0x00, 0x40]);

        for f in 0..frames_per_gop {
            let ptype = if f == 0 { 1u8 } else { 2u8 }; // I then P frames
            let tref = f as u16;
            // Picture Header (0x00000100)
            out.extend_from_slice(&[
                0x00,
                0x00,
                0x01,
                0x00,
                (tref >> 2) as u8,
                (((tref & 0x03) as u8) << 6) | (ptype << 3),
                0xFF,
                0xF8,
            ]);
            // Picture Coding Extension (0x000001B5, ext_id = 8)
            out.extend_from_slice(&[0x00, 0x00, 0x01, 0xB5, 0x8F, 0xFF, 0xF3, 0x80, 0x00]);
            // Minimal slice payload (0x00000101 + dummy coded macroblock bytes)
            out.extend_from_slice(&[0x00, 0x00, 0x01, 0x01, 0x10, 0x20, 0x30, 0x40]);
        }
    }
    // Sequence End Code (0x000001B7)
    out.extend_from_slice(&[0x00, 0x00, 0x01, 0xB7]);
    out
}
