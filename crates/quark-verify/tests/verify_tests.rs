use std::fs;
use std::path::PathBuf;

use quark_fixtures::write_synthetic_disc;
use quark_spec::ifo::{VmgIfo, VtsIfo};
use quark_spec::types::VideoStandard;
use quark_spec::vm::VmCommand;
use quark_spec::vob::NavPack;
use quark_verify::{Severity, verify_video_ts};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("quark_dvd_test_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn synthetic_ntsc_and_pal_discs_pass_verification() {
    for (name, std) in [("ntsc", VideoStandard::Ntsc), ("pal", VideoStandard::Pal)] {
        let dir = temp_dir(name);
        write_synthetic_disc(&dir, std).unwrap();
        let report = verify_video_ts(&dir);
        assert!(
            report.is_ok(),
            "expected clean verification for {name}, got: {:#?}",
            report.diagnostics
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn detects_bup_mismatch_and_illegal_vm_jump() {
    let dir = temp_dir("broken_ifo");
    write_synthetic_disc(&dir, VideoStandard::Ntsc).unwrap();

    // Corrupt VIDEO_TS.BUP by flipping 1 byte
    let bup_path = dir.join("VIDEO_TS/VIDEO_TS.BUP");
    let mut bup = fs::read(&bup_path).unwrap();
    bup[100] ^= 0xFF;
    fs::write(&bup_path, &bup).unwrap();

    // Inject an illegal CallSS inside FP_PGC
    let ifo_path = dir.join("VIDEO_TS/VIDEO_TS.IFO");
    let mut vmg = VmgIfo::parse(&fs::read(&ifo_path).unwrap()).unwrap();
    vmg.first_play_pgc
        .commands
        .pre_commands
        .push(VmCommand::call_ss_vtsm(3, 1));
    fs::write(&ifo_path, vmg.serialize().unwrap()).unwrap();

    let report = verify_video_ts(&dir);
    assert!(!report.is_ok());
    assert!(report.diagnostics.iter().any(|d| d.code == "DVD-IFO-011"));
    assert!(report.diagnostics.iter().any(|d| d.code == "DVD-VM-012"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn love_hina_overlapping_buttons_are_advisory_but_invalid_routing_fails() {
    let dir = temp_dir("overlap_btn");
    write_synthetic_disc(&dir, VideoStandard::Ntsc).unwrap();

    let menu_vob_path = dir.join("VIDEO_TS/VTS_01_0.VOB");
    let mut vob = fs::read(&menu_vob_path).unwrap();
    let mut nav = NavPack::parse(&vob[..2048]).unwrap();
    // Love Hina's setup buttons 5 and 6 occupy almost the same rectangle.
    let buttons = &mut nav.pci.hli.buttons;
    (
        buttons[0].x_start,
        buttons[0].x_end,
        buttons[0].y_start,
        buttons[0].y_end,
    ) = (572, 647, 403, 442);
    (
        buttons[1].x_start,
        buttons[1].x_end,
        buttons[1].y_start,
        buttons[1].y_end,
    ) = (569, 648, 403, 444);
    // The disc has overlapping pairs with both shared and distinct actions.
    for action in [buttons[0].command, buttons[1].command] {
        nav.pci.hli.buttons[1].command = action;
        vob[..2048].copy_from_slice(&nav.serialize());
        fs::write(&menu_vob_path, &vob).unwrap();
        let report = verify_video_ts(&dir);
        assert!(report.is_ok(), "{:#?}", report.diagnostics);
        assert!(
            report
                .diagnostics
                .iter()
                .any(|d| d.code == "DVD-HLI-003" && d.severity == Severity::Warning)
        );
    }

    nav.pci.hli.buttons[1].right = 3;
    vob[..2048].copy_from_slice(&nav.serialize());
    fs::write(&menu_vob_path, &vob).unwrap();
    let report = verify_video_ts(&dir);
    assert!(
        report
            .diagnostics
            .iter()
            .any(|d| d.code == "DVD-HLI-004" && d.severity == Severity::Error)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn love_hina_resume_target_is_an_error_only_when_its_cell_command_is_selected() {
    let dir = temp_dir("unused_resume");
    write_synthetic_disc(&dir, VideoStandard::Ntsc).unwrap();
    let manager = dir.join("VIDEO_TS/VIDEO_TS.IFO");
    let mut vmg = VmgIfo::parse(&fs::read(&manager).unwrap()).unwrap();
    vmg.titles[0].nr_of_ptts = 1;
    let bytes = vmg.serialize().unwrap();
    fs::write(&manager, &bytes).unwrap();
    fs::write(manager.with_extension("BUP"), bytes).unwrap();
    let path = dir.join("VIDEO_TS/VTS_01_0.IFO");
    let mut vts = VtsIfo::parse(&fs::read(&path).unwrap()).unwrap();
    let pgc = &mut vts.pgcit.entries[0].pgc;
    pgc.cell_playback.truncate(1);
    pgc.cell_position.truncate(1);
    pgc.program_map.truncate(1);
    pgc.playback_time = pgc.cell_playback[0].playback_time;
    vts.ptt_srpt.titles[0].truncate(1);
    // The two cell commands from Love Hina's one-cell title PGC.
    pgc.commands.cell_commands = vec![
        VmCommand([0x20, 1, 0, 0, 0, 0, 0, 0x0d]),
        VmCommand([0x30, 8, 0, 1, 8, 0xc0, 0, 0]), // CallSS VMGM PGC 1, resume cell 8
    ];
    for reference in [0, 1, 2, 3] {
        vts.pgcit.entries[0].pgc.cell_playback[0].cell_cmd_nr = reference;
        let bytes = vts.serialize().unwrap();
        fs::write(&path, &bytes).unwrap();
        fs::write(path.with_extension("BUP"), bytes).unwrap();

        let report = verify_video_ts(&dir);
        assert_eq!(report.is_ok(), reference < 2, "{:#?}", report.diagnostics);
        for nr in 1..=2 {
            let suffix = format!("/CellCmd[{nr}]");
            assert_eq!(
                report.diagnostics.iter().any(|d| d.code == "DVD-VM-028"
                    && d.severity == Severity::Warning
                    && d.location.ends_with(&suffix)),
                reference != nr
            );
        }
        assert_eq!(
            report.diagnostics.iter().any(|d| d.code == "DVD-VM-016"
                && d.severity == Severity::Error
                && d.message.contains("resume cell 8")),
            reference == 2
        );
        assert_eq!(
            report
                .diagnostics
                .iter()
                .any(|d| d.code == "DVD-CELL-007" && d.severity == Severity::Error),
            reference == 3
        );
    }

    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn detects_pgcedit_rules_unreachable_button_self_goto_and_illegal_fp_link() {
    let dir = temp_dir("pgcedit_rules");
    write_synthetic_disc(&dir, VideoStandard::Ntsc).unwrap();

    // 1. Corrupt VIDEO_TS.IFO: illegal non-zero NextPGCN in FP_PGC + self-loop Goto
    let ifo_path = dir.join("VIDEO_TS/VIDEO_TS.IFO");
    let bup_path = dir.join("VIDEO_TS/VIDEO_TS.BUP");
    let mut vmg = VmgIfo::parse(&fs::read(&ifo_path).unwrap()).unwrap();
    vmg.first_play_pgc.next_pgc_nr = 1;
    vmg.first_play_pgc
        .commands
        .pre_commands
        .push(VmCommand([0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02])); // Goto line 2 (self!)
    let bytes = vmg.serialize().unwrap();
    fs::write(&ifo_path, &bytes).unwrap();
    fs::write(&bup_path, &bytes).unwrap();

    // 2. Make Button 2 unreachable from Button 1 in VTS_01_0.VOB
    let menu_vob_path = dir.join("VIDEO_TS/VTS_01_0.VOB");
    let mut vob = fs::read(&menu_vob_path).unwrap();
    let mut nav = NavPack::parse(&vob[..2048]).unwrap();
    nav.pci.hli.buttons[0].up = 1;
    nav.pci.hli.buttons[0].down = 1;
    vob[..2048].copy_from_slice(&nav.serialize());
    fs::write(&menu_vob_path, &vob).unwrap();

    let report = verify_video_ts(&dir);
    assert!(!report.is_ok());
    assert!(report.diagnostics.iter().any(|d| d.code == "DVD-PGC-011"));
    assert!(report.diagnostics.iter().any(|d| d.code == "DVD-VM-021"));
    assert!(report.diagnostics.iter().any(|d| d.code == "DVD-HLI-008"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn detects_pstd_underflow_overflow_and_bitrate_spike() {
    use quark_spec::io::Writer;
    use quark_spec::vob::{DVD_MUX_RATE, PackHeader};
    use quark_verify::{VerificationReport, verify_vob_stream_deep};

    // Helper to build a single 2048-byte MPEG-2 video PES pack with explicit SCR & PTS
    let make_video_pack = |scr_base: u64, pts_90khz: u64| -> Vec<u8> {
        let mut w = Writer::with_capacity(2048);
        PackHeader {
            scr_base,
            scr_ext: 0,
            mux_rate: DVD_MUX_RATE,
            stuffing_len: 0,
        }
        .write(&mut w);
        // PES video (0xE0) with 5-byte PTS
        let payload_len = 2048 - 14 - 14; // 2020 bytes
        w.write_bytes(&[0x00, 0x00, 0x01, 0xE0]);
        w.write_u16((3 + 5 + payload_len) as u16);
        w.write_bytes(&[0x80, 0x80, 0x05]);
        let b0 = 0x20 | (((pts_90khz >> 29) as u8) & 0x0E) | 0x01;
        let b1 = ((pts_90khz >> 22) & 0xFF) as u8;
        let b2 = (((pts_90khz >> 14) as u8) & 0xFE) | 0x01;
        let b3 = ((pts_90khz >> 7) & 0xFF) as u8;
        let b4 = (((pts_90khz << 1) as u8) & 0xFE) | 0x01;
        w.write_bytes(&[b0, b1, b2, b3, b4]);
        w.write_zeros(payload_len);
        assert_eq!(w.len(), 2048);
        w.into_vec()
    };

    // 1. Underflow: SCR (90,000) > PTS (45,000) -> DVD-VOB-011
    let uf_vob = make_video_pack(90_000, 45_000);
    let mut rep_uf = VerificationReport::default();
    verify_vob_stream_deep(&uf_vob, "UNDERFLOW.VOB", &mut rep_uf);
    assert!(rep_uf.pstd_analysis.underflow_count >= 1);
    assert!(rep_uf.diagnostics.iter().any(|d| d.code == "DVD-VOB-011"));

    // 2. Overflow + 1-second bitrate spike: 630 video packs (~1.29 MB = 10.32 Mbps)
    //    all arriving inside 0.5 seconds with PTS far in the future -> DVD-VOB-012 & DVD-VOB-013
    let mut spike_vob = Vec::with_capacity(630 * 2048);
    for i in 0..630u64 {
        spike_vob.extend_from_slice(&make_video_pack(1_000 + i * 70, 500_000));
    }
    let mut rep_of = VerificationReport::default();
    verify_vob_stream_deep(&spike_vob, "SPIKE.VOB", &mut rep_of);
    assert!(rep_of.pstd_analysis.overflow_count >= 1);
    assert!(rep_of.pstd_analysis.peak_mux_mbps > 10.1);
    assert!(rep_of.diagnostics.iter().any(|d| d.code == "DVD-VOB-012"));
    assert!(rep_of.diagnostics.iter().any(|d| d.code == "DVD-VOB-013"));
    assert!(rep_of.pstd_analysis.samples.len() >= 2);
}
