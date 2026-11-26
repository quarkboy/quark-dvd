//! DVD-Video Line-21 Closed Captions (EIA-608 / CEA-608) parser, detector, injector, and extractor.
//!
//! DVD-Video carries Line-21 Closed Captions inside MPEG-2 GOP-level `user_data` packets
//! (`0x000001B2`) starting with the 4-byte signature `43 43 01 F8` (`"CC\x01\xF8"`), followed by
//! an attribute byte and 6-byte `(0xFF, f1_b0, f1_b1, 0xFE, f2_b0, f2_b1)` field-pair records
//! for each displayed frame in the GOP.
//!
//! Supports standard `.scc` (V1.0) plain-text hex caption files (both SMPTE 29.97 drop-frame `;`
//! and non-drop-frame `:` timecodes) with lossless, zero-re-encode MPEG-2 `.m2v` injection and
//! extraction.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::mpeg2::analyze_mpeg2_video;
use crate::{EsError, EsResult};

/// DVD-Video Line-21 Closed Caption `user_data` signature (`"CC\x01\xF8"`).
pub const DVD_CC_MAGIC: [u8; 4] = [0x43, 0x43, 0x01, 0xF8];

/// EIA-608 odd-parity idle/null caption byte pair.
pub const CC_NULL_PAIR: [u8; 2] = [0x80, 0x80];

/// Parsed EIA-608 / CEA-608 Line-21 Closed Caption track indexed by 29.97 fps display frame.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClosedCaptionTrack {
    /// Field 1 (CC1 / CC2) byte pairs keyed by 0-based display frame index.
    pub field1: BTreeMap<usize, [u8; 2]>,
    /// Optional Field 2 (CC3 / CC4 / XDS) byte pairs keyed by 0-based display frame index.
    pub field2: BTreeMap<usize, [u8; 2]>,
}

impl ClosedCaptionTrack {
    pub fn is_empty(&self) -> bool {
        self.field1.is_empty() && self.field2.is_empty()
    }
}

/// Parses a standard `.scc` (V1.0) plain-text EIA-608 Closed Caption file into frame-indexed pairs.
///
/// Supports both SMPTE 29.97 drop-frame (`HH:MM:SS;FF`) and non-drop-frame (`HH:MM:SS:FF`)
/// timecodes. Each 4-hex-digit token advances by one display frame from the line's start timecode.
pub fn parse_scc(text: &str) -> EsResult<ClosedCaptionTrack> {
    let mut track = ClosedCaptionTrack::default();
    let mut saw_caption_line = false;

    for (line_no, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("Scenarist_SCC") || line.starts_with("//") {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(tc_str) = parts.next() else {
            continue;
        };
        let start_frame =
            parse_smpte_timecode_2997(tc_str).ok_or_else(|| EsError::InvalidStream {
                kind: "SCC Closed Captions",
                message: format!("line {}: invalid SMPTE timecode `{tc_str}`", line_no + 1),
            })?;

        for (off, hex_tok) in parts.enumerate() {
            if hex_tok.len() != 4 || !hex_tok.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(EsError::InvalidStream {
                    kind: "SCC Closed Captions",
                    message: format!(
                        "line {}: expected 4-digit ASCII hex pair, got `{hex_tok}`",
                        line_no + 1
                    ),
                });
            }
            let b0 =
                u8::from_str_radix(&hex_tok[0..2], 16).map_err(|_| EsError::InvalidStream {
                    kind: "SCC Closed Captions",
                    message: format!("line {}: invalid hex `{hex_tok}`", line_no + 1),
                })?;
            let b1 =
                u8::from_str_radix(&hex_tok[2..4], 16).map_err(|_| EsError::InvalidStream {
                    kind: "SCC Closed Captions",
                    message: format!("line {}: invalid hex `{hex_tok}`", line_no + 1),
                })?;
            track.field1.insert(start_frame + off, [b0, b1]);
            saw_caption_line = true;
        }
    }

    if !saw_caption_line {
        return Err(EsError::InvalidStream {
            kind: "SCC Closed Captions",
            message: "no caption timecode lines found in .scc input".to_string(),
        });
    }
    Ok(track)
}

/// Converts a SMPTE `HH:MM:SS;FF` (29.97 drop-frame) or `HH:MM:SS:FF` (30 non-drop) timecode
/// into a 0-based display frame index.
pub fn parse_smpte_timecode_2997(tc: &str) -> Option<usize> {
    let drop_frame = tc.contains(';');
    let fields: Vec<&str> = tc.split([':', ';']).collect();
    if fields.len() != 4 {
        return None;
    }
    let hh: usize = fields[0].parse().ok()?;
    let mm: usize = fields[1].parse().ok()?;
    let ss: usize = fields[2].parse().ok()?;
    let ff: usize = fields[3].parse().ok()?;
    if mm >= 60 || ss >= 60 || ff >= 30 {
        return None;
    }
    if hh >= 24
        || (drop_frame
            && (fields[3].len() + 1 != tc.len() - tc.find(';')?
                || (!mm.is_multiple_of(10) && ss == 0 && ff < 2)))
    {
        return None;
    }
    let total_minutes = hh * 60 + mm;
    let raw = (total_minutes * 60 + ss) * 30 + ff;
    if drop_frame {
        // SMPTE 29.97 drop-frame skips frames 0 & 1 at the start of every minute except every 10th
        let dropped = 2 * (total_minutes - total_minutes / 10);
        Some(raw.saturating_sub(dropped))
    } else {
        Some(raw)
    }
}

/// Formats a 0-based 29.97 display frame index as SMPTE drop-frame `HH:MM:SS;FF`.
pub fn format_smpte_drop_frame_2997(frame: usize) -> String {
    // 17,982 frames per 10 minutes; 1,798 frames per non-tenth minute
    let d = frame / 17_982;
    let m = frame % 17_982;
    let adj = if m < 2 {
        frame + 18 * d
    } else {
        frame + 18 * d + 2 * ((m - 2) / 1_798)
    };
    let ff = adj % 30;
    let total_secs = adj / 30;
    let ss = total_secs % 60;
    let total_mins = total_secs / 60;
    let mm = total_mins % 60;
    let hh = total_mins / 60;
    format!("{hh:02}:{mm:02}:{ss:02};{ff:02}")
}

/// Builds a complete MPEG-2 GOP `user_data` (`0x000001B2`) packet containing DVD-Video Line-21
/// Closed Caption records for one GOP (up to 31 display frames per packet).
pub fn build_dvd_cc_user_data(f1_pairs: &[[u8; 2]], f2_pairs: Option<&[[u8; 2]]>) -> Vec<u8> {
    let count = f1_pairs.len().min(31);
    let mut out = Vec::with_capacity(9 + count * 6);
    out.extend_from_slice(&[0x00, 0x00, 0x01, 0xB2]);
    out.extend_from_slice(&DVD_CC_MAGIC);
    // Attribute byte: bit 7 = 1 (Field 1 first), bits 5..1 = count, bit 0 = 0 (no extra odd field)
    let attr = 0x80 | (((count as u8) & 0x1F) << 1);
    out.push(attr);
    for (i, &f1) in f1_pairs.iter().take(count).enumerate() {
        let f2 = f2_pairs
            .and_then(|s| s.get(i).copied())
            .unwrap_or(CC_NULL_PAIR);
        out.push(0xFF);
        out.push(f1[0]);
        out.push(f1[1]);
        out.push(0xFE);
        out.push(f2[0]);
        out.push(f2[1]);
    }
    out
}

/// Scans an MPEG-2 elementary stream (`.m2v`) for DVD-Video Line-21 Closed Caption `user_data`
/// packets (`0x000001B2` + `43 43 01 F8`) and returns `(has_field1, has_field2)`.
pub fn detect_mpeg2_line21_cc(m2v: &[u8]) -> (bool, bool) {
    let mut has_f1 = false;
    let mut has_f2 = false;
    let mut i = 0usize;
    while i + 9 <= m2v.len() {
        if m2v[i] == 0x00 && m2v[i + 1] == 0x00 && m2v[i + 2] == 0x01 && m2v[i + 3] == 0xB2 {
            let start = i + 4;
            let mut end = start;
            while end + 3 <= m2v.len() {
                if m2v[end] == 0x00 && m2v[end + 1] == 0x00 && m2v[end + 2] == 0x01 {
                    break;
                }
                end += 1;
            }
            if end == m2v.len().saturating_sub(2) {
                end = m2v.len();
            }
            let payload = &m2v[start..end];
            if payload.len() >= 5 && payload[..4] == DVD_CC_MAGIC {
                let mut p = 5usize;
                while p + 3 <= payload.len() {
                    let marker = payload[p];
                    let b0 = payload[p + 1];
                    let b1 = payload[p + 2];
                    let non_null = (b0 & 0x7F) != 0 || (b1 & 0x7F) != 0;
                    if marker == 0xFF && non_null {
                        has_f1 = true;
                    } else if marker == 0xFE && non_null {
                        has_f2 = true;
                    }
                    p += 3;
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }
    (has_f1, has_f2)
}

/// Losslessly injects a `ClosedCaptionTrack` into an existing MPEG-2 `.m2v` elementary stream
/// at every GOP header (`0x000001B8`), respecting 3:2 pulldown display frame counts and replacing
/// any pre-existing DVD Line-21 CC `user_data` packets.
pub fn inject_cc_into_mpeg2(m2v: &[u8], track: &ClosedCaptionTrack) -> EsResult<Vec<u8>> {
    let info = analyze_mpeg2_video(m2v)?;
    if info.gops.is_empty() {
        return Err(EsError::InvalidStream {
            kind: "MPEG-2 Video",
            message: "cannot inject closed captions: no GOPs found in stream".to_string(),
        });
    }

    let mut out = Vec::with_capacity(m2v.len() + info.gops.len() * 128);
    let mut cursor = 0usize;
    let mut display_frame = 0usize;
    let mut rff_carry = 0usize;

    for gop in &info.gops {
        // Compute displayed 29.97 frame count for this GOP (2 coded fields per frame + 1 per RFF)
        let rff_count = gop.pictures.iter().filter(|p| p.repeat_first_field).count();
        let total_fields = gop.pictures.len() * 2 + rff_count + rff_carry;
        let gop_display_frames = (total_fields / 2).max(1);
        rff_carry = total_fields & 1;

        // Locate the GOP header `00 00 01 B8` inside this GOP span
        let gop_slice = &m2v[gop.start_offset..gop.end_offset];
        let gop_hdr_rel = gop_slice
            .windows(4)
            .position(|w| w == [0x00, 0x00, 0x01, 0xB8]);

        let Some(rel) = gop_hdr_rel else {
            // No explicit GOP header (e.g. still frame): copy verbatim
            out.extend_from_slice(&m2v[cursor..gop.end_offset]);
            cursor = gop.end_offset;
            display_frame += gop_display_frames;
            continue;
        };

        let insert_pos = gop.start_offset + rel + 8; // 4-byte start code + 4-byte GOP header body
        if insert_pos > gop.end_offset {
            out.extend_from_slice(&m2v[cursor..gop.end_offset]);
            cursor = gop.end_offset;
            display_frame += gop_display_frames;
            continue;
        }

        // Copy everything up to the end of the 8-byte GOP header
        out.extend_from_slice(&m2v[cursor..insert_pos]);

        // Build DVD Line-21 CC user_data for this GOP's displayed frames
        let mut f1 = Vec::with_capacity(gop_display_frames);
        let mut f2 = Vec::with_capacity(gop_display_frames);
        for off in 0..gop_display_frames {
            let fidx = display_frame + off;
            f1.push(track.field1.get(&fidx).copied().unwrap_or(CC_NULL_PAIR));
            f2.push(track.field2.get(&fidx).copied().unwrap_or(CC_NULL_PAIR));
        }
        let cc_packet = build_dvd_cc_user_data(&f1, Some(&f2));
        out.extend_from_slice(&cc_packet);

        // Skip any existing DVD CC user_data packet immediately following the GOP header
        let mut rest_start = insert_pos;
        if rest_start + 8 <= gop.end_offset
            && m2v[rest_start..rest_start + 4] == [0x00, 0x00, 0x01, 0xB2]
            && m2v[rest_start + 4..rest_start + 8] == DVD_CC_MAGIC
        {
            let mut end = rest_start + 8;
            while end + 3 <= gop.end_offset {
                if m2v[end] == 0x00 && m2v[end + 1] == 0x00 && m2v[end + 2] == 0x01 {
                    break;
                }
                end += 1;
            }
            rest_start = end;
        }

        out.extend_from_slice(&m2v[rest_start..gop.end_offset]);
        cursor = gop.end_offset;
        display_frame += gop_display_frames;
    }

    if cursor < m2v.len() {
        out.extend_from_slice(&m2v[cursor..]);
    }
    Ok(out)
}

/// Extracts DVD-Video Line-21 Field 1 Closed Captions from an `.m2v` elementary stream into
/// standard `.scc` (V1.0) plain-text format.
pub fn extract_scc_from_mpeg2(m2v: &[u8]) -> String {
    let mut track = ClosedCaptionTrack::default();
    let mut frame_idx = 0usize;
    let mut i = 0usize;

    while i + 9 <= m2v.len() {
        if m2v[i] == 0x00 && m2v[i + 1] == 0x00 && m2v[i + 2] == 0x01 && m2v[i + 3] == 0xB2 {
            let start = i + 4;
            let mut end = start;
            while end + 3 <= m2v.len() {
                if m2v[end] == 0x00 && m2v[end + 1] == 0x00 && m2v[end + 2] == 0x01 {
                    break;
                }
                end += 1;
            }
            if end == m2v.len().saturating_sub(2) {
                end = m2v.len();
            }
            let payload = &m2v[start..end];
            if payload.len() >= 5 && payload[..4] == DVD_CC_MAGIC {
                let mut p = 5usize;
                while p + 3 <= payload.len() {
                    let marker = payload[p];
                    let b0 = payload[p + 1];
                    let b1 = payload[p + 2];
                    if marker == 0xFF {
                        let non_null = (b0 & 0x7F) != 0 || (b1 & 0x7F) != 0;
                        if non_null {
                            track.field1.insert(frame_idx, [b0, b1]);
                        }
                        frame_idx += 1;
                    }
                    p += 3;
                }
            }
            i = end;
        } else {
            i += 1;
        }
    }

    // Group contiguous Field 1 frame runs into standard `.scc` lines
    let mut out = String::from("Scenarist_SCC V1.0\n\n");
    let mut iter = track.field1.iter().peekable();
    while let Some((&start_f, &first_pair)) = iter.next() {
        let tc = format_smpte_drop_frame_2997(start_f);
        let _ = write!(out, "{tc}\t{:02x}{:02x}", first_pair[0], first_pair[1]);
        let mut expected_next = start_f + 1;
        while let Some(&(&nf, &npair)) = iter.peek() {
            if nf == expected_next {
                let _ = write!(out, " {:02x}{:02x}", npair[0], npair[1]);
                expected_next += 1;
                iter.next();
            } else {
                break;
            }
        }
        out.push_str("\n\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mpeg2::build_synthetic_mpeg2_stream;
    use quark_spec::types::VideoStandard;

    #[test]
    fn smpte_drop_frame_timecode_roundtrips() {
        assert_eq!(parse_smpte_timecode_2997("00:00:00;00"), Some(0));
        assert_eq!(parse_smpte_timecode_2997("00:01:00;02"), Some(1800));
        assert_eq!(format_smpte_drop_frame_2997(1800), "00:01:00;02");
        assert_eq!(parse_smpte_timecode_2997("00:10:00;00"), Some(17_982));
        assert_eq!(format_smpte_drop_frame_2997(17_982), "00:10:00;00");
    }

    #[test]
    fn scc_inject_detect_and_extract_roundtrip() {
        let scc = "\
Scenarist_SCC V1.0

00:00:00;02\t9420 94ae 9470 c8e5 ecec ef80 942f

00:00:01;00\t942c 942f
";
        let track = parse_scc(scc).unwrap();
        assert_eq!(track.field1.len(), 9);

        let raw_m2v = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 4, 15);
        assert_eq!(detect_mpeg2_line21_cc(&raw_m2v), (false, false));

        let with_cc = inject_cc_into_mpeg2(&raw_m2v, &track).unwrap();
        assert_eq!(detect_mpeg2_line21_cc(&with_cc), (true, false));

        let info = analyze_mpeg2_video(&with_cc).unwrap();
        assert!(info.line21_cc_field1);
        assert!(!info.line21_cc_field2);
        assert!(info.to_video_attributes().line21_cc_field1);
        assert!(info.is_dvd_compliant());

        let extracted = extract_scc_from_mpeg2(&with_cc);
        let reparsed = parse_scc(&extracted).unwrap();
        assert_eq!(reparsed.field1, track.field1);
    }
}
