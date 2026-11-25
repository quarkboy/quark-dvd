//! `CellTimes.txt` chapter frame-index parser and GOP-boundary snapper.

use quark_es::mpeg2::Mpeg2VideoInfo;

use crate::{IfoError, IfoResult};

/// Parses a `CellTimes.txt` chapter file (one 0-based frame number per line; blank lines and
/// `#` / `//` comments are ignored).
pub fn parse_cell_times(text: &str) -> IfoResult<Vec<u32>> {
    let mut frames = Vec::new();
    for (idx, raw) in text.lines().enumerate() {
        let stripped = raw
            .split("//")
            .next()
            .unwrap_or("")
            .split('#')
            .next()
            .unwrap_or("")
            .trim();
        if stripped.is_empty() {
            continue;
        }
        let frame = stripped.parse::<u32>().map_err(|_| {
            IfoError::InvalidSpec(format!(
                "CellTimes.txt line {}: invalid frame number `{stripped}`",
                idx + 1
            ))
        })?;
        if let Some(&prev) = frames.last()
            && frame <= prev
        {
            return Err(IfoError::InvalidSpec(format!(
                "CellTimes.txt line {}: frame {frame} must be strictly greater than previous {prev}",
                idx + 1
            )));
        }
        frames.push(frame);
    }
    Ok(frames)
}

/// Snaps 0-based chapter frame indices (from `CellTimes.txt`) to the nearest MPEG-2 GOP index.
/// Always includes GOP `0` as the first chapter/cell boundary.
pub fn map_frames_to_chapter_gops(
    frame_indices: &[u32],
    video_info: &Mpeg2VideoInfo,
) -> Vec<usize> {
    let mut gop_start_frames = Vec::with_capacity(video_info.gops.len());
    let mut acc = 0u32;
    for gop in &video_info.gops {
        gop_start_frames.push(acc);
        acc = acc.saturating_add(gop.pictures.len() as u32);
    }

    let mut chapter_gops = vec![0usize];
    for &target in frame_indices {
        if gop_start_frames.is_empty() {
            break;
        }
        // Pick the GOP whose start frame is closest to `target`
        let best_gop = gop_start_frames
            .iter()
            .enumerate()
            .min_by_key(|&(_, &start)| start.abs_diff(target))
            .map_or(0, |(idx, _)| idx);
        if best_gop > 0 && !chapter_gops.contains(&best_gop) {
            chapter_gops.push(best_gop);
        }
    }
    chapter_gops.sort_unstable();
    chapter_gops
}
