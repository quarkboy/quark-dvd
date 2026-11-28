//! Deterministic P-STD-accurate DVD-Video Program Stream (`.VOB`) multiplexer, demuxer,
//! lossless LPCM packer, multi-angle ILVU interleaver, and Button-Over-Video (BOV) injector.

pub mod bov;
pub mod demux;
pub mod ilvu;
pub mod pstd;

use std::fmt;

use quark_es::audio::AudioStreamInfo;
use quark_es::mpeg2::{GopInfo, Mpeg2VideoInfo, PictureType};
use quark_spec::ifo::CellAddrEntry;
use quark_spec::io::Writer;
use quark_spec::types::{AudioCodingMode, DvdTime, FrameRate, PuoMask, VideoStandard};
use quark_spec::vob::{
    DVD_MUX_RATE, DsiPacket, Hli, NavPack, PackHeader, PciPacket, SYNCI_AUDIO_ABSENT,
    SYNCI_AUDIO_NONE, SmlAgliEntry, SmlPbi, VOBU_SRI_NO_VIDEO, VOBU_SRI_NONE,
};
use quark_spec::{SECTOR_SIZE, SpecError};

use crate::pstd::{PstdModel, PstdStats, ScrClock};

/// Standard initial Presentation Time Margin (0.5 s = 45,000 ticks in 90 kHz clock).
pub const DEFAULT_INITIAL_PTM: u32 = 45_000;

/// Target maximum VOBU duration (1.0 s = 90,000 ticks in 90 kHz clock).
pub const MAX_VOBU_DURATION_TICKS: u32 = 90_000;

/// Errors returned by the `.VOB` multiplexer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MuxError {
    InvalidInput(String),
    Cancelled,
    PstdViolation { underflows: usize, overflows: usize },
}

impl fmt::Display for MuxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Build cancelled."),
            Self::InvalidInput(msg) => write!(f, "mux input error: {msg}"),
            Self::PstdViolation {
                underflows,
                overflows,
            } => write!(
                f,
                "P-STD buffer violation ({underflows} underflow(s), {overflows} overflow(s))"
            ),
        }
    }
}

impl std::error::Error for MuxError {}

impl From<SpecError> for MuxError {
    fn from(err: SpecError) -> Self {
        Self::InvalidInput(err.to_string())
    }
}

pub type MuxResult<T> = Result<T, MuxError>;

/// An elementary audio track input to the muxer.
#[derive(Debug, Clone)]
pub struct MuxAudioTrack<'a> {
    pub data: &'a [u8],
    pub info: AudioStreamInfo,
}

/// A pre-encoded Subpicture Unit (`SPU`) event to mux at a given PTS offset from VOB start.
#[derive(Debug, Clone)]
pub struct MuxSpuEvent {
    /// Subpicture stream index (`0..=31`).
    pub stream_idx: u8,
    /// Presentation time offset relative to VOB start in 90 kHz ticks.
    pub pts_offset_ticks: u64,
    /// Complete SPU packet bytes (from `quark_es::spu::encode_spu_packet`).
    pub packet: Vec<u8>,
}

/// Full configuration for multiplexing a single VOB (`vob_id`).
#[derive(Debug, Clone)]
pub struct MuxJob<'a> {
    pub video_data: &'a [u8],
    pub video_info: Mpeg2VideoInfo,
    pub audio_tracks: Vec<MuxAudioTrack<'a>>,
    pub spu_events: Vec<MuxSpuEvent>,
    /// 1-based VOB ID (`1..=65535`).
    pub vob_id: u16,
    /// 0-based GOP indices where new cells start (defaults to `[0]` if empty).
    pub cell_start_gops: Vec<usize>,
    /// Optional Highlight Information (`HLI`) for interactive menu VOBs or BOV.
    pub hli: Option<Hli>,
    /// Prohibited User Operations bitmask placed into every `PCI` packet.
    pub uop_ctl: PuoMask,
    /// Initial presentation timestamp (typically `DEFAULT_INITIAL_PTM = 45_000`).
    pub initial_ptm: u32,
}

/// Result of multiplexing a `.VOB` stream.
#[derive(Debug, Clone)]
pub struct MuxOutput {
    /// Playback duration of the emitted VOBUs, including held stills, in 90 kHz ticks.
    pub duration_ticks: u64,
    /// Complete 2048-byte-aligned `.VOB` binary stream.
    pub vob_bytes: Vec<u8>,
    /// Sector offset (LBN) of every `NV_PCK` (for `VTS_VOBU_ADMAP` / `VTSM_VOBU_ADMAP`).
    pub vobu_sectors: Vec<u32>,
    /// Cell address table entries (for `VTS_C_ADT` / `VTSM_C_ADT`).
    pub cell_entries: Vec<CellAddrEntry>,
    /// P-STD buffer simulation statistics.
    pub pstd_stats: PstdStats,
}

#[derive(Debug)]
struct VobuRecord {
    lbn: u32,
    vobu_ea: u32,
    first_ref_ea: u32,
    cell_id: u8,
    start_ptm: u32,
    end_ptm: u32,
    cell_elapsed_ticks: u64,
    scr_base: u32,
    audio_synci: [u16; 8],
    subp_synci: [u32; 32],
}

/// `VOBU_SRI` forward/backward nominal time offsets in 90 kHz ticks (19 entries: 120s down to 0.5s).
const SRI_OFFSETS_90KHZ: [u64; 19] = [
    120 * 90_000,
    60 * 90_000,
    30 * 90_000,
    10 * 90_000,
    75 * 9_000,
    70 * 9_000,
    65 * 9_000,
    60 * 9_000,
    55 * 9_000,
    50 * 9_000,
    45 * 9_000,
    40 * 9_000,
    35 * 9_000,
    30 * 9_000,
    25 * 9_000,
    20 * 9_000,
    15 * 9_000,
    10 * 9_000,
    5 * 9_000,
];

/// Highlight state from an imported menu NAV pack, indexed in its demuxed video.
#[derive(Debug, Clone)]
pub struct MenuHighlight {
    pub gop: usize,
    pub source_ptm: u32,
    pub hli: Hli,
}

/// Original VOBU boundary in an imported elementary stream. Equal adjacent GOP
/// indices are legitimate for a DVD still held over audio-only VOBUs.
#[derive(Debug, Clone, Copy)]
pub struct VobuTiming {
    pub gop: usize,
    pub cell: u8,
    pub ticks: u32,
}

/// Multiplexes elementary video, audio, and subpicture streams into a spec-compliant DVD `.VOB`.
pub fn mux_vob(job: &MuxJob<'_>) -> MuxResult<MuxOutput> {
    mux_vob_with_highlights(job, &[])
}

pub fn mux_vob_with_highlights(
    job: &MuxJob<'_>,
    highlights: &[MenuHighlight],
) -> MuxResult<MuxOutput> {
    mux_vob_with_layout(job, highlights, &[], &[])
}

/// Multiplex an imported layout, retaining held pictures and physical audio stream numbers.
pub fn mux_vob_with_layout(
    job: &MuxJob<'_>,
    highlights: &[MenuHighlight],
    timing: &[VobuTiming],
    audio_ids: &[u8],
) -> MuxResult<MuxOutput> {
    mux_vob_with_progress(job, highlights, timing, audio_ids, |_, _| true)
}

/// Reports the current VOBU and total during multiplexing. Returning false aborts the job.
pub fn mux_vob_with_progress(
    job: &MuxJob<'_>,
    highlights: &[MenuHighlight],
    timing: &[VobuTiming],
    audio_ids: &[u8],
    mut progress: impl FnMut(usize, usize) -> bool,
) -> MuxResult<MuxOutput> {
    if !audio_ids.is_empty()
        && (audio_ids.len() != job.audio_tracks.len()
            || audio_ids
                .iter()
                .enumerate()
                .any(|(i, id)| *id >= 8 || audio_ids[..i].contains(id)))
    {
        return Err(MuxError::InvalidInput(
            "invalid physical audio stream indices".into(),
        ));
    }
    if job.video_info.gops.is_empty() {
        return Err(MuxError::InvalidInput(
            "video stream contains no GOPs".to_string(),
        ));
    }
    if let Some(issue) = job
        .video_info
        .issues
        .iter()
        .chain(job.audio_tracks.iter().flat_map(|track| &track.info.issues))
        .find(|issue| issue.severity == quark_es::IssueSeverity::Error)
    {
        return Err(MuxError::InvalidInput(issue.to_string()));
    }
    if job.audio_tracks.len() > 8 {
        return Err(MuxError::InvalidInput(
            "DVD-Video supports at most 8 audio tracks".to_string(),
        ));
    }

    let mut cell_starts = if job.cell_start_gops.is_empty() {
        vec![0usize]
    } else {
        let mut v = job.cell_start_gops.clone();
        if v[0] != 0 {
            v.insert(0, 0);
        }
        v.sort_unstable();
        v.dedup();
        v
    };
    cell_starts.retain(|&g| g < job.video_info.gops.len());
    if cell_starts.len() > usize::from(u8::MAX) {
        return Err(MuxError::InvalidInput(
            "a VOB supports at most 255 cells".into(),
        ));
    }

    // Group GOPs into VOBUs (0.4s..=1.0s, breaking on cell boundaries)
    let gops = &job.video_info.gops;
    // Keep authored still durations, including intervals which contain no new video.
    // Replaced motion footage continues to use normal GOP-based grouping.
    let use_timing = !timing.is_empty()
        && timing.first().is_some_and(|v| v.gop == 0)
        && timing.first().is_some_and(|v| v.cell == 1)
        && timing.windows(2).all(|w| {
            w[0].gop <= w[1].gop
                && (w[0].cell == w[1].cell
                    || (w[0].cell.checked_add(1) == Some(w[1].cell)
                        && cell_starts.get(usize::from(w[0].cell)) == Some(&w[1].gop)))
        })
        && timing
            .last()
            .is_some_and(|v| usize::from(v.cell) == cell_starts.len())
        && timing.iter().all(|v| v.gop <= gops.len() && v.ticks > 0)
        && (highlights.is_empty() || highlights.len() == timing.len())
        && timing.iter().enumerate().any(|(i, v)| {
            let end = timing.get(i + 1).map_or(gops.len(), |n| n.gop);
            let pics = &gops[v.gop..end];
            pics.is_empty()
                || (pics.len() == 1
                    && pics[0].pictures.len() == 1
                    && v.ticks > pics[0].duration_ticks * 2)
        });
    let vobu_groups = if use_timing {
        timing
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let end = timing.get(i + 1).map_or(gops.len(), |n| n.gop);
                (v.cell, v.gop, end)
            })
            .collect()
    } else {
        group_gops_into_vobus(gops, &cell_starts, highlights)
    };

    // Finish a selected AC-3 pack across ordinary VOBU boundaries but keep
    // independently navigable cells and the end of the title intact.
    let mut cell_ends = vec![0; cell_starts.len()];
    let mut end_ptm = u64::from(job.initial_ptm);
    for (i, &(cell, start, end)) in vobu_groups.iter().enumerate() {
        let duration = if use_timing {
            u64::from(timing[i].ticks)
        } else {
            gops[start..end]
                .iter()
                .map(|g| u64::from(g.duration_ticks))
                .sum::<u64>()
                .max(3003)
        };
        end_ptm += duration;
        cell_ends[usize::from(cell) - 1] = end_ptm;
    }
    let mut vob_bytes = Vec::new();
    let mut clock = ScrClock::new(0, DVD_MUX_RATE);
    let mut pstd = PstdModel::new();
    let mut records: Vec<VobuRecord> = Vec::with_capacity(vobu_groups.len());

    let mut audio_cursors: Vec<AudioCursor> = job
        .audio_tracks
        .iter()
        .map(|_| AudioCursor {
            frame: 0,
            pts: u64::from(job.initial_ptm),
            offset: 0,
        })
        .collect();
    // Imports group cues by language. Schedule the physical packs in playback order.
    let mut cues: Vec<_> = job.spu_events.iter().collect();
    cues.sort_by_key(|ev| ev.pts_offset_ticks);
    let mut pending_cues = cues.into_iter().peekable();

    let mut initial_subp_synci = [0u32; 32];
    for ev in &job.spu_events {
        if usize::from(ev.stream_idx) < 32 {
            initial_subp_synci[usize::from(ev.stream_idx)] = 0x3FFF_FFFF;
        }
    }

    let mut current_ptm: u64 = u64::from(job.initial_ptm);
    let mut previous_anchor_pts = None;
    let mut current_cell_id = 0u8;
    let mut cell_start_ptm: u64 = current_ptm;

    // --- PASS 1: Emit placeholder NV_PCKs + Video/Audio/SPU packs ---
    for (vobu_idx, &(cell_id, gop_start, gop_end)) in vobu_groups.iter().enumerate() {
        if vobu_idx % 32 == 0 && !progress(vobu_idx, vobu_groups.len()) {
            return Err(MuxError::Cancelled);
        }
        if cell_id != current_cell_id {
            current_cell_id = cell_id;
            cell_start_ptm = current_ptm;
        }
        let vobu_lbn = (vob_bytes.len() / SECTOR_SIZE) as u32;
        let vobu_duration: u64 = job.video_info.gops[gop_start..gop_end]
            .iter()
            .map(|g| u64::from(g.duration_ticks))
            .sum();
        let vobu_s_ptm = current_ptm;
        let vobu_e_ptm = current_ptm
            + if use_timing {
                u64::from(timing[vobu_idx].ticks)
            } else {
                vobu_duration.max(3003)
            };

        // Keep SCR ahead of previous VOBU but comfortably before presentation time
        let target_scr = vobu_s_ptm.saturating_sub(22_500); // 250ms pre-roll
        clock.advance_to_at_least(target_scr);
        let (nav_scr_base, _) = clock.scr();

        // Reserve 2048-byte placeholder for NV_PCK (patched in Pass 2)
        vob_bytes.resize(vob_bytes.len() + SECTOR_SIZE, 0);
        clock.advance_pack();

        let mut audio_synci = [SYNCI_AUDIO_ABSENT; 8];
        for (i, _) in job.audio_tracks.iter().enumerate() {
            audio_synci[audio_ids.get(i).copied().map_or(i, usize::from)] = SYNCI_AUDIO_NONE;
        }
        let mut subp_synci = initial_subp_synci;

        let mut emit_subpictures =
            |deadline: u64, vob_bytes: &mut Vec<u8>, clock: &mut ScrClock, pstd: &mut PstdModel| {
                while let Some(&ev) = pending_cues.peek() {
                    let ev_pts = u64::from(job.initial_ptm) + ev.pts_offset_ticks;
                    if ev_pts > deadline || ev_pts >= vobu_e_ptm {
                        break;
                    }
                    pending_cues.next();
                    let mut spu_pos = 0usize;
                    let mut first_spu_pack = true;
                    while spu_pos < ev.packet.len() {
                        let pack_lbn = (vob_bytes.len() / SECTOR_SIZE) as u32;
                        if first_spu_pack
                            && usize::from(ev.stream_idx) < 32
                            && subp_synci[usize::from(ev.stream_idx)] == 0x3FFF_FFFF
                        {
                            subp_synci[usize::from(ev.stream_idx)] = pack_lbn - vobu_lbn;
                        }
                        let (scr_base, scr_ext) = clock.scr();
                        let sub_id = [0x20 + (ev.stream_idx & 0x1F)];
                        let written = write_pes_pack(
                            vob_bytes,
                            PackHeader {
                                scr_base,
                                scr_ext,
                                mux_rate: DVD_MUX_RATE,
                                stuffing_len: 0,
                            },
                            0xBD,
                            Some(&sub_id),
                            first_spu_pack.then_some((ev_pts, None)),
                            None,
                            &ev.packet[spu_pos..],
                        );
                        pstd.push_spu(scr_base, ev_pts, written);
                        spu_pos += written;
                        first_spu_pack = false;
                        clock.advance_pack();
                    }
                }
            };

        // Earliest-PTS-first audio interleaver: always picks the audio track with the smallest
        // `cursor_pts` so no track's `pace_audio` ever advances `clock` past another track's PTS.
        let emit_due_audio = |vob_bytes: &mut Vec<u8>,
                              clock: &mut ScrClock,
                              pstd: &mut PstdModel,
                              audio_cursors: &mut [AudioCursor],
                              audio_synci: &mut [u16; 8],
                              flush_all_in_vobu: bool,
                              video_deadline: u64| {
            // Leave the tail of the audio for interleaving with the next VOBU's video.
            // Forcing all of it into this VOBU can delay the next I-picture past its DTS.
            let audio_limit = if flush_all_in_vobu && gop_end < job.video_info.gops.len() {
                vobu_e_ptm.saturating_sub(18_000)
            } else {
                vobu_e_ptm
            };
            loop {
                let (cur_scr, _) = clock.scr();
                // Pick the track with the earliest pending PTS inside this VOBU
                let mut best: Option<(usize, u64)> = None;
                for (track_idx, track) in job.audio_tracks.iter().enumerate() {
                    let AudioCursor {
                        frame: cursor_frame,
                        pts: cursor_pts,
                        offset,
                    } = audio_cursors[track_idx];
                    if cursor_frame >= track.info.frames.len()
                        || cursor_pts >= audio_limit
                        || cursor_pts > video_deadline
                    {
                        continue;
                    }
                    let next_frame_len = track.info.frames[cursor_frame].len;
                    if !flush_all_in_vobu {
                        if cursor_pts > cur_scr.saturating_add(27_000) {
                            continue;
                        }
                        let space = pstd.audio_space_available(track_idx, cur_scr);
                        // A nearly full audio buffer can have room for just one small frame.
                        // Filling that slot immediately burns a whole sector per frame across
                        // commentary tracks. Wait for a full payload while the deadline permits.
                        let mut batch_bytes = next_frame_len - offset;
                        if cursor_pts > cur_scr + 2_880 {
                            if track.info.coding_mode == AudioCodingMode::Ac3 {
                                batch_bytes = AC3_PACK_PAYLOAD;
                            } else {
                                for frame in &track.info.frames[cursor_frame + 1..] {
                                    if batch_bytes + frame.len > 1950 {
                                        break;
                                    }
                                    batch_bytes += frame.len;
                                }
                            }
                        }
                        if space < batch_bytes {
                            continue;
                        }
                    }
                    if best.is_none_or(|(_, best_pts)| cursor_pts < best_pts) {
                        best = Some((track_idx, cursor_pts));
                    }
                }
                let Some((track_idx, _)) = best else {
                    break;
                };

                let track = &job.audio_tracks[track_idx];
                let cursor = &mut audio_cursors[track_idx];
                let pack_lbn = (vob_bytes.len() / SECTOR_SIZE) as u32;
                let physical = audio_ids.get(track_idx).copied().unwrap_or(track_idx as u8);
                if audio_synci[usize::from(physical)] == SYNCI_AUDIO_NONE {
                    audio_synci[usize::from(physical)] = (pack_lbn - vobu_lbn) as u16;
                }

                if track.info.coding_mode == AudioCodingMode::Ac3 {
                    let capacity = if flush_all_in_vobu {
                        AC3_PACK_PAYLOAD
                    } else {
                        AC3_PACK_PAYLOAD.min(pstd.audio_space_available(track_idx, cur_scr))
                    };
                    emit_ac3_pack(
                        track,
                        physical,
                        track_idx,
                        cursor,
                        cell_ends[usize::from(cell_id) - 1],
                        capacity,
                        vob_bytes,
                        clock,
                        pstd,
                    );
                    continue;
                }
                let AudioCursor {
                    frame: cursor_frame,
                    pts: cursor_pts,
                    ..
                } = cursor;
                let first_frame_pts = *cursor_pts;
                let max_bytes = if flush_all_in_vobu {
                    1950
                } else {
                    pstd.audio_space_available(track_idx, cur_scr).min(1950)
                };
                let mut payload = Vec::new();
                let mut frame_count = 0u8;
                while *cursor_frame < track.info.frames.len() && *cursor_pts < audio_limit {
                    let f = track.info.frames[*cursor_frame];
                    if !payload.is_empty() && payload.len() + f.len > max_bytes {
                        break;
                    }
                    let raw = &track.data[f.offset..f.offset + f.len];
                    if track.info.coding_mode == AudioCodingMode::Lpcm {
                        quark_es::lpcm::LpcmFormat {
                            bits: track.info.bits_per_sample,
                            channels: track.info.channels,
                            rate: track.info.sample_rate_hz,
                        }
                        .pack(raw, &mut payload);
                    } else {
                        payload.extend_from_slice(raw);
                    }
                    *cursor_pts += u64::from(f.duration_ticks);
                    *cursor_frame += 1;
                    frame_count = frame_count.saturating_add(1);
                }
                if payload.is_empty() {
                    break;
                }

                pstd.pace_audio(track_idx, clock, payload.len());
                let (scr_base, scr_ext) = clock.scr();
                let (stream_id, sub_hdr): (u8, Option<Vec<u8>>) = match track.info.coding_mode {
                    AudioCodingMode::Ac3 => unreachable!("AC-3 packs are emitted above"),
                    AudioCodingMode::Dts => {
                        (0xBD, Some(vec![0x88 + physical, frame_count, 0x00, 0x01]))
                    }
                    AudioCodingMode::Lpcm => {
                        let quant = match track.info.bits_per_sample {
                            20 => 1u8,
                            24 => 2u8,
                            _ => 0u8,
                        };
                        let fs = u8::from(track.info.sample_rate_hz >= 96_000);
                        let ch = track.info.channels.saturating_sub(1) & 0x07;
                        (
                            0xBD,
                            Some(vec![
                                0xA0 + physical,
                                frame_count,
                                0x00,
                                0x04,
                                0x00,
                                (quant << 6) | (fs << 4) | ch,
                                0x80,
                            ]),
                        )
                    }
                    _ => (0xC0 + physical, None),
                };

                let mut sent = 0usize;
                while sent < payload.len() {
                    let (p_scr_base, p_scr_ext) = if sent == 0 {
                        (scr_base, scr_ext)
                    } else {
                        clock.scr()
                    };
                    let mut cont_hdr = sub_hdr.clone();
                    if sent > 0
                        && let Some(h) = cont_hdr.as_mut()
                        && h.len() >= 4
                    {
                        // Continuation pack: no new frame starts in this pack
                        h[1] = 0;
                        h[2] = 0;
                        h[3] = 0;
                    }
                    let written = write_pes_pack(
                        vob_bytes,
                        PackHeader {
                            scr_base: p_scr_base,
                            scr_ext: p_scr_ext,
                            mux_rate: DVD_MUX_RATE,
                            stuffing_len: 0,
                        },
                        stream_id,
                        cont_hdr.as_deref(),
                        if sent == 0 {
                            Some((first_frame_pts, None))
                        } else {
                            None
                        },
                        None,
                        &payload[sent..],
                    );
                    if written == 0 {
                        break;
                    }
                    pstd.push_audio(track_idx, p_scr_base, first_frame_pts, written);
                    clock.advance_pack();
                    sent += written;
                }
            }
        };

        // Emit Video PES packs interleaved with due Audio PES packs for all GOPs in this VOBU
        let first_iframe_end = job.video_info.gops[gop_start..gop_end]
            .first()
            .and_then(|g| g.pictures.iter().find(|p| p.coding_type == PictureType::I))
            .map_or(0, |p| p.offset + p.byte_len);
        let mut pictures = Vec::new();
        let mut display_clock = vobu_s_ptm;
        for gop in &job.video_info.gops[gop_start..gop_end] {
            // temporal_reference counts pictures in display order within the GOP.
            let mut order: Vec<_> = (0..gop.pictures.len()).collect();
            order.sort_by_key(|&i| gop.pictures[i].temporal_reference);
            let mut presentation = vec![0; order.len()];
            for i in order {
                presentation[i] = display_clock;
                display_clock += u64::from(gop.pictures[i].duration_ticks);
            }
            if gop.pictures.is_empty() {
                return Err(MuxError::InvalidInput("empty video GOP".into()));
            }
            for (i, pic) in gop.pictures.iter().enumerate() {
                let pts = presentation[i];
                let dts =
                    if use_timing && gop.pictures.len() == 1 && pic.coding_type == PictureType::I {
                        previous_anchor_pts = Some(pts);
                        pts
                    } else if pic.coding_type == PictureType::B {
                        pts
                    } else {
                        previous_anchor_pts.replace(pts).unwrap_or_else(|| {
                            vobu_s_ptm.saturating_sub(u64::from(pic.duration_ticks))
                        })
                    };
                pictures.push(VideoUnit {
                    start: if i == 0 { gop.start_offset } else { pic.offset },
                    picture: pic.offset,
                    end: gop
                        .pictures
                        .get(i + 1)
                        .map_or(gop.end_offset, |next| next.offset),
                    pts,
                    dts,
                });
            }
        }
        let mut first_ref_ea = 0;
        let mut unit = 0;
        let mut pos = pictures.first().map_or(0, |u| u.start);
        let mut first_video_pack = true;
        while unit < pictures.len() {
            let deadline = pictures[unit].dts;
            emit_subpictures(deadline, &mut vob_bytes, &mut clock, &mut pstd);
            let (end, stamps) = video_pack_extent(&pictures[unit..], pos, first_video_pack);
            let needed = end - pos;
            let blocked = pstd.video_wait_until(clock.scr().0, needed).is_some();
            emit_due_audio(
                &mut vob_bytes,
                &mut clock,
                &mut pstd,
                &mut audio_cursors,
                &mut audio_synci,
                false,
                if blocked { u64::MAX } else { deadline },
            );
            if let Some(wake) = pstd.video_wait_until(clock.scr().0, needed) {
                clock.advance_to_at_least(wake);
                continue;
            }
            let (scr_base, scr_ext) = clock.scr();
            let written = write_pes_pack(
                &mut vob_bytes,
                PackHeader {
                    scr_base,
                    scr_ext,
                    mux_rate: DVD_MUX_RATE,
                    stuffing_len: 0,
                },
                0xe0,
                None,
                stamps,
                first_video_pack.then_some((true, 232)),
                &job.video_data[pos..end],
            );
            debug_assert_eq!(written, needed);
            if pos < first_iframe_end {
                first_ref_ea = (vob_bytes.len() / SECTOR_SIZE) as u32 - 1 - vobu_lbn;
            }
            // One pack can contain the tail of a picture and the start of another.
            while pos < end {
                let next = end.min(pictures[unit].end);
                pstd.push_video(scr_base, pictures[unit].dts, next - pos);
                pos = next;
                if pos == pictures[unit].end {
                    unit += 1;
                }
            }
            clock.advance_pack();
            first_video_pack = false;
        }

        // A held still can occupy many NAV intervals without a new coded
        // picture. Motion resumes with a new decode schedule, one picture
        // before the new interval, rather than at the old still's PTS.
        if use_timing
            && (gop_start == gop_end
                || (gop_end == gop_start + 1
                    && job.video_info.gops[gop_start].pictures.len() == 1
                    && vobu_e_ptm - vobu_s_ptm > 2 * vobu_duration))
        {
            previous_anchor_pts = None;
        }

        emit_subpictures(vobu_e_ptm, &mut vob_bytes, &mut clock, &mut pstd);

        // Flush any remaining audio frames belonging to this VOBU
        emit_due_audio(
            &mut vob_bytes,
            &mut clock,
            &mut pstd,
            &mut audio_cursors,
            &mut audio_synci,
            true,
            u64::MAX,
        );

        let last_sector = (vob_bytes.len() / SECTOR_SIZE) as u32 - 1;
        records.push(VobuRecord {
            lbn: vobu_lbn,
            vobu_ea: last_sector - vobu_lbn,
            first_ref_ea,
            cell_id,
            start_ptm: vobu_s_ptm as u32,
            end_ptm: vobu_e_ptm as u32,
            cell_elapsed_ticks: vobu_s_ptm - cell_start_ptm,
            scr_base: nav_scr_base as u32,
            audio_synci,
            subp_synci,
        });
        current_ptm = vobu_e_ptm;
    }

    // --- PASS 2: Patch every NV_PCK with exact VOBU_SRI, SYNCI, HLI, and elapsed time ---
    let frame_rate = match job.video_info.standard {
        VideoStandard::Ntsc => FrameRate::Ntsc2997,
        VideoStandard::Pal => FrameRate::Pal25,
    };

    for i in 0..records.len() {
        let rec = &records[i];
        let next_vobu = records
            .get(i + 1)
            .filter(|n| n.cell_id == rec.cell_id)
            .map_or(VOBU_SRI_NONE, |n| 0x8000_0000 | (n.lbn - rec.lbn));
        let prev_vobu = i
            .checked_sub(1)
            .and_then(|p| records.get(p))
            .filter(|p| p.cell_id == rec.cell_id)
            .map_or(VOBU_SRI_NONE, |p| 0x8000_0000 | (rec.lbn - p.lbn));

        let mut fwda = [VOBU_SRI_NONE; 19];
        for (slot, &delta_ticks) in SRI_OFFSETS_90KHZ.iter().enumerate() {
            let target_ptm = u64::from(rec.start_ptm) + delta_ticks;
            if let Some(target) = records[i + 1..]
                .iter()
                .take_while(|r| r.cell_id == rec.cell_id)
                .find(|r| u64::from(r.start_ptm) >= target_ptm)
            {
                fwda[slot] = 0x8000_0000 | (target.lbn - rec.lbn);
            }
        }

        let mut bwda = [VOBU_SRI_NONE; 19];
        for (slot, &delta_ticks) in SRI_OFFSETS_90KHZ.iter().rev().enumerate() {
            let target_ptm = u64::from(rec.start_ptm).saturating_sub(delta_ticks);
            if let Some(target) = records[..i]
                .iter()
                .rev()
                .take_while(|r| r.cell_id == rec.cell_id)
                .find(|r| u64::from(r.start_ptm) <= target_ptm)
            {
                bwda[slot] = 0x8000_0000 | (rec.lbn - target.lbn);
            }
        }

        let eltm = ticks_to_dvd_time(rec.cell_elapsed_ticks, frame_rate);
        let gop = vobu_groups[i].1;
        let active = if use_timing {
            highlights.get(i)
        } else {
            highlights[..highlights.partition_point(|h| h.gop <= gop)].last()
        };
        let hli = if let Some(h) = active {
            let mut copy = h.hli.clone();
            if copy.gi.hli_ss != 0 {
                // Preserve source time relative to the rebuilt VOBU, including indefinite end times.
                let origin = if use_timing {
                    rec.start_ptm
                } else {
                    records[vobu_groups
                        .partition_point(|&(_, start, _)| start < h.gop)
                        .min(i)]
                    .start_ptm
                };
                let delta = origin.wrapping_sub(h.source_ptm);
                copy.gi.hli_s_ptm = copy.gi.hli_s_ptm.wrapping_add(delta);
                for end in [&mut copy.gi.hli_e_ptm, &mut copy.gi.btn_se_e_ptm] {
                    if *end != u32::MAX {
                        *end = end.wrapping_add(delta);
                    }
                }
                if gop != h.gop {
                    copy.gi.hli_ss = 2;
                }
            }
            copy
        } else if let Some(base_hli) = &job.hli {
            let mut copy = base_hli.clone();
            if i > 0 {
                // HLI continuation (`hli_ss = 2`) keeps motion-menu buttons active across VOBUs
                copy.gi.hli_ss = 2;
            }
            copy
        } else {
            Hli::default()
        };

        let nav = NavPack {
            pack_header: PackHeader {
                scr_base: u64::from(rec.scr_base),
                scr_ext: 0,
                mux_rate: DVD_MUX_RATE,
                stuffing_len: 0,
            },
            pci: PciPacket {
                nv_pck_lbn: rec.lbn,
                vobu_cat: 0,
                vobu_uop_ctl: job.uop_ctl,
                vobu_s_ptm: rec.start_ptm,
                vobu_e_ptm: rec.end_ptm,
                vobu_se_e_ptm: rec.end_ptm,
                e_eltm: eltm,
                nsml_agli: [0; 9],
                hli,
            },
            dsi: DsiPacket {
                nv_pck_scr: rec.scr_base,
                nv_pck_lbn: rec.lbn,
                vobu_ea: rec.vobu_ea,
                vobu_1stref_ea: rec.first_ref_ea,
                vobu_2ndref_ea: 0,
                vobu_3rdref_ea: 0,
                vobu_vob_idn: job.vob_id,
                vobu_c_idn: rec.cell_id,
                c_eltm: eltm,
                sml_pbi: SmlPbi::default(),
                sml_agli: [SmlAgliEntry::default(); 9],
                next_video: if next_vobu == VOBU_SRI_NONE {
                    VOBU_SRI_NO_VIDEO
                } else {
                    next_vobu
                },
                fwda,
                next_vobu,
                prev_vobu,
                bwda,
                prev_video: if prev_vobu == VOBU_SRI_NONE {
                    VOBU_SRI_NO_VIDEO
                } else {
                    prev_vobu
                },
                audio_synci: rec.audio_synci,
                subp_synci: rec.subp_synci,
            },
        };

        let start = (rec.lbn as usize) * SECTOR_SIZE;
        vob_bytes[start..start + SECTOR_SIZE].copy_from_slice(&nav.serialize());
    }

    // Build C_ADT cell entries
    let mut cell_entries: Vec<CellAddrEntry> = Vec::new();
    for rec in &records {
        let end_sec = rec.lbn + rec.vobu_ea;
        if let Some(last) = cell_entries.last_mut()
            && last.cell_id == rec.cell_id
        {
            last.last_sector = end_sec;
            continue;
        }
        cell_entries.push(CellAddrEntry {
            vob_id: job.vob_id,
            cell_id: rec.cell_id,
            start_sector: rec.lbn,
            last_sector: end_sec,
        });
    }

    let vobu_sectors = records.iter().map(|r| r.lbn).collect();
    let pstd_stats = pstd.stats();
    if pstd_stats.underflow_count > 0 || pstd_stats.overflow_count > 0 {
        return Err(MuxError::PstdViolation {
            underflows: pstd_stats.underflow_count,
            overflows: pstd_stats.overflow_count,
        });
    }

    Ok(MuxOutput {
        duration_ticks: current_ptm - u64::from(job.initial_ptm),
        vob_bytes,
        vobu_sectors,
        cell_entries,
        pstd_stats,
    })
}

fn group_gops_into_vobus(
    gops: &[GopInfo],
    cell_starts: &[usize],
    highlights: &[MenuHighlight],
) -> Vec<(u8, usize, usize)> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut cell_idx = 0usize;

    while i < gops.len() {
        while cell_idx + 1 < cell_starts.len() && cell_starts[cell_idx + 1] <= i {
            cell_idx += 1;
        }
        let next_cell_gop = cell_starts.get(cell_idx + 1).copied().unwrap_or(gops.len());
        let cell_id = (cell_idx + 1) as u8;

        let start = i;
        let mut dur = gops[i].duration_ticks;
        i += 1;
        let next_highlight = highlights
            .get(highlights.partition_point(|h| h.gop <= start))
            .map_or(next_cell_gop, |h| h.gop.min(next_cell_gop));
        while i < next_highlight && dur + gops[i].duration_ticks <= MAX_VOBU_DURATION_TICKS {
            dur += gops[i].duration_ticks;
            i += 1;
        }
        out.push((cell_id, start, i));
    }
    out
}

struct VideoUnit {
    start: usize,
    picture: usize,
    end: usize,
    pts: u64,
    dts: u64,
}

// H.222.0 associates PES timestamps with the first picture start in the packet.
// Keep whole four-byte start codes together even when several pictures fit.
fn video_pack_extent(
    units: &[VideoUnit],
    pos: usize,
    first: bool,
) -> (usize, Option<(u64, Option<u64>)>) {
    let capacity = SECTOR_SIZE - 14 - 9 - 3 * usize::from(first);
    let mut end = units.last().unwrap().end.min(pos + capacity);
    let mut stamps = None;
    for u in units.iter().skip_while(|u| u.picture < pos) {
        if u.picture >= end {
            break;
        }
        if stamps.is_none() {
            let dts = (u.pts != u.dts).then_some(u.dts);
            let stamped_end = end.min(pos + capacity - if dts.is_some() { 10 } else { 5 });
            if u.picture + 4 > stamped_end {
                end = u.picture;
                break;
            }
            end = stamped_end;
            stamps = Some((u.pts, dts));
        } else if u.picture + 4 > end {
            end = u.picture;
            break;
        }
    }
    (end, stamps)
}

#[derive(Clone, Copy)]
struct AudioCursor {
    frame: usize,
    pts: u64,
    /// Bytes already emitted from this AC-3 syncframe.
    offset: usize,
}

// Pack header, PES header with PTS and DVD private-stream audio header.
const AC3_PACK_PAYLOAD: usize = SECTOR_SIZE - 14 - 9 - 5 - 4;

#[allow(clippy::too_many_arguments)]
fn emit_ac3_pack(
    track: &MuxAudioTrack<'_>,
    physical: u8,
    track_idx: usize,
    cursor: &mut AudioCursor,
    limit: u64,
    capacity: usize,
    out: &mut Vec<u8>,
    clock: &mut ScrClock,
    pstd: &mut PstdModel,
) {
    let AudioCursor {
        frame: frame_idx,
        pts,
        offset,
    } = cursor;
    let mut payload = Vec::with_capacity(capacity);
    let mut arrivals = Vec::new();
    let mut first_start = None;
    let mut starts = 0u8;
    while *frame_idx < track.info.frames.len() && *pts < limit && payload.len() < capacity {
        let frame = &track.info.frames[*frame_idx];
        if *offset == 0 {
            first_start.get_or_insert((payload.len() as u16 + 1, *pts));
            starts += 1;
        }
        let n = (frame.len - *offset).min(capacity - payload.len());
        let start = frame.offset + *offset;
        payload.extend_from_slice(&track.data[start..start + n]);
        arrivals.push((*pts, n));
        *offset += n;
        if *offset == frame.len {
            *offset = 0;
            *frame_idx += 1;
            *pts += u64::from(frame.duration_ticks);
        }
    }
    pstd.pace_audio(track_idx, clock, payload.len());
    let (scr_base, scr_ext) = clock.scr();
    let pointer = first_start.map_or(0, |(pointer, _)| pointer).to_be_bytes();
    let header = [0x80 + physical, starts, pointer[0], pointer[1]];
    write_pes_pack(
        out,
        PackHeader {
            scr_base,
            scr_ext,
            mux_rate: DVD_MUX_RATE,
            stuffing_len: 0,
        },
        0xbd,
        Some(&header),
        first_start.map(|(_, pts)| (pts, None)),
        None,
        &payload,
    );
    for (deadline, bytes) in arrivals {
        pstd.push_audio(track_idx, scr_base, deadline, bytes);
    }
    clock.advance_pack();
}

/// Writes a single 2048-byte MPEG-2 Program Stream Pack containing a PES packet + optional padding.
/// Returns the number of payload bytes consumed from `payload`.
fn write_pes_pack(
    out: &mut Vec<u8>,
    pack_hdr: PackHeader,
    stream_id: u8,
    substream_hdr: Option<&[u8]>,
    timestamps: Option<(u64, Option<u64>)>,
    pstd_buf: Option<(bool, u16)>,
    payload: &[u8],
) -> usize {
    let mut w = Writer::with_capacity(SECTOR_SIZE);
    pack_hdr.write(&mut w);

    // Compute PES header overhead
    let mut opt_len = 0usize;
    if let Some((_, dts)) = timestamps {
        opt_len += if dts.is_some() { 10 } else { 5 };
    }
    if pstd_buf.is_some() {
        opt_len += 3; // PES extension flag + P-STD buffer flag + 2-byte size
    }
    let sub_len = substream_hdr.map_or(0, <[u8]>::len);
    let pes_hdr_fixed = 6 + 3 + opt_len; // start_code(4) + len(2) + flags(3) + opt
    let max_payload = SECTOR_SIZE - w.len() - pes_hdr_fixed - sub_len;
    let take = payload.len().min(max_payload);

    let remaining_after = SECTOR_SIZE - w.len() - pes_hdr_fixed - sub_len - take;
    // If remaining gap is 1..=5 bytes, absorb into PES header stuffing bytes (0xFF);
    // if >= 6 bytes, emit a standard Padding Stream (0x000001BE) at the end of the pack.
    let stuffing = if remaining_after > 0 && remaining_after < 6 {
        remaining_after
    } else {
        0
    };

    let pes_packet_len = (3 + opt_len + stuffing + sub_len + take) as u16;
    w.write_bytes(&[0x00, 0x00, 0x01, stream_id]);
    w.write_u16(pes_packet_len);
    w.write_u8(0x80); // marker '10'
    let mut flags = 0u8;
    if let Some((_, dts)) = timestamps {
        flags |= if dts.is_some() { 0xc0 } else { 0x80 };
    }
    if pstd_buf.is_some() {
        flags |= 0x01;
    }
    w.write_u8(flags);
    w.write_u8((opt_len + stuffing) as u8);

    if let Some((pts, dts)) = timestamps {
        write_pts_5bytes(&mut w, if dts.is_some() { 3 } else { 2 }, pts);
        if let Some(dts) = dts {
            write_pts_5bytes(&mut w, 1, dts);
        }
    }
    if let Some((scale_1024, size)) = pstd_buf {
        w.write_u8(0x10); // P-STD_buffer_flag = 1
        let val = 0x4000 | (u16::from(scale_1024) << 13) | (size & 0x1FFF);
        w.write_u16(val);
    }
    for _ in 0..stuffing {
        w.write_u8(0xFF);
    }
    if let Some(sub) = substream_hdr {
        w.write_bytes(sub);
    }
    w.write_bytes(&payload[..take]);

    // Emit Padding Stream (0x000001BE) if >= 6 bytes remain in the 2048-byte pack
    let pad_rem = SECTOR_SIZE - w.len();
    if pad_rem >= 6 {
        w.write_bytes(&[0x00, 0x00, 0x01, 0xBE]);
        w.write_u16((pad_rem - 6) as u16);
        for _ in 0..(pad_rem - 6) {
            w.write_u8(0xFF);
        }
    }
    debug_assert_eq!(w.len(), SECTOR_SIZE);
    out.extend_from_slice(w.as_slice());
    take
}

fn write_pts_5bytes(w: &mut Writer, prefix_nibble: u8, pts: u64) {
    let b0 = (prefix_nibble << 4) | (((pts >> 29) as u8) & 0x0E) | 0x01;
    let b1 = ((pts >> 22) & 0xFF) as u8;
    let b2 = (((pts >> 14) as u8) & 0xFE) | 0x01;
    let b3 = ((pts >> 7) & 0xFF) as u8;
    let b4 = (((pts << 1) as u8) & 0xFE) | 0x01;
    w.write_bytes(&[b0, b1, b2, b3, b4]);
}

fn ticks_to_dvd_time(ticks: u64, frame_rate: FrameRate) -> DvdTime {
    let total_secs = ticks / 90_000;
    let rem_ticks = ticks % 90_000;
    let hours = ((total_secs / 3600) % 100) as u8;
    let minutes = ((total_secs / 60) % 60) as u8;
    let seconds = (total_secs % 60) as u8;
    let frames = match frame_rate {
        FrameRate::Pal25 => (rem_ticks / 3600).min(24) as u8,
        FrameRate::Ntsc2997 | FrameRate::Unknown(_) => (rem_ticks / 3003).min(29) as u8,
    };
    DvdTime {
        hours,
        minutes,
        seconds,
        frames,
        frame_rate,
    }
}
