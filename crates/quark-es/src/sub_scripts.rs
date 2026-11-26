//! DVD `.sst` and `.son` bitmap subtitle script parsers.

use quark_spec::types::VideoStandard;

use crate::{EsError, EsResult};

/// A single timed subtitle bitmap entry parsed from an `.sst` or `.son` script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleScriptEntry {
    pub index: u32,
    pub start_pts_90khz: u64,
    pub duration_ticks: u32,
    pub filename: String,
    pub forced: bool,
}

/// Parsed `.sst` or `.son` bitmap subtitle script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleScript {
    pub directory: Option<String>,
    pub display_area: (u16, u16, u16, u16),
    pub colors: [u8; 4],
    pub contrast: [u8; 4],
    pub entries: Vec<SubtitleScriptEntry>,
}

/// Parses `HH:MM:SS:FF` (or `HH:MM:SS;FF`) timecode into 90 kHz DVD clock ticks.
pub fn parse_timecode_90khz(tc: &str, standard: VideoStandard) -> EsResult<u64> {
    let tc = tc.trim();
    if standard == VideoStandard::Ntsc {
        return crate::cc::parse_smpte_timecode_2997(tc)
            .map(|f| f as u64 * 3003)
            .ok_or_else(|| EsError::InvalidStream {
                kind: "SUB-SCRIPT",
                message: format!("invalid NTSC timecode `{tc}`"),
            });
    }
    let parts: Vec<&str> = tc.split(':').collect();
    if parts.len() != 4 {
        return Err(EsError::InvalidStream {
            kind: "SUB-SCRIPT",
            message: format!("invalid timecode `{tc}` (expected HH:MM:SS:FF)"),
        });
    }
    let parse_u64 = |s: &str| {
        s.parse::<u64>().map_err(|_| EsError::InvalidStream {
            kind: "SUB-SCRIPT",
            message: format!("non-numeric timecode component `{s}` in `{tc}`"),
        })
    };
    let hh = parse_u64(parts[0])?;
    let mm = parse_u64(parts[1])?;
    let ss = parse_u64(parts[2])?;
    let ff = parse_u64(parts[3])?;
    if hh >= 24 || mm >= 60 || ss >= 60 || ff >= 25 {
        return Err(EsError::InvalidStream {
            kind: "SUB-SCRIPT",
            message: format!("invalid PAL timecode `{tc}`"),
        });
    }
    let ticks_per_frame = 3600;
    let total_secs = hh * 3600 + mm * 60 + ss;
    Ok(total_secs * 90_000 + ff * ticks_per_frame)
}

fn parse_4_u8(text: &str) -> Option<[u8; 4]> {
    let nums: Vec<u8> = text
        .replace(['(', ')', ','], " ")
        .split_whitespace()
        .filter_map(|t| t.parse::<u8>().ok())
        .collect();
    if nums.len() >= 4 {
        Some([nums[0], nums[1], nums[2], nums[3]])
    } else {
        None
    }
}

/// Parses an `.sst` or `.son` bitmap subtitle script into timed bitmap entries.
pub fn parse_subtitle_script(text: &str, standard: VideoStandard) -> EsResult<SubtitleScript> {
    let mut directory = None;
    let mut display_area = (
        0u16,
        2u16,
        719u16,
        if standard == VideoStandard::Pal {
            574
        } else {
            478
        },
    );
    let mut colors = [3u8, 2, 1, 0];
    let mut contrast = [15u8, 15, 15, 0];
    let mut entries = Vec::new();
    let mut next_forced = false;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if lower.starts_with("directory") {
            if let Some(rest) = line.split_whitespace().nth(1) {
                directory = Some(rest.to_string());
            }
            continue;
        }
        if lower.starts_with("display_area") {
            let nums: Vec<u16> = line
                .replace(['(', ')', ','], " ")
                .split_whitespace()
                .skip(1)
                .filter_map(|t| t.parse::<u16>().ok())
                .collect();
            if nums.len() >= 4 {
                display_area = (nums[0], nums[1], nums[2], nums[3]);
            }
            continue;
        }
        if lower.starts_with("color") && !lower.starts_with("color_") {
            if let Some(c) = parse_4_u8(line) {
                colors = c;
            }
            continue;
        }
        if lower.starts_with("contrast") {
            if let Some(c) = parse_4_u8(line) {
                contrast = c;
            }
            continue;
        }
        if lower.starts_with("forced_start") {
            next_forced = lower.contains("yes") || lower.contains("on") || lower.contains('1');
            continue;
        }

        // Timed entry row: `<index> <HH:MM:SS:FF> <HH:MM:SS:FF> <filename>`
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 4
            && let Ok(index) = parts[0].parse::<u32>()
            && parts[1].contains(':')
            && parts[2].contains(':')
        {
            let start = parse_timecode_90khz(parts[1], standard)?;
            let end = parse_timecode_90khz(parts[2], standard)?;
            let dur = end.saturating_sub(start).min(u64::from(u32::MAX)) as u32;
            let filename = parts[3..].join(" ");
            entries.push(SubtitleScriptEntry {
                index,
                start_pts_90khz: start,
                duration_ticks: dur.max(3003),
                filename,
                forced: next_forced,
            });
            next_forced = false;
        }
    }

    Ok(SubtitleScript {
        directory,
        display_area,
        colors,
        contrast,
        entries,
    })
}
