//! Buttons Over Video (BOV) time-segmented `HLI` injection.
//!
//! Reference: `docs/nav_notes.txt` (lines 180-209) and `docs/Presentation Control Information (PCI) Packet Layout.html`.

use quark_spec::SECTOR_SIZE;
use quark_spec::vob::{Hli, NavPack};

use crate::{MuxError, MuxResult, MuxSpuEvent};

/// A single time-bounded interactive highlight interval inside a Title VOB.
#[derive(Debug, Clone)]
pub struct BovInterval {
    /// Highlight start PTS (`hli_s_ptm`), matching the associated SPU packet's PTS.
    pub start_ptm: u32,
    /// Button selection end PTS (`btn_sl_e_ptm`), must satisfy `start_ptm < select_end_ptm <= end_ptm`.
    pub select_end_ptm: u32,
    /// Highlight end PTS (`hli_e_ptm`).
    pub end_ptm: u32,
    /// Active button layout, color schemes, routing, and VM commands for this interval.
    pub hli: Hli,
    /// Subpicture stream index (`0..=31`) carrying the forced BOV graphic.
    pub spu_stream_idx: u8,
    /// Pre-encoded SPU packet bytes (`ForceStartDisplay`).
    pub spu_packet: Vec<u8>,
}

/// Collection of non-overlapping BOV intervals attached to a Title VOB.
#[derive(Debug, Default, Clone)]
pub struct BovTrack {
    pub intervals: Vec<BovInterval>,
}

impl BovTrack {
    /// Validates DVD-Video BOV timing invariants (`start_ptm < select_end_ptm <= end_ptm`,
    /// non-overlapping chronological order).
    pub fn validate(&self) -> MuxResult<()> {
        let mut prev_end = 0u32;
        for (idx, iv) in self.intervals.iter().enumerate() {
            if !(iv.start_ptm < iv.select_end_ptm && iv.select_end_ptm <= iv.end_ptm) {
                return Err(MuxError::InvalidInput(format!(
                    "BOV interval {idx} violates hli_s_ptm < btn_sl_e_ptm <= hli_e_ptm"
                )));
            }
            if idx > 0 && iv.start_ptm < prev_end {
                return Err(MuxError::InvalidInput(format!(
                    "BOV interval {idx} overlaps previous interval (start {} < prev end {prev_end})",
                    iv.start_ptm
                )));
            }
            prev_end = iv.end_ptm;
        }
        Ok(())
    }

    /// Converts all BOV interval graphics into timed `MuxSpuEvent`s ready for `MuxJob::spu_events`.
    pub fn to_spu_events(&self, initial_ptm: u32) -> Vec<MuxSpuEvent> {
        self.intervals
            .iter()
            .filter(|iv| !iv.spu_packet.is_empty())
            .map(|iv| MuxSpuEvent {
                stream_idx: iv.spu_stream_idx,
                pts_offset_ticks: u64::from(iv.start_ptm.saturating_sub(initial_ptm)),
                packet: iv.spu_packet.clone(),
            })
            .collect()
    }
}

/// Injects time-segmented `HLI` tables (`hli_ss = 1` on interval start, `hli_ss = 2` on continuation
/// VOBUs, `hli_ss = 0` outside intervals) into every `NV_PCK` of an existing Title VOB.
pub fn inject_bov_into_vob(vob_bytes: &mut [u8], track: &BovTrack) -> MuxResult<usize> {
    track.validate()?;
    if !vob_bytes.len().is_multiple_of(SECTOR_SIZE) {
        return Err(MuxError::InvalidInput(
            "VOB byte length must be a multiple of 2048 bytes".to_string(),
        ));
    }

    let mut active_interval_idx: Option<usize> = None;
    let mut patched_nav_packs = 0usize;

    let (sectors, _) = vob_bytes.as_chunks_mut::<SECTOR_SIZE>();
    for sector in sectors {
        if !NavPack::is_nav_pack(sector) {
            continue;
        }
        let mut nav = NavPack::parse(sector)?;
        let vobu_start = nav.pci.vobu_s_ptm;
        let vobu_end = nav.pci.vobu_e_ptm;

        let matched = track
            .intervals
            .iter()
            .enumerate()
            .find(|(_, iv)| iv.start_ptm < vobu_end && iv.end_ptm > vobu_start);

        if let Some((iv_idx, iv)) = matched {
            let mut hli = iv.hli.clone();
            hli.gi.hli_ss = if active_interval_idx == Some(iv_idx) {
                2 // continuation VOBU inside same BOV interval
            } else {
                1 // new BOV highlight interval
            };
            hli.gi.hli_s_ptm = iv.start_ptm;
            hli.gi.hli_e_ptm = iv.end_ptm;
            hli.gi.btn_se_e_ptm = iv.select_end_ptm;
            nav.pci.hli = hli;
            active_interval_idx = Some(iv_idx);
            patched_nav_packs += 1;
        } else {
            nav.pci.hli = Hli::default();
            active_interval_idx = None;
        }

        let rebuilt = nav.serialize();
        sector.copy_from_slice(&rebuilt);
    }

    Ok(patched_nav_packs)
}
