//! Dual-Layer (`DVD-9`) Layer Break planner with 16-sector (32 KiB) ECC block alignment.

use quark_spec::ECC_BLOCK_SECTORS;

/// Single-layer DVD-5 maximum capacity in 2048-byte sectors (4.7 GB / 4.38 GiB).
pub const DVD5_MAX_SECTORS: u32 = 2_295_104;

/// Dual-layer DVD+R DL / DVD-R DL safe maximum Layer 0 capacity in 2048-byte sectors.
pub const DVD9_MAX_L0_SECTORS: u32 = 2_084_960;

/// Dual-layer track path direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackPath {
    /// Opposite Track Path (standard for DVD-Video dual-layer).
    Otp,
    /// Parallel Track Path.
    Ptp,
}

/// A candidate cell boundary for placing a DVD-9 Layer Break.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerBreakCandidate {
    /// Logical sector (LBA) of the cell *before* any pre-`VIDEO_TS` alignment padding.
    pub original_cell_lba: u32,
    /// Pre-`VIDEO_TS` padding sectors (`0..=15`) required to align this cell to a 16-sector ECC block.
    pub alignment_pad_sectors: u32,
    /// Final aligned Layer 0 sector count (always a multiple of 16, and `>= layer1_sectors`).
    pub layer0_sectors: u32,
    /// Resulting Layer 1 sector count (`total_sectors + pad - layer0_sectors`).
    pub layer1_sectors: u32,
}

/// Evaluates all candidate cell start LBAs and returns valid DVD-9 Layer Break positions
/// sorted by best layer balance (smallest `L0 - L1` difference first).
///
/// Enforces all DVD-9 optical mastering constraints:
/// 1. `layer0_sectors % 16 == 0` (32 KiB ECC block boundary)
/// 2. `layer0_sectors >= layer1_sectors` (OTP requirement)
/// 3. `layer0_sectors <= max_l0_sectors` (disc media limit)
pub fn plan_dvd9_layer_break(
    candidate_cell_lbas: &[u32],
    total_disc_sectors: u32,
    max_l0_sectors: u32,
) -> Vec<LayerBreakCandidate> {
    let mut valid = Vec::new();
    for &orig_lba in candidate_cell_lbas {
        let rem = orig_lba % ECC_BLOCK_SECTORS;
        let pad = if rem == 0 { 0 } else { ECC_BLOCK_SECTORS - rem };
        let l0 = orig_lba + pad;
        let total = total_disc_sectors + pad;
        if l0 > total || l0 > max_l0_sectors {
            continue;
        }
        let l1 = total - l0;
        if l0 < l1 {
            continue;
        }
        valid.push(LayerBreakCandidate {
            original_cell_lba: orig_lba,
            alignment_pad_sectors: pad,
            layer0_sectors: l0,
            layer1_sectors: l1,
        });
    }
    valid.sort_by_key(|c| c.layer0_sectors - c.layer1_sectors);
    valid
}
