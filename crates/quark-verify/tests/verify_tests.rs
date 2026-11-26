use std::fs;
use std::path::PathBuf;

use quark_fixtures::write_synthetic_disc;
use quark_spec::ifo::VmgIfo;
use quark_spec::types::VideoStandard;
use quark_spec::vm::VmCommand;
use quark_spec::vob::NavPack;
use quark_verify::verify_video_ts;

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
fn detects_overlapping_menu_buttons() {
    let dir = temp_dir("overlap_btn");
    write_synthetic_disc(&dir, VideoStandard::Ntsc).unwrap();

    let menu_vob_path = dir.join("VIDEO_TS/VTS_01_0.VOB");
    let mut vob = fs::read(&menu_vob_path).unwrap();
    let mut nav = NavPack::parse(&vob[..2048]).unwrap();
    // Make Button 2 overlap Button 1
    nav.pci.hli.buttons[1].y_start = 180;
    vob[..2048].copy_from_slice(&nav.serialize());
    fs::write(&menu_vob_path, &vob).unwrap();

    let report = verify_video_ts(&dir);
    assert!(!report.is_ok());
    assert!(report.diagnostics.iter().any(|d| d.code == "DVD-HLI-003"));

    let _ = fs::remove_dir_all(&dir);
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
