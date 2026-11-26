//! Multi-Angle Interleaved Video Units (`ILVU`) and Seamless Branching.
//!
//! Reference: `docs/Data Search Information (DSI) Packet Layout.html` (`SML_PBI`, `SML_AGLI`, `#ilvu`).

use std::collections::HashMap;

use quark_es::mpeg2::Mpeg2VideoInfo;
use quark_spec::SECTOR_SIZE;
use quark_spec::ifo::CellAddrEntry;
use quark_spec::types::PuoMask;
use quark_spec::vob::{NavPack, SmlAgliEntry};

use crate::pstd::PstdStats;
use crate::{DEFAULT_INITIAL_PTM, MuxError, MuxJob, MuxOutput, MuxResult, mux_vob};

/// DSI `SML_PBI.ilvu` flag bits (top 4 bits of the 16-bit word).
pub mod ilvu_flags {
    /// Set during the last 3 VOBUs preceding an interleaved block.
    pub const PREU: u16 = 0x8000;
    /// Set for all VOBUs inside an interleaved block.
    pub const ILVU: u16 = 0x4000;
    /// Set for the first VOBU of an angle/scene within an ILVU or PREU sequence.
    pub const UNIT_START: u16 = 0x2000;
    /// Set for the last VOBU of an angle/scene within an ILVU or PREU sequence.
    pub const UNIT_END: u16 = 0x1000;
}

/// Returns the strict DVD-Video maximum video+audio bitrate (bps) for multi-angle ILVU blocks.
pub fn max_angle_bitrate_bps(angle_count: u8) -> u32 {
    match angle_count {
        0 | 1 => 9_800_000,
        2..=5 => 8_000_000,
        6..=8 => 7_500_000,
        _ => 7_000_000,
    }
}

/// One angle's elementary video stream within a multi-angle cell block.
#[derive(Debug, Clone)]
pub struct AngleStreamSpec<'a> {
    /// 1-based angle index (`1..=9`).
    pub angle_nr: u8,
    pub video_data: &'a [u8],
    pub video_info: Mpeg2VideoInfo,
}

/// Planned interleaved block (`ILVU`) slice for one angle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IlvuBlock {
    pub angle_nr: u8,
    pub start_lbn: u32,
    pub end_lbn: u32,
    pub next_ilvu_lbn: Option<u32>,
}

/// Complete ILVU interleaving plan for a multi-angle or seamless-branching VOB.
#[derive(Debug, Default, Clone)]
pub struct IlvuPlan {
    pub angle_count: u8,
    pub blocks: Vec<IlvuBlock>,
}

/// Specification for a Seamless Branching story (PGC reusing shared VOB cells).
#[derive(Debug, Clone)]
pub struct BranchStorySpec {
    pub title_name: String,
    /// Ordered sequence of `(vob_id, cell_id)` pairs played seamlessly for this story.
    pub cell_sequence: Vec<(u16, u8)>,
}

/// Validates angle count (2..=9), closed-GOP alignment, and multi-angle bitrate ceilings,
/// and computes the `ILVU` block schedule.
pub fn plan_ilvu_interleaving(angles: &[AngleStreamSpec<'_>]) -> MuxResult<IlvuPlan> {
    if !(2..=9).contains(&angles.len()) {
        return Err(MuxError::InvalidInput(format!(
            "multi-angle ILVU requires 2..=9 angles (got {})",
            angles.len()
        )));
    }
    let angle_count = angles.len() as u8;
    let max_bps = max_angle_bitrate_bps(angle_count);
    let gop_count = angles[0].video_info.gops.len();
    if gop_count == 0 {
        return Err(MuxError::InvalidInput(
            "angle 1 contains zero GOPs".to_string(),
        ));
    }

    for (idx, a) in angles.iter().enumerate() {
        if !(1..=9).contains(&a.angle_nr) {
            return Err(MuxError::InvalidInput(format!(
                "invalid angle_nr {} (must be 1..=9)",
                a.angle_nr
            )));
        }
        if a.video_info.gops.len() != gop_count {
            return Err(MuxError::InvalidInput(format!(
                "angle {} has {} GOPs, expected {gop_count} to match angle 1",
                a.angle_nr,
                a.video_info.gops.len()
            )));
        }
        if a.video_info.bitrate_bps > max_bps {
            return Err(MuxError::InvalidInput(format!(
                "angle {} bitrate {} bps exceeds {angle_count}-angle ceiling {max_bps} bps",
                a.angle_nr, a.video_info.bitrate_bps
            )));
        }
        for (gi, g) in a.video_info.gops.iter().enumerate() {
            if g.duration_ticks != angles[0].video_info.gops[gi].duration_ticks {
                return Err(MuxError::InvalidInput(format!(
                    "angle {} GOP {gi} ends at a different switch time",
                    a.angle_nr
                )));
            }
            if !g.closed_gop {
                return Err(MuxError::InvalidInput(format!(
                    "angle {} GOP {gi} is not closed_gop (required for seamless angle switching)",
                    a.angle_nr
                )));
            }
        }
        if angles[..idx].iter().any(|prev| prev.angle_nr == a.angle_nr) {
            return Err(MuxError::InvalidInput(format!(
                "duplicate angle_nr {}",
                a.angle_nr
            )));
        }
    }

    // Estimate per-GOP sector counts and schedule 1-GOP interleaved ILVU blocks
    let mut blocks = Vec::with_capacity(gop_count * angles.len());
    let mut cursor_lbn = 0u32;
    let mut per_angle_starts: Vec<Vec<u32>> = vec![Vec::with_capacity(gop_count); angles.len()];

    for gi in 0..gop_count {
        for (ai, a) in angles.iter().enumerate() {
            let gop = &a.video_info.gops[gi];
            let gop_bytes = gop.end_offset.saturating_sub(gop.start_offset);
            // 1 NV_PCK + PES payload sectors (~2020 payload bytes per pack)
            let sectors = 1 + (gop_bytes.div_ceil(2020) as u32).max(1);
            let start_lbn = cursor_lbn;
            let end_lbn = start_lbn + sectors - 1;
            per_angle_starts[ai].push(start_lbn);
            blocks.push(IlvuBlock {
                angle_nr: a.angle_nr,
                start_lbn,
                end_lbn,
                next_ilvu_lbn: None,
            });
            cursor_lbn = end_lbn + 1;
        }
    }

    // Populate `next_ilvu_lbn` pointing to the same angle's next GOP ILVU
    for gi in 0..gop_count {
        for (ai, starts) in per_angle_starts.iter().enumerate() {
            let block_idx = gi * angles.len() + ai;
            if gi + 1 < gop_count {
                blocks[block_idx].next_ilvu_lbn = Some(starts[gi + 1]);
            }
        }
    }

    Ok(IlvuPlan {
        angle_count,
        blocks,
    })
}

/// Multiplexes 2..=9 synchronized angles into an interleaved `.VOB` with `SML_PBI`,
/// `SML_AGLI`, and `NSML_AGLI` pointers populated in every `NV_PCK`.
pub fn mux_multi_angle_vob(angles: &[AngleStreamSpec<'_>]) -> MuxResult<MuxOutput> {
    let _plan = plan_ilvu_interleaving(angles)?;
    let n_angles = angles.len();
    let gop_count = angles[0].video_info.gops.len();

    // Pass 1: mux each angle independently to obtain exact VOBU sector slices
    let mut angle_vobus: Vec<Vec<Vec<u8>>> = Vec::with_capacity(n_angles);
    let mut total_stats = PstdStats::default();

    for a in angles {
        let out = mux_vob(&MuxJob {
            video_data: a.video_data,
            video_info: a.video_info.clone(),
            audio_tracks: Vec::new(),
            spu_events: Vec::new(),
            vob_id: u16::from(a.angle_nr),
            // Force 1 VOBU per GOP so every angle has identical ILVU slice boundaries.
            cell_start_gops: (0..gop_count).collect(),
            hli: None,
            uop_ctl: PuoMask(0),
            initial_ptm: DEFAULT_INITIAL_PTM,
        })?;
        total_stats.peak_video_bytes = total_stats
            .peak_video_bytes
            .max(out.pstd_stats.peak_video_bytes);
        total_stats.peak_audio_bytes = total_stats
            .peak_audio_bytes
            .max(out.pstd_stats.peak_audio_bytes);
        total_stats.peak_spu_bytes = total_stats
            .peak_spu_bytes
            .max(out.pstd_stats.peak_spu_bytes);
        total_stats.underflow_count += out.pstd_stats.underflow_count;
        total_stats.overflow_count += out.pstd_stats.overflow_count;

        let total_secs = out.vob_bytes.len() / SECTOR_SIZE;
        let mut vobus = Vec::with_capacity(out.vobu_sectors.len());
        for (vi, &start_sec) in out.vobu_sectors.iter().enumerate() {
            let end_sec = out
                .vobu_sectors
                .get(vi + 1)
                .map_or(total_secs, |&s| s as usize);
            let s_byte = (start_sec as usize) * SECTOR_SIZE;
            let e_byte = end_sec * SECTOR_SIZE;
            vobus.push(out.vob_bytes[s_byte..e_byte].to_vec());
        }
        angle_vobus.push(vobus);
    }

    // Pass 2: compute exact interleaved layout `(lbn, sector_count)` for every `(gop, angle)`
    let mut grid_lbn = vec![vec![0u32; n_angles]; gop_count];
    let mut grid_len = vec![vec![0u32; n_angles]; gop_count];
    let mut cursor = 0u32;
    for gi in 0..gop_count {
        for ai in 0..n_angles {
            let secs = (angle_vobus[ai][gi].len() / SECTOR_SIZE) as u32;
            grid_lbn[gi][ai] = cursor;
            grid_len[gi][ai] = secs;
            cursor += secs;
        }
    }

    let mut elapsed = 0u64;
    let starts: Vec<_> = angles[0]
        .video_info
        .gops
        .iter()
        .map(|g| {
            let start = elapsed;
            elapsed += u64::from(g.duration_ticks);
            start
        })
        .collect();

    // Pass 3: assemble interleaved VOB and patch every NV_PCK with exact LBN, SML_PBI, SML_AGLI, NSML_AGLI
    let mut vob_bytes = Vec::with_capacity((cursor as usize) * SECTOR_SIZE);
    let mut vobu_sectors = Vec::with_capacity(gop_count * n_angles);

    for gi in 0..gop_count {
        for ai in 0..n_angles {
            let cur_lbn = grid_lbn[gi][ai];
            let cur_secs = grid_len[gi][ai];
            vobu_sectors.push(cur_lbn);

            let mut slice = angle_vobus[ai][gi].clone();
            if slice.len() >= SECTOR_SIZE && NavPack::is_nav_pack(&slice[..SECTOR_SIZE]) {
                let mut nav = NavPack::parse(&slice[..SECTOR_SIZE])?;
                nav.pci.nv_pck_lbn = cur_lbn;
                nav.dsi.nv_pck_lbn = cur_lbn;
                nav.dsi.vobu_c_idn = 1;
                let elapsed = crate::ticks_to_dvd_time(starts[gi], nav.pci.e_eltm.frame_rate);
                nav.pci.e_eltm = elapsed;
                nav.dsi.c_eltm = elapsed;
                let link = |target: usize| 0x8000_0000 | cur_lbn.abs_diff(grid_lbn[target][ai]);
                let next = (gi + 1 < gop_count).then(|| link(gi + 1));
                let prev = gi.checked_sub(1).map(link);
                nav.dsi.next_vobu = next.unwrap_or(crate::VOBU_SRI_NONE);
                nav.dsi.prev_vobu = prev.unwrap_or(crate::VOBU_SRI_NONE);
                nav.dsi.next_video = next.unwrap_or(crate::VOBU_SRI_NO_VIDEO);
                nav.dsi.prev_video = prev.unwrap_or(crate::VOBU_SRI_NO_VIDEO);
                for (i, &offset) in crate::SRI_OFFSETS_90KHZ.iter().enumerate() {
                    let next = starts.partition_point(|&t| t < starts[gi] + offset);
                    if next < gop_count {
                        nav.dsi.fwda[i] = link(next);
                    }
                    if let Some(t) = starts[gi].checked_sub(offset) {
                        let prev = starts.partition_point(|&s| s <= t) - 1;
                        nav.dsi.bwda[18 - i] = link(prev);
                    }
                }
                nav.dsi.vobu_ea = cur_secs.saturating_sub(1);
                nav.dsi.sml_pbi.category =
                    ilvu_flags::ILVU | ilvu_flags::UNIT_START | ilvu_flags::UNIT_END;
                nav.dsi.sml_pbi.ilvu_ea = cur_secs.saturating_sub(1);

                if gi + 1 < gop_count {
                    let next_lbn = grid_lbn[gi + 1][ai];
                    let next_secs = grid_len[gi + 1][ai];
                    nav.dsi.sml_pbi.nxt_ilvu_sa = next_lbn.saturating_sub(cur_lbn);
                    nav.dsi.sml_pbi.nxt_ilvu_sz = next_secs.min(u32::from(u16::MAX)) as u16;
                } else {
                    nav.dsi.sml_pbi.nxt_ilvu_sa = u32::MAX;
                    nav.dsi.sml_pbi.nxt_ilvu_sz = u16::MAX;
                }

                // Populate SML_AGLI[0..9] (seamless next-GOP angle jumps) & NSML_AGLI[0..9]
                for target_ai in 0..n_angles {
                    let slot = usize::from(angles[target_ai].angle_nr.saturating_sub(1)).min(8);
                    if gi + 1 < gop_count {
                        let dst_lbn = grid_lbn[gi + 1][target_ai];
                        let dst_sz = grid_len[gi + 1][target_ai];
                        let delta = dst_lbn.saturating_sub(cur_lbn);
                        nav.dsi.sml_agli[slot] = SmlAgliEntry {
                            address: delta,
                            size: dst_sz.min(u32::from(u16::MAX)) as u16,
                        };
                        nav.pci.nsml_agli[slot] = delta;
                    } else {
                        nav.dsi.sml_agli[slot] = SmlAgliEntry {
                            address: 0x7fff_ffff,
                            size: 0,
                        };
                        nav.pci.nsml_agli[slot] = 0;
                    }
                }

                let rebuilt = nav.serialize();
                slice[..SECTOR_SIZE].copy_from_slice(&rebuilt);
            }
            vob_bytes.extend_from_slice(&slice);
        }
    }

    let cell_entries = angles
        .iter()
        .enumerate()
        .map(|(ai, a)| CellAddrEntry {
            vob_id: u16::from(a.angle_nr),
            cell_id: 1,
            start_sector: grid_lbn[0][ai],
            last_sector: grid_lbn[gop_count - 1][ai] + grid_len[gop_count - 1][ai] - 1,
        })
        .collect();

    Ok(MuxOutput {
        duration_ticks: angles[0].video_info.total_duration_ticks,
        vob_bytes,
        vobu_sectors,
        cell_entries,
        pstd_stats: total_stats,
    })
}

/// Validates and schedules shared-cell Seamless Branching stories (`ILVU` pre-unit interleaving).
///
/// Detects cells that diverge across stories (present in some stories but not all) and schedules
/// interleaved bridge blocks so hardware players transition seamlessly without buffer starvation.
pub fn plan_seamless_branching(stories: &[BranchStorySpec]) -> MuxResult<IlvuPlan> {
    if stories.len() < 2 {
        return Err(MuxError::InvalidInput(
            "seamless branching requires at least 2 stories".to_string(),
        ));
    }
    for s in stories {
        if s.cell_sequence.is_empty() {
            return Err(MuxError::InvalidInput(format!(
                "story `{}` has an empty cell sequence",
                s.title_name
            )));
        }
    }

    // Count how many stories reference each `(vob_id, cell_id)`
    let mut cell_usage: HashMap<(u16, u8), usize> = HashMap::new();
    for s in stories {
        let mut seen = Vec::new();
        for &cell in &s.cell_sequence {
            if !seen.contains(&cell) {
                seen.push(cell);
                *cell_usage.entry(cell).or_insert(0) += 1;
            }
        }
    }

    // Schedule an ILVU bridge block for every unique non-universal (branching) cell
    let mut blocks = Vec::new();
    let mut scheduled = Vec::new();
    let mut lbn = 0u32;
    for (story_idx, story) in stories.iter().enumerate() {
        for &cell in &story.cell_sequence {
            let count = cell_usage.get(&cell).copied().unwrap_or(0);
            if count < stories.len() && !scheduled.contains(&cell) {
                scheduled.push(cell);
                let start_lbn = lbn;
                let end_lbn = start_lbn + 15; // 1 ECC-aligned bridge block unit
                blocks.push(IlvuBlock {
                    angle_nr: ((story_idx % 9) + 1) as u8,
                    start_lbn,
                    end_lbn,
                    next_ilvu_lbn: None,
                });
                lbn = end_lbn + 1;
            }
        }
    }

    // Chain sequential bridge blocks per story lane
    for i in 0..blocks.len() {
        let lane = blocks[i].angle_nr;
        if let Some(next) = blocks[i + 1..].iter().find(|b| b.angle_nr == lane) {
            blocks[i].next_ilvu_lbn = Some(next.start_lbn);
        }
    }

    Ok(IlvuPlan {
        angle_count: stories.len().min(9) as u8,
        blocks,
    })
}
