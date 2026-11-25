use quark_es::audio::{analyze_ac3, build_synthetic_ac3_stream};
use quark_es::mpeg2::{analyze_mpeg2_video, build_synthetic_mpeg2_stream};
use quark_es::spu::{SpuEncodeConfig, encode_spu_packet};
use quark_mux::{DEFAULT_INITIAL_PTM, MuxAudioTrack, MuxJob, MuxSpuEvent, mux_vob};
use quark_spec::SECTOR_SIZE;
use quark_spec::types::{PuoMask, VideoStandard};
use quark_spec::vob::{NavPack, SYNCI_AUDIO_NONE, VOBU_SRI_NONE};

#[test]
fn mux_multi_cell_video_audio_spu_and_verify_nav_packs() {
    // 6 GOPs * 12 frames = 72 NTSC frames (~2.4 seconds), split into 2 cells (GOP 0..3, GOP 3..6)
    let video_data = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 6, 12);
    let video_info = analyze_mpeg2_video(&video_data).unwrap();
    assert!(video_info.is_dvd_compliant());

    // 80 AC-3 frames * 32 ms = 2.56 seconds
    let ac3_data = build_synthetic_ac3_stream(80);
    let ac3_info = analyze_ac3(&ac3_data).unwrap();
    assert!(ac3_info.is_dvd_compliant());

    let spu_pixels = vec![1u8; 64 * 16];
    let spu_pkt = encode_spu_packet(
        &spu_pixels,
        &SpuEncodeConfig {
            x_start: 50,
            y_start: 400,
            width: 64,
            height: 16,
            colors: [3, 2, 1, 0],
            contrast: [15, 15, 15, 0],
            forced: false,
            duration_ticks: Some(45_000),
        },
    )
    .unwrap();

    let job = MuxJob {
        video_data: &video_data,
        video_info,
        audio_tracks: vec![MuxAudioTrack {
            data: &ac3_data,
            info: ac3_info,
        }],
        spu_events: vec![MuxSpuEvent {
            stream_idx: 0,
            pts_offset_ticks: 0,
            packet: spu_pkt,
        }],
        vob_id: 1,
        cell_start_gops: vec![0, 3],
        hli: None,
        uop_ctl: PuoMask(0),
        initial_ptm: DEFAULT_INITIAL_PTM,
    };

    let out = mux_vob(&job).unwrap();
    assert_eq!(out.vob_bytes.len() % SECTOR_SIZE, 0);
    assert_eq!(out.cell_entries.len(), 2);
    assert!(out.vobu_sectors.len() >= 2);
    assert_eq!(out.pstd_stats.underflow_count, 0);
    assert_eq!(out.pstd_stats.overflow_count, 0);

    // Parse every NV_PCK and check LBN, VOBU_EA, SYNCI, and VOBU_SRI pointers
    let total_sectors = (out.vob_bytes.len() / SECTOR_SIZE) as u32;
    for &lbn in &out.vobu_sectors {
        let start = (lbn as usize) * SECTOR_SIZE;
        let slice = &out.vob_bytes[start..start + SECTOR_SIZE];
        assert!(NavPack::is_nav_pack(slice));
        let nav = NavPack::parse(slice).unwrap();
        assert_eq!(nav.pci.nv_pck_lbn, lbn);
        assert_eq!(nav.dsi.nv_pck_lbn, lbn);
        assert!(lbn + nav.dsi.vobu_ea < total_sectors);
        assert_eq!(nav.dsi.vobu_vob_idn, 1);

        // Verify audio SYNCI points to an actual sector inside this VOBU
        if nav.dsi.audio_synci[0] != SYNCI_AUDIO_NONE {
            assert!(u32::from(nav.dsi.audio_synci[0]) <= nav.dsi.vobu_ea);
        }

        // Verify next_vobu pointer lands on an actual NV_PCK
        if nav.dsi.next_vobu != VOBU_SRI_NONE {
            let next_lbn = lbn + (nav.dsi.next_vobu & 0x3FFF_FFFF);
            let ns = (next_lbn as usize) * SECTOR_SIZE;
            assert!(NavPack::is_nav_pack(&out.vob_bytes[ns..ns + SECTOR_SIZE]));
        }
    }

    // Verify first VOBU carries the SPU packet and records sp_synca[0] > 0
    let first_nav = NavPack::parse(&out.vob_bytes[..SECTOR_SIZE]).unwrap();
    assert!(
        first_nav.dsi.subp_synci[0] > 0 && first_nav.dsi.subp_synci[0] <= first_nav.dsi.vobu_ea
    );

    // Demux round-trip: extracted .m2v, .ac3, and .sup must match original inputs!
    let demuxed = quark_mux::demux::demux_vob(&out.vob_bytes).unwrap();
    assert_eq!(demuxed.nav_pack_count, out.vobu_sectors.len());
    assert_eq!(demuxed.video_m2v, video_data);
    assert!(demuxed.ac3_tracks[&0x80].len() >= 768);
    assert_eq!(demuxed.spu_tracks[&0x20].len(), 1);
    assert_eq!(
        demuxed.spu_tracks[&0x20][0].pts_90khz,
        u64::from(DEFAULT_INITIAL_PTM)
    );
}

#[test]
fn bov_injection_patches_hli_ss_transitions_in_title_vob() {
    use quark_mux::bov::{BovInterval, BovTrack, inject_bov_into_vob};
    use quark_spec::vm::VmCommand;
    use quark_spec::vob::{ButtonInfo, Hli, HliGi};

    let video_data = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 6, 12);
    let video_info = analyze_mpeg2_video(&video_data).unwrap();
    let mut out = mux_vob(&MuxJob {
        video_data: &video_data,
        video_info,
        audio_tracks: Vec::new(),
        spu_events: Vec::new(),
        vob_id: 1,
        cell_start_gops: vec![0],
        hli: None,
        uop_ctl: PuoMask(0),
        initial_ptm: DEFAULT_INITIAL_PTM,
    })
    .unwrap();
    assert!(out.vobu_sectors.len() >= 3);

    // Read VOBU 1 and VOBU 2 presentation bounds
    let nav1 = NavPack::parse(
        &out.vob_bytes[(out.vobu_sectors[1] as usize) * SECTOR_SIZE
            ..(out.vobu_sectors[1] as usize + 1) * SECTOR_SIZE],
    )
    .unwrap();
    let nav2 = NavPack::parse(
        &out.vob_bytes[(out.vobu_sectors[2] as usize) * SECTOR_SIZE
            ..(out.vobu_sectors[2] as usize + 1) * SECTOR_SIZE],
    )
    .unwrap();

    let spu_pkt = encode_spu_packet(
        &vec![1u8; 32 * 16],
        &SpuEncodeConfig {
            x_start: 100,
            y_start: 100,
            width: 32,
            height: 16,
            colors: [3, 2, 1, 0],
            contrast: [15, 15, 15, 0],
            forced: true,
            duration_ticks: Some(45_000),
        },
    )
    .unwrap();

    let bov_hli = Hli {
        gi: HliGi {
            hli_ss: 1,
            hli_s_ptm: nav1.pci.vobu_s_ptm,
            hli_e_ptm: nav2.pci.vobu_e_ptm,
            btn_se_e_ptm: nav2.pci.vobu_e_ptm,
            btn_md_groups: 1,
            btn_group_types: [1, 0, 0],
            btn_offset: 0,
            nr_of_buttons: 1,
            nr_of_numeric_buttons: 1,
            forced_selected_btn: 1,
            forced_activated_btn: 0,
        },
        color_schemes: [(0x1230_FF00, 0x2310_FF00), (0, 0), (0, 0)],
        buttons: vec![ButtonInfo {
            color_scheme: 1,
            x_start: 100,
            x_end: 220,
            auto_action: false,
            y_start: 100,
            y_end: 140,
            up: 1,
            down: 1,
            left: 1,
            right: 1,
            command: VmCommand::jump_vts_tt(1),
        }],
    };

    let track = BovTrack {
        intervals: vec![BovInterval {
            start_ptm: nav1.pci.vobu_s_ptm,
            select_end_ptm: nav2.pci.vobu_e_ptm,
            end_ptm: nav2.pci.vobu_e_ptm,
            hli: bov_hli,
            spu_stream_idx: 0,
            spu_packet: spu_pkt,
        }],
    };

    assert_eq!(track.to_spu_events(DEFAULT_INITIAL_PTM).len(), 1);
    let patched = inject_bov_into_vob(&mut out.vob_bytes, &track).unwrap();
    assert_eq!(patched, 2);

    let p0 = NavPack::parse(&out.vob_bytes[..SECTOR_SIZE]).unwrap();
    let p1 = NavPack::parse(
        &out.vob_bytes[(out.vobu_sectors[1] as usize) * SECTOR_SIZE
            ..(out.vobu_sectors[1] as usize + 1) * SECTOR_SIZE],
    )
    .unwrap();
    let p2 = NavPack::parse(
        &out.vob_bytes[(out.vobu_sectors[2] as usize) * SECTOR_SIZE
            ..(out.vobu_sectors[2] as usize + 1) * SECTOR_SIZE],
    )
    .unwrap();
    assert_eq!(p0.pci.hli.gi.hli_ss, 0);
    assert_eq!(p1.pci.hli.gi.hli_ss, 1);
    assert_eq!(p2.pci.hli.gi.hli_ss, 2);
    assert_eq!(p1.pci.hli.buttons.len(), 1);
}

#[test]
fn multi_angle_ilvu_and_seamless_branching() {
    use quark_mux::ilvu::{
        AngleStreamSpec, BranchStorySpec, ilvu_flags, mux_multi_angle_vob, plan_ilvu_interleaving,
        plan_seamless_branching,
    };

    let v1 = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 3, 12);
    let v2 = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 3, 12);
    let i1 = analyze_mpeg2_video(&v1).unwrap();
    let i2 = analyze_mpeg2_video(&v2).unwrap();

    let angles = vec![
        AngleStreamSpec {
            angle_nr: 1,
            video_data: &v1,
            video_info: i1.clone(),
        },
        AngleStreamSpec {
            angle_nr: 2,
            video_data: &v2,
            video_info: i2.clone(),
        },
    ];

    let plan = plan_ilvu_interleaving(&angles).unwrap();
    assert_eq!(plan.angle_count, 2);
    assert_eq!(plan.blocks.len(), 6);
    assert!(plan.blocks[0].next_ilvu_lbn.is_some());
    assert!(plan.blocks[4].next_ilvu_lbn.is_none());

    // Enforce multi-angle bitrate ceiling (2 angles <= 8.0 Mbps)
    let mut over_rate = i2;
    over_rate.bitrate_bps = 8_500_000;
    let bad_angles = vec![
        AngleStreamSpec {
            angle_nr: 1,
            video_data: &v1,
            video_info: i1,
        },
        AngleStreamSpec {
            angle_nr: 2,
            video_data: &v2,
            video_info: over_rate,
        },
    ];
    assert!(plan_ilvu_interleaving(&bad_angles).is_err());

    // Mux interleaved multi-angle VOB and verify SML_PBI / SML_AGLI / NSML_AGLI pointers
    let out = mux_multi_angle_vob(&angles).unwrap();
    assert_eq!(out.vob_bytes.len() % SECTOR_SIZE, 0);
    assert_eq!(out.vobu_sectors.len(), 6);
    assert_eq!(out.cell_entries.len(), 2);

    let nav0 = NavPack::parse(&out.vob_bytes[..SECTOR_SIZE]).unwrap();
    assert_eq!(
        nav0.dsi.sml_pbi.category,
        ilvu_flags::ILVU | ilvu_flags::UNIT_START | ilvu_flags::UNIT_END
    );
    assert!(nav0.dsi.sml_pbi.nxt_ilvu_sa > 0);
    let next_angle2_lbn = nav0.dsi.nv_pck_lbn + nav0.dsi.sml_agli[1].address;
    assert_eq!(next_angle2_lbn, out.vobu_sectors[3]);
    assert_eq!(nav0.pci.nsml_agli[1], nav0.dsi.sml_agli[1].address);
    let dst_start = (next_angle2_lbn as usize) * SECTOR_SIZE;
    assert!(NavPack::is_nav_pack(
        &out.vob_bytes[dst_start..dst_start + SECTOR_SIZE]
    ));

    // Seamless branching planner
    let stories = vec![
        BranchStorySpec {
            title_name: "Theatrical Cut".to_string(),
            cell_sequence: vec![(1, 1), (1, 2), (1, 4)],
        },
        BranchStorySpec {
            title_name: "Director's Cut".to_string(),
            cell_sequence: vec![(1, 1), (1, 3), (1, 4)],
        },
    ];
    let branch_plan = plan_seamless_branching(&stories).unwrap();
    assert_eq!(branch_plan.angle_count, 2);
    assert_eq!(branch_plan.blocks.len(), 2);
}
