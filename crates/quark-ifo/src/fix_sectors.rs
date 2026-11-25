//! `Get VTS Sectors` auto-repair utility for existing `VIDEO_TS` directories.

use std::fs;
use std::io;
use std::path::Path;

use quark_spec::ifo::{VmgIfo, VtsIfo};
use quark_spec::{ECC_BLOCK_SECTORS, SECTOR_SIZE};

/// Summary of sector pointer corrections applied to a `VIDEO_TS` directory.
#[derive(Debug, Default, Clone)]
pub struct FixSectorsReport {
    pub changes: Vec<String>,
    pub files_updated: usize,
}

/// Scans an existing `VIDEO_TS` directory, recalculates all VMG and VTS sector pointers
/// (`vmg_last_sector`, `vmgm_vobs_sector`, `TT_SRPT.vts_start_sector`, `vtsm_vobs_sector`,
/// `vtstt_vobs_sector`, `vts_last_sector`), writes updated `.IFO` files, and syncs `.BUP` backups.
pub fn fix_vts_sectors(path: &Path) -> io::Result<FixSectorsReport> {
    let dir = if path.join("VIDEO_TS.IFO").exists() {
        path.to_path_buf()
    } else {
        path.join("VIDEO_TS")
    };

    let mut report = FixSectorsReport::default();

    let vmg_ifo_path = dir.join("VIDEO_TS.IFO");
    let vmg_bytes = fs::read(&vmg_ifo_path)?;
    let mut vmg = VmgIfo::parse(&vmg_bytes).map_err(io::Error::other)?;

    let vmgi_sectors = (vmg_bytes.len() / SECTOR_SIZE) as u32;
    let vmg_vob_sectors = file_sectors(&dir.join("VIDEO_TS.VOB"));
    let vmg_bup_gap = ECC_BLOCK_SECTORS.saturating_sub(vmgi_sectors + vmg_vob_sectors);
    let new_vmgm_vobs = if vmg_vob_sectors > 0 { vmgi_sectors } else { 0 };
    let vmg_total = vmgi_sectors + vmg_vob_sectors + vmg_bup_gap + vmgi_sectors;
    let new_vmg_last = vmg_total - 1;

    let mut vmg_changed = false;
    if vmg.vmgm_vobs_sector != new_vmgm_vobs {
        report.changes.push(format!(
            "VIDEO_TS.IFO: vmgm_vobs_sector {} -> {new_vmgm_vobs}",
            vmg.vmgm_vobs_sector
        ));
        vmg.vmgm_vobs_sector = new_vmgm_vobs;
        vmg_changed = true;
    }
    if vmg.vmg_last_sector != new_vmg_last {
        report.changes.push(format!(
            "VIDEO_TS.IFO: vmg_last_sector {} -> {new_vmg_last}",
            vmg.vmg_last_sector
        ));
        vmg.vmg_last_sector = new_vmg_last;
        vmg_changed = true;
    }

    let mut running_sector = vmg_total;
    let mut vts_starts = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));

    for vts_nr in 1..=vmg.nr_of_title_sets {
        vts_starts.push(running_sector);
        let base = format!("VTS_{vts_nr:02}_0");
        let ifo_path = dir.join(format!("{base}.IFO"));
        let bup_path = dir.join(format!("{base}.BUP"));
        let raw = fs::read(&ifo_path)?;
        let mut vts = VtsIfo::parse(&raw).map_err(io::Error::other)?;

        let vtsi_sectors = (raw.len() / SECTOR_SIZE) as u32;
        let menu_sectors = file_sectors(&dir.join(format!("VTS_{vts_nr:02}_0.VOB")));
        let mut title_sectors = 0u32;
        for seg in 1..=9u8 {
            let s = file_sectors(&dir.join(format!("VTS_{vts_nr:02}_{seg}.VOB")));
            if s == 0 {
                break;
            }
            title_sectors += s;
        }
        let bup_gap = ECC_BLOCK_SECTORS.saturating_sub(vtsi_sectors + menu_sectors + title_sectors);
        let new_vtsm = if menu_sectors > 0 { vtsi_sectors } else { 0 };
        let new_vtstt = vtsi_sectors + menu_sectors;
        let vts_total = vtsi_sectors + menu_sectors + title_sectors + bup_gap + vtsi_sectors;
        let new_vts_last = vts_total - 1;

        let mut vts_changed = false;
        if vts.vtsm_vobs_sector != new_vtsm {
            report.changes.push(format!(
                "{base}.IFO: vtsm_vobs_sector {} -> {new_vtsm}",
                vts.vtsm_vobs_sector
            ));
            vts.vtsm_vobs_sector = new_vtsm;
            vts_changed = true;
        }
        if vts.vtstt_vobs_sector != new_vtstt {
            report.changes.push(format!(
                "{base}.IFO: vtstt_vobs_sector {} -> {new_vtstt}",
                vts.vtstt_vobs_sector
            ));
            vts.vtstt_vobs_sector = new_vtstt;
            vts_changed = true;
        }
        if vts.vts_last_sector != new_vts_last {
            report.changes.push(format!(
                "{base}.IFO: vts_last_sector {} -> {new_vts_last}",
                vts.vts_last_sector
            ));
            vts.vts_last_sector = new_vts_last;
            vts_changed = true;
        }

        let bup_mismatch = !fs::read(&bup_path).is_ok_and(|b| b == raw);
        if vts_changed || bup_mismatch {
            let patched = vts.serialize().map_err(io::Error::other)?;
            fs::write(&ifo_path, &patched)?;
            fs::write(&bup_path, &patched)?;
            report.files_updated += 2;
        }

        running_sector += vts_total;
    }

    for (idx, title) in vmg.titles.iter_mut().enumerate() {
        if let Some(&expected) = vts_starts.get(usize::from(title.vts_nr.saturating_sub(1)))
            && title.vts_start_sector != expected
        {
            report.changes.push(format!(
                "VIDEO_TS.IFO/TT_SRPT[{}]: vts_start_sector {} -> {expected}",
                idx + 1,
                title.vts_start_sector
            ));
            title.vts_start_sector = expected;
            vmg_changed = true;
        }
    }

    let vmg_bup_path = dir.join("VIDEO_TS.BUP");
    let vmg_bup_mismatch = !fs::read(&vmg_bup_path).is_ok_and(|b| b == vmg_bytes);
    if vmg_changed || vmg_bup_mismatch {
        let patched = vmg.serialize().map_err(io::Error::other)?;
        fs::write(&vmg_ifo_path, &patched)?;
        fs::write(&vmg_bup_path, &patched)?;
        report.files_updated += 2;
    }

    Ok(report)
}

fn file_sectors(path: &Path) -> u32 {
    fs::metadata(path).map_or(0, |m| (m.len() / (SECTOR_SIZE as u64)) as u32)
}
