//! DVD-Video structural, VOB/NV_PCK, HLI menu, button-accessibility, and deep VM verifier.
//!
//! Incorporates DVD-Video Book Part 3 compliance rules alongside battle-tested hardware-player
//! verification checks inspired by PgcEdit's verifier (`pgcedit/lib/verifier.tcl`).

pub mod report;
pub mod rules;
mod video_replay;

pub use report::{Diagnostic, PstdAnalysis, PstdTelemetryPoint, Severity, VerificationReport};
pub use rules::{RULES, RuleCategory, RuleMeta, rule_by_code};

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::Path;

use quark_fs::reader::IsoReader;
use quark_spec::ifo::{CellAddrTable, PgciUt, Pgcit, VmgIfo, VobuAddrMap, VtsIfo};
use quark_spec::pgc::Pgc;
use quark_spec::vm::VmCommand;
use quark_spec::vob::{DVD_MUX_RATE, NavPack, VOBU_SRI_NONE};
use quark_spec::{MAX_PGC_COMMANDS, MAX_TITLE_COUNT, MAX_VOB_FILE_SIZE, SECTOR_SIZE};
use quark_vm::isa::{Instruction, JumpCallOp, LinkOp, LinkSubOp, SetSystemOp, decode};

/// DVD-Video execution domain for VM command legality checking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmDomain {
    FirstPlay,
    Vmgm,
    Vtsm,
    VtsTitle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CmdArea {
    Pre,
    Post,
    Cell,
    Button,
}

#[derive(Debug, Clone, Copy)]
struct PgcVerifyCtx<'a> {
    domain: VmDomain,
    pgc_index: u16,
    num_pgcs_in_domain: u16,
    max_audio_streams: usize,
    max_subp_streams: usize,
    vmg: &'a VmgIfo,
    title_pgc_ttns: Option<&'a [u8]>,
}

/// Verifies a `VIDEO_TS` directory, parent disc directory, or `.iso`/`.img` disc image.
pub fn verify_video_ts(path: &Path) -> VerificationReport {
    if path.is_file()
        && path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("iso") || e.eq_ignore_ascii_case("img"))
    {
        return verify_iso_image(path);
    }

    let mut report = VerificationReport::default();
    let dir = if path.join("VIDEO_TS.IFO").exists() {
        path.to_path_buf()
    } else if path.join("VIDEO_TS").join("VIDEO_TS.IFO").exists() {
        path.join("VIDEO_TS")
    } else {
        report.push(
            Severity::Error,
            "DVD-FS-001",
            path.display().to_string(),
            "VIDEO_TS.IFO not found",
        );
        return report;
    };

    // 1. Verify VIDEO_TS.IFO and VIDEO_TS.BUP
    let vmg_ifo_path = dir.join("VIDEO_TS.IFO");
    let vmg_bup_path = dir.join("VIDEO_TS.BUP");
    let Ok(vmg_bytes) = fs::read(&vmg_ifo_path) else {
        report.push(
            Severity::Error,
            "DVD-FS-002",
            "VIDEO_TS.IFO",
            "failed to read VIDEO_TS.IFO",
        );
        return report;
    };
    check_sector_multiple(&vmg_bytes, "VIDEO_TS.IFO", &mut report);
    check_bup_match(&vmg_bytes, &vmg_bup_path, "VIDEO_TS", &mut report);

    let vmg = match VmgIfo::parse(&vmg_bytes) {
        Ok(v) => v,
        Err(e) => {
            report.push(
                Severity::Error,
                "DVD-IFO-001",
                "VIDEO_TS.IFO",
                format!("failed to parse VMG IFO: {e}"),
            );
            return report;
        }
    };

    if vmg.titles.len() > usize::from(MAX_TITLE_COUNT) {
        report.push(
            Severity::Error,
            "DVD-IFO-003",
            "VIDEO_TS.IFO/TT_SRPT",
            format!(
                "title count {} exceeds DVD-Video maximum of {MAX_TITLE_COUNT}",
                vmg.titles.len()
            ),
        );
    }

    // Verify FP_PGC
    verify_pgc(
        &vmg.first_play_pgc,
        PgcVerifyCtx {
            domain: VmDomain::FirstPlay,
            pgc_index: 0,
            num_pgcs_in_domain: 0,
            max_audio_streams: 0,
            max_subp_streams: 0,
            vmg: &vmg,
            title_pgc_ttns: None,
        },
        "VIDEO_TS.IFO/FP_PGC",
        &mut report,
    );

    // Verify VMGM_PGCI_UT
    if let Some(ut) = &vmg.vmgm_pgci_ut {
        verify_pgci_ut(
            ut,
            VmDomain::Vmgm,
            usize::from(vmg.vmgm_audio_attr.is_some()),
            usize::from(vmg.vmgm_subp_attr.is_some()),
            &vmg,
            "VIDEO_TS.IFO/VMGM",
            &mut report,
        );
    }

    // Verify optional VIDEO_TS.VOB
    let vmg_vob_path = dir.join("VIDEO_TS.VOB");
    if vmg_vob_path.exists() {
        verify_vob_set(
            &[vmg_vob_path],
            vmg.vmgm_vobu_admap.as_ref(),
            vmg.vmgm_c_adt.as_ref(),
            VmDomain::Vmgm,
            &vmg,
            "VIDEO_TS.VOB",
            &mut report,
        );
    } else if vmg.vmgm_vobs_sector != 0 {
        report.push(
            Severity::Error,
            "DVD-VOB-000",
            "VIDEO_TS.IFO",
            "VMGM_VOBS pointer is non-zero but VIDEO_TS.VOB does not exist",
        );
    }

    // 2. Verify each VTS (01..=nr_of_title_sets)
    let mut parsed_vts: Vec<Option<VtsIfo>> = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
    for vts_nr in 1..=vmg.nr_of_title_sets {
        let base = format!("VTS_{vts_nr:02}_0");
        let ifo_path = dir.join(format!("{base}.IFO"));
        let bup_path = dir.join(format!("{base}.BUP"));

        let Ok(vts_bytes) = fs::read(&ifo_path) else {
            report.push(
                Severity::Error,
                "DVD-FS-003",
                format!("{base}.IFO"),
                "missing VTS IFO file",
            );
            parsed_vts.push(None);
            continue;
        };
        check_sector_multiple(&vts_bytes, &format!("{base}.IFO"), &mut report);
        check_bup_match(&vts_bytes, &bup_path, &base, &mut report);

        let vts = match VtsIfo::parse(&vts_bytes) {
            Ok(v) => v,
            Err(e) => {
                report.push(
                    Severity::Error,
                    "DVD-IFO-002",
                    format!("{base}.IFO"),
                    format!("failed to parse VTS IFO: {e}"),
                );
                parsed_vts.push(None);
                continue;
            }
        };

        // Verify VTS_PTT_SRPT references valid PGCs & Programs
        for (tt_idx, ptts) in vts.ptt_srpt.titles.iter().enumerate() {
            for (ptt_idx, ptt) in ptts.iter().enumerate() {
                let Some(entry) = vts
                    .pgcit
                    .entries
                    .get(usize::from(ptt.pgcn).saturating_sub(1))
                else {
                    report.push(
                        Severity::Error,
                        "DVD-IFO-007",
                        format!("{base}.IFO/PTT_SRPT"),
                        format!(
                            "title {} chapter {} references invalid PGCN {}",
                            tt_idx + 1,
                            ptt_idx + 1,
                            ptt.pgcn
                        ),
                    );
                    continue;
                };
                if ptt.pgn == 0 || usize::from(ptt.pgn) > entry.pgc.program_map.len() {
                    report.push(
                        Severity::Error,
                        "DVD-IFO-008",
                        format!("{base}.IFO/PTT_SRPT"),
                        format!(
                            "title {} chapter {} references invalid PGN {} (PGC {} has {} programs)",
                            tt_idx + 1,
                            ptt_idx + 1,
                            ptt.pgn,
                            ptt.pgcn,
                            entry.pgc.program_map.len()
                        ),
                    );
                }
            }
        }

        // Verify VTSM_PGCI_UT
        if let Some(ut) = &vts.vtsm_pgci_ut {
            verify_pgci_ut(
                ut,
                VmDomain::Vtsm,
                usize::from(vts.vtsm_audio_attr.is_some()),
                usize::from(vts.vtsm_subp_attr.is_some()),
                &vmg,
                &format!("{base}.IFO/VTSM"),
                &mut report,
            );
        }

        // Verify VTS_PGCIT
        let ttns: Vec<u8> = vts
            .pgcit
            .entries
            .iter()
            .map(quark_spec::ifo::PgcEntry::title_nr)
            .collect();
        verify_pgcit(
            &vts.pgcit,
            VmDomain::VtsTitle,
            vts.vts_audio_attrs.len(),
            vts.vts_subp_attrs.len(),
            &vmg,
            Some(&ttns),
            &format!("{base}.IFO/VTS_PGCIT"),
            &mut report,
        );

        // Verify optional VTS_xx_0.VOB (menu VOB)
        let menu_vob_path = dir.join(format!("VTS_{vts_nr:02}_0.VOB"));
        if menu_vob_path.exists() {
            verify_vob_set(
                &[menu_vob_path],
                vts.vtsm_vobu_admap.as_ref(),
                vts.vtsm_c_adt.as_ref(),
                VmDomain::Vtsm,
                &vmg,
                &format!("VTS_{vts_nr:02}_0.VOB"),
                &mut report,
            );
        } else if vts.vtsm_vobs_sector != 0 {
            report.push(
                Severity::Error,
                "DVD-VOB-000",
                format!("{base}.IFO"),
                "VTSM_VOBS pointer is non-zero but menu VOB file is missing",
            );
        }

        // Verify Title VOBs: VTS_xx_1.VOB .. VTS_xx_9.VOB
        let mut title_vobs = Vec::new();
        for seg in 1..=9u8 {
            let p = dir.join(format!("VTS_{vts_nr:02}_{seg}.VOB"));
            if p.exists() {
                title_vobs.push(p);
            } else {
                break;
            }
        }
        if title_vobs.is_empty() {
            report.push(
                Severity::Error,
                "DVD-VOB-000",
                format!("VTS_{vts_nr:02}_1.VOB"),
                "missing title VOB file",
            );
        } else {
            verify_vob_set(
                &title_vobs,
                Some(&vts.vts_vobu_admap),
                Some(&vts.vts_c_adt),
                VmDomain::VtsTitle,
                &vmg,
                &format!("VTS_{vts_nr:02}_1..N.VOB"),
                &mut report,
            );
        }

        parsed_vts.push(Some(vts));
    }

    // 3. Cross-check TT_SRPT against parsed VTS tables
    for (idx, title) in vmg.titles.iter().enumerate() {
        let loc = format!("VIDEO_TS.IFO/TT_SRPT[{}]", idx + 1);
        if title.vts_nr == 0 || u16::from(title.vts_nr) > vmg.nr_of_title_sets {
            report.push(
                Severity::Error,
                "DVD-IFO-004",
                loc,
                format!(
                    "title references out-of-range VTS {} (disc has {})",
                    title.vts_nr, vmg.nr_of_title_sets
                ),
            );
            continue;
        }
        if let Some(Some(vts)) = parsed_vts.get(usize::from(title.vts_nr - 1)) {
            let vts_tt_idx = usize::from(title.vts_title_nr).saturating_sub(1);
            match vts.ptt_srpt.titles.get(vts_tt_idx) {
                None => report.push(
                    Severity::Error,
                    "DVD-IFO-005",
                    loc,
                    format!(
                        "VTS {} does not contain VTS title {}",
                        title.vts_nr, title.vts_title_nr
                    ),
                ),
                Some(ptts) if ptts.len() != usize::from(title.nr_of_ptts) => report.push(
                    Severity::Warning,
                    "DVD-IFO-006",
                    loc,
                    format!(
                        "TT_SRPT declares {} PTTs, but VTS_{:02}_0.IFO has {}",
                        title.nr_of_ptts,
                        title.vts_nr,
                        ptts.len()
                    ),
                ),
                _ => {}
            }
        }
    }

    report
}

/// Streaming verification of an `.iso` / `.img` DVD-Video disc image without loading VOBs into RAM.
pub fn verify_iso_image(path: &Path) -> VerificationReport {
    verify_iso_image_mode(path, false)
}

/// Optionally performs full MPEG pack and P-STD verification on the image payloads.
pub fn verify_iso_image_mode(path: &Path, deep: bool) -> VerificationReport {
    let mut report = VerificationReport::default();
    let mut iso = match IsoReader::open(path) {
        Ok(r) => r,
        Err(e) => {
            report.push(
                Severity::Error,
                "DVD-ISO-001",
                path.display().to_string(),
                format!("failed to open ISO image: {e}"),
            );
            return report;
        }
    };

    if !iso.has_udf_vrs {
        report.push(
            Severity::Warning,
            "DVD-ISO-002",
            "ISO/VRS",
            "missing UDF 1.02 NSR02 Volume Recognition Sequence",
        );
    }
    if !iso.has_udf_avdp {
        report.push(
            Severity::Warning,
            "DVD-ISO-003",
            "ISO/AVDP@256",
            "missing UDF Anchor Volume Descriptor Pointer at sector 256",
        );
    }

    let Ok(vmg_bytes) = iso.read_file("VIDEO_TS.IFO") else {
        report.push(
            Severity::Error,
            "DVD-FS-001",
            "VIDEO_TS.IFO",
            "VIDEO_TS.IFO missing in ISO",
        );
        return report;
    };
    check_sector_multiple(&vmg_bytes, "VIDEO_TS.IFO", &mut report);
    match iso.read_file("VIDEO_TS.BUP") {
        Err(_) => report.push(
            Severity::Error,
            "DVD-IFO-010",
            "VIDEO_TS.BUP",
            "missing BUP backup file in ISO",
        ),
        Ok(bup) if bup != vmg_bytes => report.push(
            Severity::Error,
            "DVD-IFO-011",
            "VIDEO_TS.BUP",
            "BUP file does not match VIDEO_TS.IFO byte-for-byte",
        ),
        Ok(_) => {}
    }

    let vmg = match VmgIfo::parse(&vmg_bytes) {
        Ok(v) => v,
        Err(e) => {
            report.push(
                Severity::Error,
                "DVD-IFO-001",
                "VIDEO_TS.IFO",
                format!("failed to parse VMG IFO: {e}"),
            );
            return report;
        }
    };

    verify_pgc(
        &vmg.first_play_pgc,
        PgcVerifyCtx {
            domain: VmDomain::FirstPlay,
            pgc_index: 0,
            num_pgcs_in_domain: 0,
            max_audio_streams: 0,
            max_subp_streams: 0,
            vmg: &vmg,
            title_pgc_ttns: None,
        },
        "VIDEO_TS.IFO/FP_PGC",
        &mut report,
    );

    if let Some(ut) = &vmg.vmgm_pgci_ut {
        verify_pgci_ut(
            ut,
            VmDomain::Vmgm,
            usize::from(vmg.vmgm_audio_attr.is_some()),
            usize::from(vmg.vmgm_subp_attr.is_some()),
            &vmg,
            "VIDEO_TS.IFO/VMGM",
            &mut report,
        );
    }

    for (idx, title) in vmg.titles.iter().enumerate() {
        let name = format!("VTS_{:02}_0.IFO", title.vts_nr);
        let actual = iso
            .find_file(&name)
            .and_then(|entry| entry.lba.checked_sub(iso.find_file("VIDEO_TS.IFO")?.lba));
        if actual != Some(title.vts_start_sector) {
            report.push(
                Severity::Error,
                "DVD-ISO-004",
                format!("TT_SRPT[{}]", idx + 1),
                format!(
                    "title-set sector {} disagrees with {name} extent {actual:?}",
                    title.vts_start_sector
                ),
            );
        }
    }
    if iso.find_file("VIDEO_TS.VOB").is_some() {
        verify_iso_vob_set(
            deep,
            &mut iso,
            &["VIDEO_TS.VOB".to_string()],
            vmg.vmgm_vobu_admap.as_ref(),
            vmg.vmgm_c_adt.as_ref(),
            VmDomain::Vmgm,
            &vmg,
            "VIDEO_TS.VOB",
            &mut report,
        );
    }

    for vts_nr in 1..=vmg.nr_of_title_sets {
        let base = format!("VTS_{vts_nr:02}_0");
        let ifo_name = format!("{base}.IFO");
        let bup_name = format!("{base}.BUP");
        let Ok(vts_bytes) = iso.read_file(&ifo_name) else {
            report.push(
                Severity::Error,
                "DVD-FS-003",
                &ifo_name,
                "missing VTS IFO file in ISO",
            );
            continue;
        };
        check_sector_multiple(&vts_bytes, &ifo_name, &mut report);
        match iso.read_file(&bup_name) {
            Err(_) => report.push(
                Severity::Error,
                "DVD-IFO-010",
                &bup_name,
                "missing BUP backup file in ISO",
            ),
            Ok(bup) if bup != vts_bytes => report.push(
                Severity::Error,
                "DVD-IFO-011",
                &bup_name,
                "BUP file does not match VTS IFO byte-for-byte",
            ),
            Ok(_) => {}
        }

        let vts = match VtsIfo::parse(&vts_bytes) {
            Ok(v) => v,
            Err(e) => {
                report.push(
                    Severity::Error,
                    "DVD-IFO-002",
                    &ifo_name,
                    format!("failed to parse VTS IFO: {e}"),
                );
                continue;
            }
        };

        if let Some(ut) = &vts.vtsm_pgci_ut {
            verify_pgci_ut(
                ut,
                VmDomain::Vtsm,
                usize::from(vts.vtsm_audio_attr.is_some()),
                usize::from(vts.vtsm_subp_attr.is_some()),
                &vmg,
                &format!("{ifo_name}/VTSM"),
                &mut report,
            );
        }

        let ttns: Vec<u8> = vts
            .pgcit
            .entries
            .iter()
            .map(quark_spec::ifo::PgcEntry::title_nr)
            .collect();
        verify_pgcit(
            &vts.pgcit,
            VmDomain::VtsTitle,
            vts.vts_audio_attrs.len(),
            vts.vts_subp_attrs.len(),
            &vmg,
            Some(&ttns),
            &format!("{ifo_name}/VTS_PGCIT"),
            &mut report,
        );

        let menu_vob = format!("VTS_{vts_nr:02}_0.VOB");
        if iso.find_file(&menu_vob).is_some() {
            verify_iso_vob_set(
                deep,
                &mut iso,
                std::slice::from_ref(&menu_vob),
                vts.vtsm_vobu_admap.as_ref(),
                vts.vtsm_c_adt.as_ref(),
                VmDomain::Vtsm,
                &vmg,
                &menu_vob,
                &mut report,
            );
        }

        let mut title_vobs = Vec::new();
        for seg in 1..=9u8 {
            let name = format!("VTS_{vts_nr:02}_{seg}.VOB");
            if iso.find_file(&name).is_some() {
                title_vobs.push(name);
            } else {
                break;
            }
        }
        if !title_vobs.is_empty() {
            verify_iso_vob_set(
                deep,
                &mut iso,
                &title_vobs,
                Some(&vts.vts_vobu_admap),
                Some(&vts.vts_c_adt),
                VmDomain::VtsTitle,
                &vmg,
                &format!("VTS_{vts_nr:02}_1..N.VOB"),
                &mut report,
            );
        }
    }

    report
}

#[allow(clippy::too_many_arguments)]
fn verify_iso_vob_set(
    deep: bool,
    iso: &mut IsoReader,
    vob_names: &[String],
    admap: Option<&VobuAddrMap>,
    c_adt: Option<&CellAddrTable>,
    domain: VmDomain,
    vmg: &VmgIfo,
    label: &str,
    report: &mut VerificationReport,
) {
    let mut total_sectors = 0u32;
    for name in vob_names {
        if let Some(e) = iso.find_file(name) {
            if u64::from(e.size) > MAX_VOB_FILE_SIZE {
                report.push(
                    Severity::Error,
                    "DVD-FS-006",
                    name,
                    format!("VOB size {} exceeds DVD-Video 1 GiB limit", e.size),
                );
            }
            total_sectors += e.size / (SECTOR_SIZE as u32);
        }
    }

    if deep {
        match iso.vob_sectors(vob_names) {
            Ok(iter) => verify_sector_iter(iter, total_sectors as usize, label, report),
            Err(e) => report.push(Severity::Error, "DVD-FS-005", label, e.to_string()),
        }
    }
    // Spot-check C_ADT cell entry NV_PCKs + menu VOB HLI tables (instant even on 8 GB DVD-9!)
    if let Some(table) = c_adt {
        for cell in &table.cells {
            let loc = format!("{label}/Cell(vob={},cell={})", cell.vob_id, cell.cell_id);
            match iso
                .read_vob_sector(vob_names, cell.start_sector)
                .ok()
                .and_then(|s| NavPack::parse(&s).ok())
            {
                None => report.push(
                    Severity::Error,
                    "DVD-VOB-007",
                    loc,
                    format!(
                        "C_ADT start_sector {} is not a valid NV_PCK",
                        cell.start_sector
                    ),
                ),
                Some(nav) => {
                    if nav.dsi.vobu_vob_idn != cell.vob_id || nav.dsi.vobu_c_idn != cell.cell_id {
                        report.push(
                            Severity::Error,
                            "DVD-VOB-007",
                            &loc,
                            format!(
                                "NV_PCK reports (vob={}, cell={}), expected (vob={}, cell={})",
                                nav.dsi.vobu_vob_idn, nav.dsi.vobu_c_idn, cell.vob_id, cell.cell_id
                            ),
                        );
                    }
                    if nav.pci.hli.gi.hli_ss == 1 {
                        verify_hli(&nav.pci.hli, domain, vmg, &loc, report);
                    }
                }
            }
        }
    }

    // Verify first and last VOBU_ADMAP entries are valid NV_PCKs within bounds
    if let Some(map) = admap {
        for &sec in map
            .vobu_start_sectors
            .first()
            .into_iter()
            .chain(map.vobu_start_sectors.last())
        {
            if sec >= total_sectors {
                report.push(
                    Severity::Error,
                    "DVD-VOB-001",
                    format!("{label}/VOBU@LBN={sec}"),
                    format!("VOBU_ADMAP sector {sec} exceeds VOB size ({total_sectors} sectors)"),
                );
            } else if !iso
                .read_vob_sector(vob_names, sec)
                .is_ok_and(|s| NavPack::is_nav_pack(&s))
            {
                report.push(
                    Severity::Error,
                    "DVD-VOB-001",
                    format!("{label}/VOBU@LBN={sec}"),
                    format!("sector {sec} in VOBU_ADMAP is not a valid NV_PCK"),
                );
            }
        }
    }
}

fn check_sector_multiple(data: &[u8], label: &str, report: &mut VerificationReport) {
    if data.is_empty() || !data.len().is_multiple_of(SECTOR_SIZE) {
        report.push(
            Severity::Error,
            "DVD-FS-004",
            label,
            format!(
                "file size {} is not a non-zero multiple of {SECTOR_SIZE} bytes",
                data.len()
            ),
        );
    }
}

fn check_bup_match(
    ifo_bytes: &[u8],
    bup_path: &Path,
    base_name: &str,
    report: &mut VerificationReport,
) {
    let bup_label = format!("{base_name}.BUP");
    match fs::read(bup_path) {
        Err(_) => report.push(
            Severity::Error,
            "DVD-IFO-010",
            bup_label,
            "missing BUP backup file",
        ),
        Ok(bup_bytes) => {
            if bup_bytes != ifo_bytes {
                report.push(
                    Severity::Error,
                    "DVD-IFO-011",
                    bup_label,
                    "BUP file does not match IFO file byte-for-byte",
                );
            }
        }
    }
}

fn verify_pgci_ut(
    ut: &PgciUt,
    domain: VmDomain,
    max_audio: usize,
    max_subp: usize,
    vmg: &VmgIfo,
    prefix: &str,
    report: &mut VerificationReport,
) {
    let mut seen_langs: HashSet<[u8; 2]> = HashSet::new();
    for (lu_idx, lu) in ut.units.iter().enumerate() {
        let lang = String::from_utf8_lossy(&lu.language_code);
        let loc = format!("{prefix}/LU[{lu_idx}:{lang}]");
        if !seen_langs.insert(lu.language_code) {
            report.push(
                Severity::Error,
                "DVD-LU-001",
                &loc,
                format!("duplicate language unit `{lang}` in {domain:?}"),
            );
        }

        // Verify entry menu types inside LU (PgcEdit verify_lu / verify_menu_entry_type)
        let mut seen_entry_types: HashSet<u8> = HashSet::new();
        for (p_idx, entry) in lu.pgcit.entries.iter().enumerate() {
            if entry.is_entry_pgc() {
                let mid = entry.menu_id();
                let eloc = format!("{loc}/PGC[{}]", p_idx + 1);
                if domain == VmDomain::Vtsm && mid == 2 {
                    report.push(
                        Severity::Error,
                        "DVD-LU-002",
                        &eloc,
                        "illegal Title Menu (id=2) entry PGC in VTSM domain",
                    );
                } else if domain == VmDomain::Vmgm && (3..=7).contains(&mid) {
                    report.push(
                        Severity::Error,
                        "DVD-LU-002",
                        &eloc,
                        format!("illegal VTSM menu type (id={mid}) in VMGM domain"),
                    );
                }
                if !seen_entry_types.insert(mid) {
                    report.push(
                        Severity::Error,
                        "DVD-LU-003",
                        &eloc,
                        format!("duplicate entry menu type id={mid} in same LU"),
                    );
                }
            }
        }
        if domain == VmDomain::Vtsm && seen_entry_types.is_empty() {
            report.push(
                Severity::Error,
                "DVD-LU-004",
                &loc,
                "VTSM language unit has no entry menu PGC (cannot be called)",
            );
        }

        verify_pgcit(
            &lu.pgcit, domain, max_audio, max_subp, vmg, None, &loc, report,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn verify_pgcit(
    pgcit: &Pgcit,
    domain: VmDomain,
    max_audio: usize,
    max_subp: usize,
    vmg: &VmgIfo,
    title_pgc_ttns: Option<&[u8]>,
    prefix: &str,
    report: &mut VerificationReport,
) {
    let num_pgcs = pgcit.entries.len() as u16;
    for (idx, entry) in pgcit.entries.iter().enumerate() {
        let loc = format!("{prefix}/PGC[{}]", idx + 1);
        verify_pgc(
            &entry.pgc,
            PgcVerifyCtx {
                domain,
                pgc_index: (idx + 1) as u16,
                num_pgcs_in_domain: num_pgcs,
                max_audio_streams: max_audio,
                max_subp_streams: max_subp,
                vmg,
                title_pgc_ttns,
            },
            &loc,
            report,
        );
    }
}

fn verify_pgc(pgc: &Pgc, ctx: PgcVerifyCtx<'_>, loc: &str, report: &mut VerificationReport) {
    let total_cmds = pgc.commands.total_commands();
    if total_cmds > MAX_PGC_COMMANDS {
        report.push(
            Severity::Error,
            "DVD-VM-001",
            loc,
            format!("PGC has {total_cmds} VM commands (spec maximum is {MAX_PGC_COMMANDS})"),
        );
    }
    if pgc.prohibited_ops.has_reserved_bits() {
        report.push(
            Severity::Warning,
            "DVD-PGC-002",
            loc,
            format!(
                "PGC PUO mask 0x{:08X} sets reserved bits",
                pgc.prohibited_ops.0
            ),
        );
    }

    // Dead-end PGC & PUO lockout static analysis
    if ctx.domain == VmDomain::VtsTitle
        && !pgc.cell_playback.is_empty()
        && pgc.commands.post_commands.is_empty()
        && pgc.next_pgc_nr == 0
    {
        report.push(
            Severity::Warning,
            "DVD-PGC-005",
            loc,
            "Title PGC has playback cells but no Post commands and next_pgcn=0 (dead-end playback)",
        );
    }
    // PUO bits: bit 2 = Title Menu Call, bit 3 = Root Menu Call
    if ctx.domain == VmDomain::VtsTitle
        && (pgc.prohibited_ops.0 & 0x0C) == 0x0C
        && pgc.commands.post_commands.is_empty()
        && pgc.next_pgc_nr == 0
    {
        report.push(
            Severity::Warning,
            "DVD-PUO-001",
            loc,
            "Title PGC prohibits both Title and Root Menu calls and has no Post command (potential player lockout)",
        );
    }

    // Random/Shuffle playback mode check (PgcEdit line 256)
    if pgc.pg_playback_mode != 0 && (pgc.pg_playback_mode & 0x7F) < 2 {
        report.push(
            Severity::Error,
            "DVD-PGC-010",
            loc,
            "invalid Random/Shuffle playback mode: program count must be >= 2",
        );
    }

    // Prev/Next/GoUp PGCN link checks (PgcEdit lines 91..231)
    match ctx.domain {
        VmDomain::FirstPlay => {
            if pgc.prev_pgc_nr != 0 || pgc.next_pgc_nr != 0 || pgc.goup_pgc_nr != 0 {
                report.push(
                    Severity::Error,
                    "DVD-PGC-011",
                    loc,
                    "First-Play PGC must have Prev/Next/GoUp PGCN links set to 0",
                );
            }
        }
        VmDomain::Vmgm | VmDomain::Vtsm => {
            if pgc.prev_pgc_nr != 0 && pgc.prev_pgc_nr != ctx.pgc_index {
                report.push(
                    Severity::Error,
                    "DVD-PGC-012",
                    loc,
                    format!(
                        "illegal PrevPGCN ({}) in {:?} menu domain",
                        pgc.prev_pgc_nr, ctx.domain
                    ),
                );
            }
            if pgc.next_pgc_nr != 0 && pgc.next_pgc_nr != ctx.pgc_index {
                report.push(
                    Severity::Error,
                    "DVD-PGC-012",
                    loc,
                    format!(
                        "illegal NextPGCN ({}) in {:?} menu domain (must be 0 or self)",
                        pgc.next_pgc_nr, ctx.domain
                    ),
                );
            }
            if pgc.goup_pgc_nr > ctx.num_pgcs_in_domain && pgc.goup_pgc_nr != 65535 {
                report.push(
                    Severity::Error,
                    "DVD-PGC-013",
                    loc,
                    format!("GoUpPGCN ({}) points to nonexistent PGC", pgc.goup_pgc_nr),
                );
            }
        }
        VmDomain::VtsTitle => {
            let my_ttn = ctx
                .title_pgc_ttns
                .and_then(|t| t.get(usize::from(ctx.pgc_index.saturating_sub(1))).copied());
            for (name, target) in [
                ("PrevPGCN", pgc.prev_pgc_nr),
                ("NextPGCN", pgc.next_pgc_nr),
                ("GoUpPGCN", pgc.goup_pgc_nr),
            ] {
                if target == 0 {
                    continue;
                }
                if target == 65535 && name == "GoUpPGCN" {
                    report.push(
                        Severity::Error,
                        "DVD-PGC-014",
                        loc,
                        "illegal GoUpPGCN Resume link (65535) in Title domain",
                    );
                } else if target > ctx.num_pgcs_in_domain {
                    report.push(
                        Severity::Error,
                        "DVD-PGC-013",
                        loc,
                        format!("{name} ({target}) points to nonexistent PGC"),
                    );
                } else if let (Some(mine), Some(ttns)) = (my_ttn, ctx.title_pgc_ttns)
                    && ttns.get(usize::from(target - 1)).copied() != Some(mine)
                {
                    report.push(
                        Severity::Error,
                        "DVD-PGC-014",
                        loc,
                        format!(
                            "{name} ({target}) in Title domain must point to same TTN ({mine})"
                        ),
                    );
                }
            }
        }
    }

    // Stream control vs Domain Stream Attributes check (PgcEdit lines 71..84, 148..167, 232..251)
    let active_audio = pgc
        .audio_control
        .iter()
        .rposition(|&v| (v & 0x8000) != 0)
        .map_or(0, |i| i + 1);
    if active_audio > ctx.max_audio_streams {
        report.push(
            Severity::Error,
            "DVD-PGC-015",
            loc,
            format!(
                "PGC enables {active_audio} audio stream(s), but domain declares only {}",
                ctx.max_audio_streams
            ),
        );
    }
    let active_subp = pgc
        .subp_control
        .iter()
        .rposition(|&v| (v & 0x8000_0000) != 0)
        .map_or(0, |i| i + 1);
    if active_subp > ctx.max_subp_streams {
        report.push(
            Severity::Error,
            "DVD-PGC-015",
            loc,
            format!(
                "PGC enables {active_subp} subpicture stream(s), but domain declares only {}",
                ctx.max_subp_streams
            ),
        );
    }

    // Program map checks
    for (i, &cell_nr) in pgc.program_map.iter().enumerate() {
        if cell_nr == 0 || usize::from(cell_nr) > pgc.cell_playback.len() {
            report.push(
                Severity::Error,
                "DVD-PGC-003",
                loc,
                format!(
                    "program {} points to out-of-range cell {} (PGC has {} cells)",
                    i + 1,
                    cell_nr,
                    pgc.cell_playback.len()
                ),
            );
        }
    }

    // Cell playback & cell position hardware compliance checks (PgcEdit lines 367..464)
    for (i, cell) in pgc.cell_playback.iter().enumerate() {
        let cloc = format!("{loc}/Cell[{}]", i + 1);
        if cell.first_sector > cell.last_sector {
            report.push(
                Severity::Error,
                "DVD-PGC-004",
                &cloc,
                format!(
                    "first_sector ({}) > last_sector ({})",
                    cell.first_sector, cell.last_sector
                ),
            );
        }
        if cell.block_mode > 0 && (cell.block_type == 0 || !cell.interleaved) {
            report.push(
                Severity::Error,
                "DVD-CELL-001",
                &cloc,
                "angle block cell requires block_type=1 and interleaved=true",
            );
        }
        if cell.interleaved && cell.first_ilvu_end_sector == 0 {
            report.push(
                Severity::Error,
                "DVD-CELL-002",
                &cloc,
                "interleaved cell is missing first_ilvu_end_sector",
            );
        }
        if i == 0 {
            if cell.seamless_play {
                report.push(
                    Severity::Error,
                    "DVD-CELL-003",
                    &cloc,
                    "first cell of PGC must have seamless_play = false",
                );
            }
            if !cell.stc_discontinuity {
                report.push(
                    Severity::Error,
                    "DVD-CELL-004",
                    &cloc,
                    "first cell of PGC must have stc_discontinuity = true",
                );
            }
        } else {
            let prev = &pgc.cell_playback[i - 1];
            if cell.seamless_play && (prev.cell_cmd_nr > 0 || prev.cell_still_time > 0) {
                report.push(
                    Severity::Error,
                    "DVD-CELL-005",
                    &cloc,
                    "seamless_play must be false after a previous cell command or cell still time",
                );
            }
            if let (Some(prev_pos), Some(cur_pos)) =
                (pgc.cell_position.get(i - 1), pgc.cell_position.get(i))
                && !cell.stc_discontinuity
                && prev_pos.vob_id != cur_pos.vob_id
                && !cell.interleaved
            {
                report.push(
                    Severity::Error,
                    "DVD-CELL-006",
                    &cloc,
                    "stc_discontinuity must be true when VOB ID changes between cells",
                );
            }
        }
        if usize::from(cell.cell_cmd_nr) > pgc.commands.cell_commands.len() {
            report.push(
                Severity::Error,
                "DVD-CELL-007",
                &cloc,
                format!("references nonexistent cell command {}", cell.cell_cmd_nr),
            );
        }
        if let Some(pos) = pgc.cell_position.get(i)
            && (pos.vob_id == 0 || pos.cell_id == 0)
        {
            report.push(
                Severity::Error,
                "DVD-CELL-008",
                &cloc,
                format!(
                    "illegal VOB/Cell ID {}/{} (must be > 0)",
                    pos.vob_id, pos.cell_id
                ),
            );
        }
    }

    verify_cmd_list(
        &pgc.commands.pre_commands,
        CmdArea::Pre,
        pgc,
        ctx,
        &format!("{loc}/Pre"),
        report,
    );
    verify_cmd_list(
        &pgc.commands.post_commands,
        CmdArea::Post,
        pgc,
        ctx,
        &format!("{loc}/Post"),
        report,
    );
    for (number, &cmd, used) in cell_commands_with_usage(pgc) {
        let command_loc = format!("{loc}/CellCmd[{number}]");
        if used {
            // At cell exit the player executes just the selected instruction.
            verify_vm_command(
                cmd,
                CmdArea::Cell,
                1,
                1,
                Some(pgc),
                ctx,
                &command_loc,
                report,
            );
        } else {
            report.push(
                Severity::Warning,
                "DVD-VM-028",
                command_loc,
                format!("cell command {number} ({cmd}) is never referenced by any cell"),
            );
        }
    }
}

/// Cell playback records select one-based command slots within their own PGC. Zero selects none.
fn cell_commands_with_usage(pgc: &Pgc) -> impl Iterator<Item = (usize, &VmCommand, bool)> {
    let references: HashSet<usize> = pgc
        .cell_playback
        .iter()
        .map(|cell| usize::from(cell.cell_cmd_nr))
        .collect();
    pgc.commands
        .cell_commands
        .iter()
        .enumerate()
        .map(move |(idx, cmd)| {
            let number = idx + 1;
            (number, cmd, references.contains(&number))
        })
}

fn verify_cmd_list(
    cmds: &[VmCommand],
    area: CmdArea,
    pgc: &Pgc,
    ctx: PgcVerifyCtx<'_>,
    prefix: &str,
    report: &mut VerificationReport,
) {
    for (idx, &cmd) in cmds.iter().enumerate() {
        let cmd_num = idx + 1;
        let loc = format!("{prefix}[{cmd_num}]");
        verify_vm_command(cmd, area, cmd_num, cmds.len(), Some(pgc), ctx, &loc, report);
    }
}

#[allow(clippy::too_many_arguments)]
fn verify_vm_command(
    cmd: VmCommand,
    area: CmdArea,
    cmd_num: usize,
    total_cmds: usize,
    pgc: Option<&Pgc>,
    ctx: PgcVerifyCtx<'_>,
    loc: &str,
    report: &mut VerificationReport,
) {
    let Ok(inst) = decode(cmd) else {
        return;
    };
    let num_cells = pgc.map_or(0, |p| p.cell_playback.len());
    let num_programs = pgc.map_or(0, |p| p.program_map.len());

    match inst {
        Instruction::Goto { line, .. } | Instruction::SetTmpPml { line, .. } => {
            let target = usize::from(line);
            if target == 0 || target > total_cmds {
                report.push(
                    Severity::Error,
                    "DVD-VM-020",
                    loc,
                    format!("Goto/SetTmpPML target line {target} out of range (1..={total_cmds})"),
                );
            } else if target == cmd_num {
                report.push(
                    Severity::Error,
                    "DVD-VM-021",
                    loc,
                    "Goto/SetTmpPML jumps to itself (infinite loop)",
                );
            } else if target < cmd_num {
                report.push(
                    Severity::Warning,
                    "DVD-VM-022",
                    loc,
                    format!("backward Goto to line {target} (potential infinite loop)"),
                );
            }
        }
        Instruction::Break { .. } if !matches!(area, CmdArea::Pre | CmdArea::Post) => {
            report.push(
                Severity::Error,
                "DVD-VM-023",
                loc,
                "Break is only legal in Pre/Post command tables",
            );
        }
        Instruction::SetSystem { op, link, .. } => {
            match op {
                SetSystemOp::SetStn { .. }
                    if matches!(ctx.domain, VmDomain::FirstPlay | VmDomain::Vmgm) =>
                {
                    report.push(
                        Severity::Error,
                        "DVD-VM-024",
                        loc,
                        "SetSTN is illegal in First-Play or VMGM domain",
                    );
                }
                SetSystemOp::SetNvtTimer { .. } if ctx.domain != VmDomain::VtsTitle => {
                    report.push(
                        Severity::Error,
                        "DVD-VM-024",
                        loc,
                        "SetNVTMR is only legal in VTS Title domain",
                    );
                }
                _ => {}
            }
            if let Some(l) = link {
                verify_link(l, num_cells, num_programs, ctx, loc, report);
            }
        }
        Instruction::Set { link: Some(l), .. } | Instruction::Link { link: l, .. } => {
            verify_link(l, num_cells, num_programs, ctx, loc, report);
        }
        Instruction::JumpCall { op, .. } => {
            verify_jump_call(op, num_cells, pgc.is_some(), ctx, loc, report);
        }
        _ => {}
    }
}

fn verify_link(
    link: LinkOp,
    num_cells: usize,
    num_programs: usize,
    ctx: PgcVerifyCtx<'_>,
    loc: &str,
    report: &mut VerificationReport,
) {
    match link {
        LinkOp::Pgcn(pgcn) => {
            if pgcn == 0 || (ctx.num_pgcs_in_domain > 0 && pgcn > ctx.num_pgcs_in_domain) {
                report.push(
                    Severity::Error,
                    "DVD-VM-025",
                    loc,
                    format!(
                        "LinkPGCN {pgcn} out of range (domain has {} PGCs)",
                        ctx.num_pgcs_in_domain
                    ),
                );
            }
        }
        LinkOp::Pgn { pgn, .. } => {
            if num_programs > 0 && (pgn == 0 || usize::from(pgn) > num_programs) {
                report.push(
                    Severity::Error,
                    "DVD-VM-026",
                    loc,
                    format!("LinkPGN {pgn} out of range (PGC has {num_programs} programs)"),
                );
            }
        }
        LinkOp::Cn { cn, .. } => {
            if num_cells > 0 && (cn == 0 || usize::from(cn) > num_cells) {
                report.push(
                    Severity::Error,
                    "DVD-VM-026",
                    loc,
                    format!("LinkCN {cn} out of range (PGC has {num_cells} cells)"),
                );
            }
        }
        LinkOp::Sub {
            op: LinkSubOp::Rsm, ..
        } if ctx.domain == VmDomain::VtsTitle => {
            report.push(
                Severity::Error,
                "DVD-VM-027",
                loc,
                "RSM is illegal in VTS Title domain",
            );
        }
        _ => {}
    }
}

fn verify_jump_call(
    op: JumpCallOp,
    num_cells: usize,
    has_pgc_ctx: bool,
    ctx: PgcVerifyCtx<'_>,
    loc: &str,
    report: &mut VerificationReport,
) {
    match op {
        JumpCallOp::JumpTt(tt) => {
            if !matches!(ctx.domain, VmDomain::FirstPlay | VmDomain::Vmgm) {
                report.push(
                    Severity::Error,
                    "DVD-VM-011",
                    loc,
                    format!(
                        "JumpTT {tt} is only legal in FP_PGC or VMGM (found in {:?})",
                        ctx.domain
                    ),
                );
            }
            if tt == 0 || usize::from(tt) > ctx.vmg.titles.len() {
                report.push(
                    Severity::Error,
                    "DVD-VM-014",
                    loc,
                    format!(
                        "JumpTT {tt} targets non-existent title (disc has {})",
                        ctx.vmg.titles.len()
                    ),
                );
            }
        }
        JumpCallOp::JumpVtsTt(tt) => {
            if !matches!(ctx.domain, VmDomain::Vtsm | VmDomain::VtsTitle) {
                report.push(
                    Severity::Error,
                    "DVD-VM-010",
                    loc,
                    format!(
                        "JumpVTS_TT {tt} is only legal in VTSM or VTS Title domain (found in {:?})",
                        ctx.domain
                    ),
                );
            }
        }
        JumpCallOp::JumpVtsPtt { ttn, pttn } => {
            if !matches!(ctx.domain, VmDomain::Vtsm | VmDomain::VtsTitle) {
                report.push(
                    Severity::Error,
                    "DVD-VM-010",
                    loc,
                    format!(
                        "JumpVTS_PTT ({ttn}, {pttn}) is only legal in VTSM or VTS Title domain (found in {:?})",
                        ctx.domain
                    ),
                );
            }
        }
        JumpCallOp::JumpSsFp | JumpCallOp::JumpSsVmgmMenu(_) | JumpCallOp::JumpSsVmgmPgc(_) => {
            if ctx.domain == VmDomain::VtsTitle {
                report.push(
                    Severity::Error,
                    "DVD-VM-013",
                    loc,
                    "JumpSS is illegal inside VTS Title domain (use CallSS instead)",
                );
            }
        }
        JumpCallOp::JumpSsVtsm { vts, .. } => {
            if !matches!(ctx.domain, VmDomain::FirstPlay | VmDomain::Vmgm) {
                report.push(
                    Severity::Error,
                    "DVD-VM-013",
                    loc,
                    format!(
                        "JumpSS VTSM is only legal in FP_PGC or VMGM (found in {:?})",
                        ctx.domain
                    ),
                );
            }
            if vts == 0 || u16::from(vts) > ctx.vmg.nr_of_title_sets {
                report.push(
                    Severity::Error,
                    "DVD-VM-015",
                    loc,
                    format!("JumpSS VTSM targets out-of-range VTS {vts}"),
                );
            }
        }
        JumpCallOp::CallSsFp { rsm_cell }
        | JumpCallOp::CallSsVmgmMenu { rsm_cell, .. }
        | JumpCallOp::CallSsVmgmPgc { rsm_cell, .. }
        | JumpCallOp::CallSsVtsmMenu { rsm_cell, .. } => {
            if ctx.domain != VmDomain::VtsTitle {
                report.push(
                    Severity::Error,
                    "DVD-VM-012",
                    loc,
                    format!(
                        "CallSS is only legal in VTS Title domain (found in {:?})",
                        ctx.domain
                    ),
                );
            } else if has_pgc_ctx && num_cells > 0 && usize::from(rsm_cell) > num_cells {
                report.push(
                    Severity::Error,
                    "DVD-VM-016",
                    loc,
                    format!("CallSS resume cell {rsm_cell} exceeds PGC cell count ({num_cells})"),
                );
            }
        }
        JumpCallOp::Exit => {}
    }
}

fn verify_vob_set(
    paths: &[std::path::PathBuf],
    admap: Option<&VobuAddrMap>,
    c_adt: Option<&CellAddrTable>,
    domain: VmDomain,
    vmg: &VmgIfo,
    label: &str,
    report: &mut VerificationReport,
) {
    use std::io::{BufReader, Read, Seek, SeekFrom};
    let mut segments = Vec::new();
    let mut total_sectors = 0u32;
    for path in paths {
        let opened = fs::File::open(path).and_then(|file| Ok((file.metadata()?.len(), file)));
        let (size, file) = match opened {
            Ok(pair) => pair,
            Err(e) => {
                report.push(
                    Severity::Error,
                    "DVD-FS-005",
                    path.display().to_string(),
                    e.to_string(),
                );
                return;
            }
        };
        if size > MAX_VOB_FILE_SIZE {
            report.push(
                Severity::Error,
                "DVD-FS-006",
                path.display().to_string(),
                format!("VOB size {size} exceeds {MAX_VOB_FILE_SIZE} bytes"),
            );
            return;
        }
        if size == 0 || !size.is_multiple_of(SECTOR_SIZE as u64) {
            report.push(
                Severity::Error,
                "DVD-FS-004",
                path.display().to_string(),
                format!("invalid sector-aligned file size {size}"),
            );
            return;
        }
        let count = (size / SECTOR_SIZE as u64) as u32;
        segments.push((total_sectors, count, BufReader::new(file)));
        total_sectors += count;
    }
    let mut sector_slice = |sector: u32| {
        let (start, _, input) = segments
            .iter_mut()
            .find(|(start, count, _)| sector >= *start && sector - start < *count)?;
        input
            .seek(SeekFrom::Start(
                u64::from(sector - *start) * SECTOR_SIZE as u64,
            ))
            .ok()?;
        let mut data = [0; SECTOR_SIZE];
        input.read_exact(&mut data).ok()?;
        Some(data)
    };

    if let Some(map) = admap {
        for (idx, &sec) in map.vobu_start_sectors.iter().enumerate() {
            let loc = format!("{label}/VOBU[{idx}@LBN={sec}]");
            let Some(slice) = sector_slice(sec) else {
                report.push(
                    Severity::Error,
                    "DVD-VOB-001",
                    loc,
                    format!("VOBU_ADMAP sector {sec} exceeds VOB size ({total_sectors} sectors)"),
                );
                continue;
            };
            let nav = match NavPack::parse(&slice) {
                Ok(n) => n,
                Err(e) => {
                    report.push(
                        Severity::Error,
                        "DVD-VOB-001",
                        loc,
                        format!("sector {sec} in VOBU_ADMAP is not a valid NV_PCK: {e}"),
                    );
                    continue;
                }
            };

            if nav.pci.nv_pck_lbn != sec || nav.dsi.nv_pck_lbn != sec {
                report.push(
                    Severity::Error,
                    "DVD-VOB-002",
                    &loc,
                    format!(
                        "NV_PCK_LBN mismatch (PCI={}, DSI={}, actual={sec})",
                        nav.pci.nv_pck_lbn, nav.dsi.nv_pck_lbn
                    ),
                );
            }
            if sec.saturating_add(nav.dsi.vobu_ea) >= total_sectors {
                report.push(
                    Severity::Error,
                    "DVD-VOB-003",
                    &loc,
                    format!(
                        "VOBU_EA ({}) points past end of VOB ({total_sectors} sectors)",
                        nav.dsi.vobu_ea
                    ),
                );
            }
            if nav.pack_header.mux_rate > DVD_MUX_RATE {
                report.push(
                    Severity::Error,
                    "DVD-VOB-004",
                    &loc,
                    format!(
                        "pack mux rate {} exceeds DVD maximum {DVD_MUX_RATE} (10.08 Mbps)",
                        nav.pack_header.mux_rate
                    ),
                );
            }
            if nav.pci.vobu_s_ptm > nav.pci.vobu_e_ptm {
                report.push(
                    Severity::Error,
                    "DVD-VOB-005",
                    &loc,
                    format!(
                        "VOBU start PTM ({}) > end PTM ({})",
                        nav.pci.vobu_s_ptm, nav.pci.vobu_e_ptm
                    ),
                );
            }

            if nav.dsi.next_vobu != VOBU_SRI_NONE {
                let offset = nav.dsi.next_vobu & 0x3FFF_FFFF;
                let target = sec.saturating_add(offset);
                if sector_slice(target).is_none_or(|s| !NavPack::is_nav_pack(&s)) {
                    report.push(
                        Severity::Error,
                        "DVD-VOB-006",
                        &loc,
                        format!("DSI next_vobu offset +{offset} (LBN {target}) is not an NV_PCK"),
                    );
                }
            }
            if nav.dsi.prev_vobu != VOBU_SRI_NONE {
                let offset = nav.dsi.prev_vobu & 0x3FFF_FFFF;
                if let Some(target) = sec.checked_sub(offset) {
                    if sector_slice(target).is_none_or(|s| !NavPack::is_nav_pack(&s)) {
                        report.push(
                            Severity::Error,
                            "DVD-VOB-006",
                            &loc,
                            format!(
                                "DSI prev_vobu offset -{offset} (LBN {target}) is not an NV_PCK"
                            ),
                        );
                    }
                } else {
                    report.push(
                        Severity::Error,
                        "DVD-VOB-006",
                        &loc,
                        format!("DSI prev_vobu offset -{offset} underflows LBN {sec}"),
                    );
                }
            }

            if nav.pci.hli.gi.hli_ss == 1 {
                verify_hli(&nav.pci.hli, domain, vmg, &loc, report);
            }
        }
    }

    if let Some(table) = c_adt {
        for cell in &table.cells {
            let loc = format!("{label}/Cell(vob={},cell={})", cell.vob_id, cell.cell_id);
            match sector_slice(cell.start_sector).and_then(|s| NavPack::parse(&s).ok()) {
                None => report.push(
                    Severity::Error,
                    "DVD-VOB-007",
                    loc,
                    format!(
                        "C_ADT start_sector {} is not a valid NV_PCK",
                        cell.start_sector
                    ),
                ),
                Some(nav) => {
                    if nav.dsi.vobu_vob_idn != cell.vob_id || nav.dsi.vobu_c_idn != cell.cell_id {
                        report.push(
                            Severity::Error,
                            "DVD-VOB-007",
                            loc,
                            format!(
                                "NV_PCK reports (vob={}, cell={}), expected (vob={}, cell={})",
                                nav.dsi.vobu_vob_idn, nav.dsi.vobu_c_idn, cell.vob_id, cell.cell_id
                            ),
                        );
                    }
                }
            }
        }
    }
    // Deep pack-level VOB stream verification (pack sync, SCR monotonicity, mux rate, PES framing)
    for (_, _, input) in &mut segments {
        if let Err(e) = input.rewind() {
            report.push(Severity::Error, "DVD-FS-005", label, e.to_string());
            return;
        }
    }
    let sectors = segments.into_iter().flat_map(|(_, count, mut reader)| {
        (0..count).map(move |_| {
            let mut sector = [0; SECTOR_SIZE];
            reader.read_exact(&mut sector)?;
            Ok(sector)
        })
    });
    verify_sector_iter(sectors, total_sectors as usize, label, report);
}

/// DVD-Video P-STD hardware buffer capacities (bytes).
const PSTD_VIDEO_CAP: usize = 232 * 1024;
const PSTD_AUDIO_CAP: usize = 4 * 1024;
const PSTD_SPU_CAP: usize = 53_220;

#[derive(Debug, Default)]
struct ReplayChannel {
    cap: usize,
    occ: usize,
    peak: usize,
    queue: VecDeque<(u64, usize)>,
}

impl ReplayChannel {
    fn new(cap: usize) -> Self {
        Self {
            cap,
            occ: 0,
            peak: 0,
            queue: VecDeque::new(),
        }
    }

    fn reset(&mut self) {
        self.occ = 0;
        self.queue.clear();
    }

    fn drain(&mut self, scr_90khz: u64) {
        while let Some(&(dts, sz)) = self.queue.front() {
            if dts <= scr_90khz {
                self.queue.pop_front();
                self.occ = self.occ.saturating_sub(sz);
            } else {
                break;
            }
        }
    }

    fn push(
        &mut self,
        scr_90khz: u64,
        dts_90khz: u64,
        bytes: usize,
        check_underflow: bool,
    ) -> (bool, bool) {
        self.drain(scr_90khz);
        let underflow = check_underflow && scr_90khz > dts_90khz;
        self.occ = self.occ.saturating_add(bytes);
        if self.occ > self.peak {
            self.peak = self.occ;
        }
        let overflow = self.occ > self.cap;
        self.queue.push_back((dts_90khz, bytes));
        (underflow, overflow)
    }

    #[allow(clippy::cast_precision_loss)]
    fn occupancy_pct(&self) -> f64 {
        (self.occ as f64 / self.cap as f64) * 100.0
    }
}

/// A private-stream PTS names the first syncframe *starting* in the pack.
fn replay_ac3_pack(
    channel: &mut ReplayChannel,
    scr: u64,
    pts: u64,
    data: &[u8],
) -> Option<(bool, bool, u64)> {
    let header = data.get(..4)?;
    let first = usize::from(u16::from_be_bytes([header[2], header[3]])).checked_sub(1)?;
    let payload = &data[4..];
    if header[1] == 0 || first >= payload.len() {
        return None;
    }
    let mut start = first;
    let mut time = pts;
    let previous = pts.saturating_sub(2880);
    let mut late = false;
    let mut overflow = false;
    // Validate offsets before changing the replay state. A source can have a
    // scrambled payload or a damaged private header.
    let mut frames = Vec::with_capacity(usize::from(header[1]));
    for i in 0..header[1] {
        let tail = payload.get(start..)?;
        if tail.is_empty() {
            return None;
        }
        let len = if tail.len() < 5 && i + 1 == header[1] {
            tail.len()
        } else {
            quark_es::audio::ac3_frame_bytes_48khz(tail)?.min(tail.len())
        };
        frames.push((time, len));
        start += len;
        time += 2880;
    }
    if start != payload.len() {
        return None;
    }
    if first > 0 {
        (late, overflow) = channel.push(scr, previous, first, true);
    }
    for (when, len) in frames {
        let (uf, of) = channel.push(scr, when, len, true);
        late |= uf;
        overflow |= of;
    }
    Some((late, overflow, if first > 0 { previous } else { pts }))
}

fn pes_decode_time(sector: &[u8], offset: usize, payload: usize) -> Option<u64> {
    let flags = sector[offset + 7] >> 6;
    let stamp = match flags {
        3 if offset + 19 <= payload => offset + 14,
        2 | 3 if offset + 14 <= payload => offset + 9,
        _ => return None,
    };
    Some(parse_pes_timestamp_5bytes(&sector[stamp..stamp + 5]))
}

fn parse_pes_timestamp_5bytes(b: &[u8]) -> u64 {
    (u64::from((b[0] >> 1) & 0x07) << 30)
        | (u64::from(b[1]) << 22)
        | (u64::from((b[2] >> 1) & 0x7F) << 15)
        | (u64::from(b[3]) << 7)
        | u64::from((b[4] >> 1) & 0x7F)
}

/// Performs deep pack-by-pack VOB stream verification on raw `.VOB` bytes:
/// - 2048-byte MPEG-2 Pack start code (`0x000001BA`)
/// - Pack `mux_rate` ≤ `25200` (10.08 Mbps DVD-Video ceiling)
/// - Monotonic 27 MHz SCR within each VOB cell (resets cleanly on new VOB/Cell `NV_PCK`)
/// - Valid PES packet start code (`0x000001`) and P-STD pack payload bounds
/// - Full P-STD hardware buffer replay (232 KiB video, 4 KiB audio, 53,220 B SPU) detecting
///   underflows (`DVD-VOB-005`) and overflows (`DVD-VOB-006`)
/// - 1-second sliding-window combined mux bitrate (`<= 10.08 Mbps`, `DVD-VOB-007`) and telemetry sampling
pub fn verify_vob_stream_deep(vob_bytes: &[u8], label: &str, report: &mut VerificationReport) {
    let sectors = vob_bytes.as_chunks::<SECTOR_SIZE>().0;
    verify_sector_iter(sectors.iter().map(Ok), sectors.len(), label, report);
}

#[allow(clippy::cast_precision_loss)]
fn verify_sector_iter<S: AsRef<[u8]>>(
    sectors: impl Iterator<Item = std::io::Result<S>>,
    count: usize,
    label: &str,
    report: &mut VerificationReport,
) {
    let mut prev_scr_27mhz: Option<u64> = None;
    let mut first_scr_27mhz: Option<u64> = None;
    let mut cur_vob_cell: Option<(u16, u8)> = None;
    let mut scr_reversal_reported = false;
    let mut bad_pack_reported = false;
    let mut underflow_reported = 0usize;
    let mut overflow_reported = 0usize;
    let mut bitrate_spike_reported = false;

    let mut vid_ch = ReplayChannel::new(PSTD_VIDEO_CAP);
    let mut aud_chs: [ReplayChannel; 8] =
        std::array::from_fn(|_| ReplayChannel::new(PSTD_AUDIO_CAP));
    let mut spu_ch = ReplayChannel::new(PSTD_SPU_CAP);
    let mut last_vid_dts: u64 = 0;

    // 1-second sliding window of (scr_27mhz, total_pack_bytes, video_payload_bytes)
    let mut win: VecDeque<(u64, usize, usize)> = VecDeque::new();
    let mut win_total_bytes: usize = 0;
    let mut win_video_bytes: usize = 0;
    let mut raw_samples: Vec<PstdTelemetryPoint> = Vec::new();
    let mut time_offset_sec = 0.0f64;

    let sample_stride = (count / 120).max(1);
    for (sec_idx, (item, video_parts)) in video_replay::annotated(sectors).enumerate() {
        let sector = match item {
            Ok(item) => item,
            Err(e) => {
                report.push(Severity::Error, "DVD-FS-005", label, e.to_string());
                return;
            }
        };
        let sector = sector.as_ref();
        let loc = format!("{label}/Sector[{sec_idx}]");
        if &sector[0..4] != b"\x00\x00\x01\xBA" {
            if !bad_pack_reported {
                report.push(
                    Severity::Error,
                    "DVD-VOB-008",
                    &loc,
                    "sector does not begin with MPEG-2 Pack start code 00 00 01 BA",
                );
                bad_pack_reported = true;
            }
            continue;
        }
        let mut r = quark_spec::io::Reader::new(sector);
        let Ok(hdr) = quark_spec::vob::PackHeader::parse(&mut r) else {
            if !bad_pack_reported {
                report.push(
                    Severity::Error,
                    "DVD-VOB-008",
                    &loc,
                    "malformed MPEG-2 Pack header",
                );
                bad_pack_reported = true;
            }
            continue;
        };
        if hdr.mux_rate > DVD_MUX_RATE {
            report.push(
                Severity::Error,
                "DVD-VOB-004",
                &loc,
                format!(
                    "pack mux rate {} exceeds DVD maximum {DVD_MUX_RATE} (10.08 Mbps)",
                    hdr.mux_rate
                ),
            );
        }

        // Reset SCR & P-STD continuity tracker when a new VOB_ID/CELL_ID begins at an NV_PCK
        let is_nav = NavPack::is_nav_pack(sector);
        if is_nav && let Ok(nav) = NavPack::parse(sector) {
            let vc = (nav.dsi.vobu_vob_idn, nav.dsi.vobu_c_idn);
            if cur_vob_cell != Some(vc) {
                if let (Some(first), Some(prev)) = (first_scr_27mhz, prev_scr_27mhz) {
                    time_offset_sec += prev.saturating_sub(first) as f64 / 27_000_000.0;
                }
                cur_vob_cell = Some(vc);
                prev_scr_27mhz = None;
                first_scr_27mhz = None;
                vid_ch.reset();
                last_vid_dts = 0;
                for ch in &mut aud_chs {
                    ch.reset();
                }
                spu_ch.reset();
                win.clear();
                win_total_bytes = 0;
                win_video_bytes = 0;
            }
        }

        let scr_27mhz = hdr.scr_base.saturating_mul(300) + u64::from(hdr.scr_ext);
        if first_scr_27mhz.is_none() {
            first_scr_27mhz = Some(scr_27mhz);
        }
        if let Some(prev) = prev_scr_27mhz
            && scr_27mhz < prev
            && !scr_reversal_reported
        {
            report.push(
                Severity::Error,
                "DVD-VOB-009",
                &loc,
                format!(
                    "non-monotonic SCR ({scr_27mhz} < {prev} in 27 MHz ticks within same cell)"
                ),
            );
            scr_reversal_reported = true;
        }
        prev_scr_27mhz = Some(scr_27mhz);

        // Verify PES header start code immediately after Pack header + stuffing
        let pes_off = 14 + usize::from(hdr.stuffing_len);
        if pes_off + 6 > SECTOR_SIZE || &sector[pes_off..pes_off + 3] != b"\x00\x00\x01" {
            report.push(
                Severity::Error,
                "DVD-VOB-010",
                &loc,
                format!("missing PES/system start code 00 00 01 at offset {pes_off}"),
            );
            continue;
        }

        // Replay PES payload into P-STD hardware buffer model
        let mut pack_video_bytes = 0usize;
        if !is_nav {
            let stream_id = sector[pes_off + 3];
            let pes_len = usize::from(u16::from_be_bytes([
                sector[pes_off + 4],
                sector[pes_off + 5],
            ]));
            let pes_end = (pes_off + 6 + pes_len).min(SECTOR_SIZE);
            if pes_off + 9 <= pes_end {
                let pes_hdr_len = usize::from(sector[pes_off + 8]);
                let pay_start = (pes_off + 9 + pes_hdr_len).min(pes_end);

                let explicit_dts = pes_decode_time(sector, pes_off, pay_start);

                if stream_id == 0xE0 {
                    let payload_bytes = pes_end.saturating_sub(pay_start);
                    pack_video_bytes = payload_bytes;
                    let mut late = None;
                    let mut overflow = None;
                    if video_parts.is_empty() {
                        // Scrambled or opaque data: retain the timestamp checks that
                        // can be made from the clear PES header alone.
                        let dts = explicit_dts.unwrap_or(last_vid_dts.max(hdr.scr_base));
                        let (uf, of) =
                            vid_ch.push(hdr.scr_base, dts, payload_bytes, explicit_dts.is_some());
                        if uf {
                            late = Some(dts);
                        }
                        if of {
                            overflow = Some(vid_ch.occ);
                        }
                    } else {
                        for part in &video_parts {
                            let dts = part.deadline.unwrap_or(hdr.scr_base);
                            let (uf, of) =
                                vid_ch.push(hdr.scr_base, dts, part.bytes, part.deadline.is_some());
                            if uf {
                                late.get_or_insert(dts);
                            }
                            if of {
                                overflow = Some(vid_ch.occ);
                            }
                        }
                    }
                    if let Some(dts) = video_parts.last().and_then(|p| p.deadline).or(explicit_dts)
                    {
                        last_vid_dts = dts;
                    }
                    if let Some(dts) = late {
                        report.pstd_analysis.underflow_count += 1;
                        if underflow_reported < 5 {
                            report.push(
                                Severity::Error,
                                "DVD-VOB-011",
                                &loc,
                                format!(
                                    "Video P-STD buffer underflow: SCR {} > DTS {} (90 kHz)",
                                    hdr.scr_base, dts
                                ),
                            );
                            underflow_reported += 1;
                        }
                    }
                    if let Some(bytes) = overflow {
                        report.pstd_analysis.overflow_count += 1;
                        if overflow_reported < 5 {
                            report.push(
                                Severity::Error,
                                "DVD-VOB-012",
                                &loc,
                                format!(
                                    "Video P-STD buffer overflow: {bytes} bytes > {PSTD_VIDEO_CAP} byte hardware limit"
                                ),
                            );
                            overflow_reported += 1;
                        }
                    }
                } else if stream_id == 0xBD && pay_start < pes_end {
                    let sub_id = sector[pay_start];
                    if matches!(sub_id, 0x80..=0x8F | 0xA0..=0xA7) {
                        let sub_hdr_len = if sub_id >= 0xA0 { 7 } else { 4 };
                        let payload_bytes = pes_end.saturating_sub(pay_start + sub_hdr_len);
                        let ch_idx = usize::from(sub_id & 0x07);
                        let (dts, check_uf) =
                            explicit_dts.map_or((hdr.scr_base, false), |d| (d, true));
                        let replay = explicit_dts
                            .filter(|_| sub_id <= 0x87 && sector[pes_off + 6] & 0x30 == 0)
                            .and_then(|pts| {
                                replay_ac3_pack(
                                    &mut aud_chs[ch_idx],
                                    hdr.scr_base,
                                    pts,
                                    &sector[pay_start..pes_end],
                                )
                            });
                        let (uf, of, dts) = replay.unwrap_or_else(|| {
                            let (uf, of) =
                                aud_chs[ch_idx].push(hdr.scr_base, dts, payload_bytes, check_uf);
                            (uf, of, dts)
                        });
                        if uf {
                            report.pstd_analysis.underflow_count += 1;
                            if underflow_reported < 5 {
                                report.push(
                                    Severity::Error,
                                    "DVD-VOB-011",
                                    &loc,
                                    format!(
                                        "Audio[{ch_idx}] P-STD buffer underflow: SCR {} > PTS {} (90 kHz)",
                                        hdr.scr_base, dts
                                    ),
                                );
                                underflow_reported += 1;
                            }
                        }
                        if of {
                            report.pstd_analysis.overflow_count += 1;
                            if overflow_reported < 5 {
                                report.push(
                                    Severity::Error,
                                    "DVD-VOB-012",
                                    &loc,
                                    format!(
                                        "Audio[{ch_idx}] P-STD buffer overflow: {} bytes > {PSTD_AUDIO_CAP} byte hardware limit",
                                        aud_chs[ch_idx].occ
                                    ),
                                );
                                overflow_reported += 1;
                            }
                        }
                    } else if (0x20..=0x3F).contains(&sub_id) {
                        let payload_bytes = pes_end.saturating_sub(pay_start + 1);
                        let (dts, check_uf) =
                            explicit_dts.map_or((hdr.scr_base, false), |d| (d, true));
                        let (uf, of) = spu_ch.push(hdr.scr_base, dts, payload_bytes, check_uf);
                        if uf {
                            report.pstd_analysis.underflow_count += 1;
                            if underflow_reported < 5 {
                                report.push(
                                    Severity::Error,
                                    "DVD-VOB-011",
                                    &loc,
                                    format!(
                                        "SPU P-STD buffer underflow: SCR {} > PTS {} (90 kHz)",
                                        hdr.scr_base, dts
                                    ),
                                );
                                underflow_reported += 1;
                            }
                        }
                        if of {
                            report.pstd_analysis.overflow_count += 1;
                            if overflow_reported < 5 {
                                report.push(
                                    Severity::Error,
                                    "DVD-VOB-012",
                                    &loc,
                                    format!(
                                        "SPU P-STD buffer overflow: {} bytes > {PSTD_SPU_CAP} byte hardware limit",
                                        spu_ch.occ
                                    ),
                                );
                                overflow_reported += 1;
                            }
                        }
                    }
                } else if (0xC0..=0xDF).contains(&stream_id) {
                    let payload_bytes = pes_end.saturating_sub(pay_start);
                    let ch_idx = usize::from(stream_id & 0x07);
                    let (dts, check_uf) = explicit_dts.map_or((hdr.scr_base, false), |d| (d, true));
                    let (uf, of) = aud_chs[ch_idx].push(hdr.scr_base, dts, payload_bytes, check_uf);
                    if uf {
                        report.pstd_analysis.underflow_count += 1;
                        if underflow_reported < 5 {
                            report.push(
                                Severity::Error,
                                "DVD-VOB-011",
                                &loc,
                                format!(
                                    "MPEG audio P-STD underflow: SCR {} > DTS {dts}",
                                    hdr.scr_base
                                ),
                            );
                            underflow_reported += 1;
                        }
                    }
                    if of {
                        report.pstd_analysis.overflow_count += 1;
                        if overflow_reported < 5 {
                            report.push(
                                Severity::Error,
                                "DVD-VOB-012",
                                &loc,
                                format!("MPEG audio P-STD overflow on stream {stream_id:#04x}"),
                            );
                            overflow_reported += 1;
                        }
                    }
                }
            }
        }

        // Update 1-second sliding bitrate window (27,000,000 ticks = 1.0 s)
        win.push_back((scr_27mhz, SECTOR_SIZE, pack_video_bytes));
        win_total_bytes += SECTOR_SIZE;
        win_video_bytes += pack_video_bytes;
        while let Some(&(old_scr, old_tot, old_vid)) = win.front() {
            if scr_27mhz.saturating_sub(old_scr) > 27_000_000 {
                win.pop_front();
                win_total_bytes = win_total_bytes.saturating_sub(old_tot);
                win_video_bytes = win_video_bytes.saturating_sub(old_vid);
            } else {
                break;
            }
        }

        let mux_mbps = (win_total_bytes as f64 * 8.0) / 1_000_000.0;
        let video_mbps = (win_video_bytes as f64 * 8.0) / 1_000_000.0;
        if mux_mbps > report.pstd_analysis.peak_mux_mbps {
            report.pstd_analysis.peak_mux_mbps = mux_mbps;
        }
        if video_mbps > report.pstd_analysis.peak_video_mbps {
            report.pstd_analysis.peak_video_mbps = video_mbps;
        }
        if mux_mbps > 10.10 && !bitrate_spike_reported {
            report.push(
                Severity::Error,
                "DVD-VOB-013",
                &loc,
                format!(
                    "1-second combined mux bitrate spike {mux_mbps:.2} Mbps exceeds DVD-Video 10.08 Mbps ceiling"
                ),
            );
            bitrate_spike_reported = true;
        }

        if sec_idx % sample_stride == 0 || sec_idx + 1 == count {
            let rel_sec = scr_27mhz.saturating_sub(first_scr_27mhz.unwrap_or(scr_27mhz)) as f64
                / 27_000_000.0;
            let max_aud_pct = aud_chs
                .iter()
                .map(ReplayChannel::occupancy_pct)
                .fold(0.0f64, f64::max);
            raw_samples.push(PstdTelemetryPoint {
                time_sec: time_offset_sec + rel_sec,
                mux_mbps,
                video_mbps,
                video_buf_pct: vid_ch.occupancy_pct(),
                audio_buf_pct: max_aud_pct,
                spu_buf_pct: spu_ch.occupancy_pct(),
            });
        }
    }

    report.pstd_analysis.total_packs += count;
    report.pstd_analysis.peak_video_buf_bytes =
        report.pstd_analysis.peak_video_buf_bytes.max(vid_ch.peak);
    let max_aud_peak = aud_chs.iter().map(|c| c.peak).max().unwrap_or(0);
    report.pstd_analysis.peak_audio_buf_bytes =
        report.pstd_analysis.peak_audio_buf_bytes.max(max_aud_peak);
    report.pstd_analysis.peak_spu_buf_bytes =
        report.pstd_analysis.peak_spu_buf_bytes.max(spu_ch.peak);

    if !raw_samples.is_empty() {
        let analysis = &mut report.pstd_analysis;
        if analysis.timelines.iter().all(|t| count > t.packs) {
            analysis.samples.clone_from(&raw_samples);
        }
        analysis.timelines.push(report::VobTimeline {
            label: label.to_owned(),
            packs: count,
            samples: raw_samples,
        });
    }
}

/// Checks pre, post and referenced cell commands for GPRMs read but never written (`DVD-VM-029`).
pub fn verify_disc_gprm_usage(vmg: &VmgIfo, vts_list: &[VtsIfo], report: &mut VerificationReport) {
    let mut written_mask: u16 = 0;
    let mut read_locs: Vec<(u8, String)> = Vec::new();

    let mut scan_pgc = |pgc: &Pgc, loc: &str| {
        for &cmd in pgc
            .commands
            .pre_commands
            .iter()
            .chain(&pgc.commands.post_commands)
            .chain(cell_commands_with_usage(pgc).filter_map(|(_, cmd, used)| used.then_some(cmd)))
        {
            let Ok(inst) = decode(cmd) else {
                continue;
            };
            let (reads, writes) = gprm_rw_masks(inst);
            written_mask |= writes;
            for reg in 0..16u8 {
                if (reads & (1 << reg)) != 0 {
                    read_locs.push((reg, loc.to_string()));
                }
            }
        }
    };

    scan_pgc(&vmg.first_play_pgc, "VIDEO_TS.IFO/FP_PGC");
    if let Some(ut) = &vmg.vmgm_pgci_ut {
        for (lu_i, lu) in ut.units.iter().enumerate() {
            for (p_i, e) in lu.pgcit.entries.iter().enumerate() {
                scan_pgc(
                    &e.pgc,
                    &format!("VIDEO_TS.IFO/VMGM/LU[{lu_i}]/PGC[{}]", p_i + 1),
                );
            }
        }
    }
    for (v_i, vts) in vts_list.iter().enumerate() {
        let vts_nr = v_i + 1;
        if let Some(ut) = &vts.vtsm_pgci_ut {
            for (lu_i, lu) in ut.units.iter().enumerate() {
                for (p_i, e) in lu.pgcit.entries.iter().enumerate() {
                    scan_pgc(
                        &e.pgc,
                        &format!("VTS_{vts_nr:02}_0.IFO/VTSM/LU[{lu_i}]/PGC[{}]", p_i + 1),
                    );
                }
            }
        }
        for (p_i, e) in vts.pgcit.entries.iter().enumerate() {
            scan_pgc(
                &e.pgc,
                &format!("VTS_{vts_nr:02}_0.IFO/VTS_PGCIT/PGC[{}]", p_i + 1),
            );
        }
    }

    let mut warned_regs: u16 = 0;
    for (reg, loc) in read_locs {
        if (written_mask & (1 << reg)) == 0 && (warned_regs & (1 << reg)) == 0 {
            warned_regs |= 1 << reg;
            report.push(
                Severity::Warning,
                "DVD-VM-029",
                loc,
                format!("GPRM g{reg} is read but never written in any PGC on the disc"),
            );
        }
    }
}

fn gprm_rw_masks(inst: Instruction) -> (u16, u16) {
    use quark_vm::isa::{Operand, Reg, SetOp, SetSystemOp};
    let mut reads = 0u16;
    let mut writes = 0u16;
    let mut mark_cond = |cond: Option<quark_vm::isa::Condition>| {
        if let Some(c) = cond {
            if let Reg::Gprm(n) = c.lhs {
                reads |= 1 << (n & 0x0F);
            }
            if let Operand::Reg(Reg::Gprm(n)) = c.rhs {
                reads |= 1 << (n & 0x0F);
            }
        }
    };
    match inst {
        Instruction::Nop => {}
        Instruction::Goto { cond, .. }
        | Instruction::Break { cond }
        | Instruction::SetTmpPml { cond, .. }
        | Instruction::Link { cond, .. }
        | Instruction::JumpCall { cond, .. } => mark_cond(cond),
        Instruction::Set {
            dst_gprm,
            op,
            src,
            cond,
            ..
        } => {
            mark_cond(cond);
            writes |= 1 << (dst_gprm & 0x0F);
            if op != SetOp::Mov {
                reads |= 1 << (dst_gprm & 0x0F);
            }
            if let Operand::Reg(Reg::Gprm(n)) = src {
                reads |= 1 << (n & 0x0F);
                if op == SetOp::Swp {
                    writes |= 1 << (n & 0x0F);
                }
            }
        }
        Instruction::SetSystem { op, cond, .. } => {
            mark_cond(cond);
            match op {
                SetSystemOp::SetStn { audio, subp, angle } => {
                    for o in [audio, subp, angle].into_iter().flatten() {
                        if let Operand::Reg(Reg::Gprm(n)) = o {
                            reads |= 1 << (n & 0x0F);
                        }
                    }
                }
                SetSystemOp::SetNvtTimer { seconds, .. } => {
                    if let Operand::Reg(Reg::Gprm(n)) = seconds {
                        reads |= 1 << (n & 0x0F);
                    }
                }
                SetSystemOp::SetGprmMode { dst_gprm, src, .. } => {
                    writes |= 1 << (dst_gprm & 0x0F);
                    if let Operand::Reg(Reg::Gprm(n)) = src {
                        reads |= 1 << (n & 0x0F);
                    }
                }
                SetSystemOp::SetAmxmd(o) | SetSystemOp::SetHlBtn(o) => {
                    if let Operand::Reg(Reg::Gprm(n)) = o {
                        reads |= 1 << (n & 0x0F);
                    }
                }
            }
        }
    }
    (reads, writes)
}

fn verify_hli(
    hli: &quark_spec::vob::Hli,
    domain: VmDomain,
    vmg: &VmgIfo,
    loc: &str,
    report: &mut VerificationReport,
) {
    let groups = hli.gi.btn_md_groups.max(1);
    let max_btns = 36 / usize::from(groups);
    let declared = usize::from(hli.gi.nr_of_buttons);
    let n = hli.gi.nr_of_buttons;

    if declared > max_btns {
        report.push(
            Severity::Error,
            "DVD-HLI-001",
            loc,
            format!(
                "{declared} buttons exceeds hardware limit of {max_btns} for {groups} display mode group(s)"
            ),
        );
    }

    // PgcEdit HLI parameter checks (lines 1369..1406)
    if hli.gi.nr_of_numeric_buttons > n {
        report.push(
            Severity::Error,
            "DVD-HLI-005",
            loc,
            format!(
                "numerically selectable buttons ({}) > number of buttons ({n})",
                hli.gi.nr_of_numeric_buttons
            ),
        );
    }
    if hli.gi.forced_selected_btn > n {
        report.push(
            Severity::Error,
            "DVD-HLI-006",
            loc,
            format!(
                "forced_selected_btn ({}) > number of buttons ({n})",
                hli.gi.forced_selected_btn
            ),
        );
    }
    if hli.gi.forced_activated_btn != 63 && hli.gi.forced_activated_btn > n {
        report.push(
            Severity::Error,
            "DVD-HLI-007",
            loc,
            format!(
                "forced_activated_btn ({}) > number of buttons ({n})",
                hli.gi.forced_activated_btn
            ),
        );
    }

    let btn_ctx = PgcVerifyCtx {
        domain,
        pgc_index: 0,
        num_pgcs_in_domain: 0,
        max_audio_streams: 8,
        max_subp_streams: 32,
        vmg,
        title_pgc_ttns: None,
    };

    for group in 0..usize::from(groups) {
        let group_loc;
        let loc = if group == 0 {
            loc
        } else {
            group_loc = format!("{loc}/Group[{}]", group + 1);
            &group_loc
        };
        let buttons = hli.button_group(group);
        for (i, btn) in buttons.iter().enumerate() {
            let bloc = format!("{loc}/Btn[{}]", i + 1);
            if btn.x_start >= btn.x_end || btn.y_start >= btn.y_end {
                report.push(
                    Severity::Error,
                    "DVD-HLI-002",
                    &bloc,
                    format!(
                        "degenerate button rectangle ({},{})..({},{})",
                        btn.x_start, btn.y_start, btn.x_end, btn.y_end
                    ),
                );
            }
            if btn.x_end > 720 || btn.y_end > 576 {
                report.push(
                    Severity::Error,
                    "DVD-HLI-002",
                    &bloc,
                    format!(
                        "button bounds ({},{}) exceed DVD frame dimensions",
                        btn.x_end, btn.y_end
                    ),
                );
            }
            for (dir_name, target) in [
                ("up", btn.up),
                ("down", btn.down),
                ("left", btn.left),
                ("right", btn.right),
            ] {
                if target > n {
                    report.push(
                        Severity::Error,
                        "DVD-HLI-004",
                        &bloc,
                        format!(
                            "{dir_name} routing targets button {target}, but only {n} buttons exist"
                        ),
                    );
                }
            }
            verify_vm_command(
                btn.command,
                CmdArea::Button,
                1,
                1,
                None,
                btn_ctx,
                &bloc,
                report,
            );
        }

        // Check pairwise button overlap
        for i in 0..buttons.len() {
            for j in (i + 1)..buttons.len() {
                if buttons[i].overlaps(&buttons[j]) {
                    report.push(
                        Severity::Warning,
                        "DVD-HLI-003",
                        loc,
                        format!(
                            "button {} and button {} bounding boxes overlap",
                            i + 1,
                            j + 1
                        ),
                    );
                }
            }
        }

        // Button accessibility BFS check (inspired by PgcEdit menued.tcl verify_all_buttons_accessibility)
        if n > 1 {
            let start = if hli.gi.forced_selected_btn >= 1 && hli.gi.forced_selected_btn <= n {
                hli.gi.forced_selected_btn
            } else {
                1
            };
            let mut visited: HashSet<u8> = HashSet::new();
            let mut queue: VecDeque<u8> = VecDeque::new();
            visited.insert(start);
            queue.push_back(start);
            while let Some(cur) = queue.pop_front() {
                if let Some(btn) = buttons.get(usize::from(cur - 1)) {
                    for next in [btn.up, btn.down, btn.left, btn.right] {
                        if next >= 1 && next <= n && visited.insert(next) {
                            queue.push_back(next);
                        }
                    }
                }
            }
            for btn_nr in 1..=n {
                if !visited.contains(&btn_nr) {
                    report.push(
                    Severity::Warning,
                    "DVD-HLI-008",
                    loc,
                    format!(
                        "button {btn_nr} is unreachable via directional remote routing from button {start}"
                    ),
                );
                }
            }
        }
    }
}

#[cfg(test)]
mod audio_replay_tests {
    use super::{ReplayChannel, replay_ac3_pack};

    #[test]
    fn private_pts_applies_after_the_continuation_bytes() {
        // Last 600 bytes of the preceding AC-3 frame, then the start of a 448 kb/s frame.
        let mut packet = vec![0x80, 1, 0x02, 0x59];
        packet.resize(604, 0);
        packet.extend_from_slice(&[0x0b, 0x77, 0, 0, 30]);
        packet.resize(1404, 0);
        let mut channel = ReplayChannel::new(4096);
        assert_eq!(
            replay_ac3_pack(&mut channel, 20_001, 22_880, &packet),
            Some((true, false, 20_000))
        );
        channel.drain(20_001);
        assert_eq!(channel.occ, 800);
        channel.drain(22_880);
        assert_eq!(channel.occ, 0);
        packet[2] = 0xff;
        assert!(replay_ac3_pack(&mut channel, 20_001, 22_880, &packet).is_none());
        assert_eq!(channel.occ, 0);
    }
}
