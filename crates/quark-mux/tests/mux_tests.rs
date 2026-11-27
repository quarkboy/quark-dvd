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

    let last = out.vobu_sectors[4] as usize * SECTOR_SIZE;
    let terminal = NavPack::parse(&out.vob_bytes[last..last + SECTOR_SIZE]).unwrap();
    assert_eq!(terminal.dsi.sml_pbi.nxt_ilvu_sa, u32::MAX);
    assert_eq!(terminal.dsi.sml_pbi.nxt_ilvu_sz, u16::MAX);
    assert_eq!(terminal.dsi.sml_agli[1].address, 0x7fff_ffff);
    assert_eq!(terminal.dsi.sml_agli[2].address, 0);
    assert_ne!(terminal.dsi.c_eltm, nav0.dsi.c_eltm);
    assert_eq!(
        terminal.dsi.prev_vobu,
        0x8000_0000 | (out.vobu_sectors[4] - out.vobu_sectors[2])
    );
    let mut desynchronized = angles.clone();
    desynchronized[1].video_info.gops[1].duration_ticks += 3003;
    assert!(mux_multi_angle_vob(&desynchronized).is_err());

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

fn reordered_video_with_picture_sizes(groups: &[&[usize]]) -> Vec<u8> {
    let order = [2u16, 0, 1, 5, 3, 4, 8, 6, 7, 11, 9, 10];
    let template = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 1, 1);
    let picture = template.windows(4).position(|p| p == [0, 0, 1, 0]).unwrap();
    let mut video = Vec::new();
    for &sizes in groups {
        video.extend_from_slice(&template[..picture]);
        for (i, size) in sizes.iter().copied().enumerate() {
            let start = video.len();
            video.extend_from_slice(&template[picture..template.len() - 4]);
            let kind = if i == 0 {
                1
            } else if i % 3 == 0 {
                2
            } else {
                3
            };
            let header = (order[i] << 6) | (kind << 3);
            video[start + 4..start + 6].copy_from_slice(&header.to_be_bytes());
            video.resize(start + size, 0x55);
        }
    }
    video.extend_from_slice(&[0, 0, 1, 0xb7]);
    video
}

#[test]
fn video_buffer_wait_services_448k_ac3_before_its_deadline() {
    // Two reordered GOPs sharing a VOBU, with a quiet lead-in followed by a
    // burst of large pictures. Only the frame lengths and order matter here.
    let quiet = [8788, 576, 576, 576, 576, 576, 576, 576, 576, 576, 576, 576];
    let burst = [
        85972, 1984, 1984, 32384, 36864, 36928, 36544, 36352, 36096, 45888, 35392, 35172,
    ];
    let video = reordered_video_with_picture_sizes(&[&quiet, &burst]);
    let mut frame = build_synthetic_ac3_stream(1);
    frame[4] = 30; // 448 kb/s at 48 kHz
    frame.resize(1792, 0);
    let audio = frame.repeat(25);
    let output = mux_vob(&MuxJob {
        video_data: &video,
        video_info: analyze_mpeg2_video(&video).unwrap(),
        audio_tracks: vec![MuxAudioTrack {
            data: &audio,
            info: quark_es::audio::analyze_audio_auto(&audio).unwrap(),
        }],
        spu_events: vec![],
        vob_id: 1,
        cell_start_gops: vec![0],
        hli: None,
        uop_ctl: PuoMask(0),
        initial_ptm: DEFAULT_INITIAL_PTM,
    })
    .unwrap();
    assert_eq!(output.pstd_stats.underflow_count, 0);
    assert_eq!(output.pstd_stats.overflow_count, 0);
    assert_eq!(
        quark_mux::demux::demux_vob(&output.vob_bytes)
            .unwrap()
            .ac3_tracks[&0x80],
        audio
    );
}

#[test]
fn five_commentary_tracks_share_disc_bandwidth_without_missing_deadlines() {
    // Five 192 kbps tracks beside 8.2 Mbps video fit when two AC-3 frames
    // share a sector. One sector per frame eventually misses the video DTS.
    let headers = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 72, 12);
    let mut video = Vec::new();
    let mut start = 0;
    for (picture, (offset, _)) in headers
        .windows(4)
        .enumerate()
        .filter(|(_, code)| *code == [0, 0, 1, 1])
        .enumerate()
    {
        let end = offset + 8;
        video.extend_from_slice(&headers[start..end]);
        video.resize(
            video.len() + if picture % 2 == 0 { 33_000 } else { 35_000 },
            0x55,
        );
        start = end;
    }
    video.extend_from_slice(&headers[start..]);
    let audio = build_synthetic_ac3_stream(900);
    let track = MuxAudioTrack {
        data: &audio,
        info: analyze_ac3(&audio).unwrap(),
    };
    let output = mux_vob(&MuxJob {
        video_data: &video,
        video_info: analyze_mpeg2_video(&video).unwrap(),
        audio_tracks: vec![track; 5],
        spu_events: vec![],
        vob_id: 1,
        cell_start_gops: vec![0],
        hli: None,
        uop_ctl: PuoMask(0),
        initial_ptm: DEFAULT_INITIAL_PTM,
    })
    .unwrap();
    let demuxed = quark_mux::demux::demux_vob(&output.vob_bytes).unwrap();
    for stream in 0x80..0x85 {
        assert_eq!(demuxed.ac3_tracks[&stream], audio);
    }
}

#[test]
fn held_still_keeps_audio_only_vobu_and_its_button_state() {
    use quark_mux::{MenuHighlight, VobuTiming, mux_vob_with_layout};
    use quark_spec::vob::Hli;
    let video = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 2, 1);
    let audio = build_synthetic_ac3_stream(46);
    let timing = [
        VobuTiming {
            gop: 0,
            cell: 1,
            ticks: 45_000,
        },
        VobuTiming {
            gop: 1,
            cell: 1,
            ticks: 45_000,
        },
        VobuTiming {
            gop: 1,
            cell: 2,
            ticks: 45_000,
        },
    ];
    let highlights: Vec<_> = timing
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let mut hli = Hli::default();
            hli.gi.hli_ss = 1;
            hli.gi.forced_selected_btn = i as u8 + 1;
            MenuHighlight {
                gop: v.gop,
                source_ptm: DEFAULT_INITIAL_PTM + i as u32 * 45_000,
                hli,
            }
        })
        .collect();
    let output = mux_vob_with_layout(
        &MuxJob {
            video_data: &video,
            video_info: analyze_mpeg2_video(&video).unwrap(),
            audio_tracks: vec![MuxAudioTrack {
                data: &audio,
                info: analyze_ac3(&audio).unwrap(),
            }],
            spu_events: vec![],
            vob_id: 1,
            cell_start_gops: vec![0, 1],
            hli: None,
            uop_ctl: PuoMask(0),
            initial_ptm: DEFAULT_INITIAL_PTM,
        },
        &highlights,
        &timing,
        &[],
    )
    .unwrap();
    assert_eq!(output.duration_ticks, 135_000);
    assert_eq!(output.vobu_sectors.len(), 3);
    for (i, sector) in output.vobu_sectors.iter().enumerate() {
        let start = *sector as usize * SECTOR_SIZE;
        let nav = NavPack::parse(&output.vob_bytes[start..start + SECTOR_SIZE]).unwrap();
        assert_eq!(nav.pci.vobu_e_ptm - nav.pci.vobu_s_ptm, 45_000);
        assert_eq!(nav.pci.hli.gi.forced_selected_btn, i as u8 + 1);
        assert_eq!(nav.dsi.vobu_1stref_ea == 0, i == 1);
    }
    assert_eq!(
        quark_mux::demux::demux_vob(&output.vob_bytes)
            .unwrap()
            .ac3_tracks[&0x80],
        audio
    );
}

#[test]
fn motion_after_held_still_uses_its_own_decode_schedule() {
    use quark_mux::{VobuTiming, mux_vob_with_layout};
    let mut video = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 1, 1);
    video.extend(build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 1, 12));
    let mut timing = vec![VobuTiming {
        gop: 0,
        cell: 1,
        ticks: 45_000,
    }];
    timing.extend((0..13).map(|_| VobuTiming {
        gop: 1,
        cell: 1,
        ticks: 45_000,
    }));
    timing.push(VobuTiming {
        gop: 1,
        cell: 2,
        ticks: 36_036,
    });
    let out = mux_vob_with_layout(
        &MuxJob {
            video_data: &video,
            video_info: analyze_mpeg2_video(&video).unwrap(),
            audio_tracks: vec![],
            spu_events: vec![],
            vob_id: 1,
            cell_start_gops: vec![0, 1],
            hli: None,
            uop_ctl: PuoMask(0),
            initial_ptm: DEFAULT_INITIAL_PTM,
        },
        &[],
        &timing,
        &[],
    )
    .unwrap();
    assert_eq!(out.vobu_sectors.len(), 15);
    assert_eq!(out.pstd_stats.underflow_count, 0);
    let start = out.vobu_sectors[14] as usize * SECTOR_SIZE;
    let nav = NavPack::parse(&out.vob_bytes[start..start + SECTOR_SIZE]).unwrap();
    assert_eq!(nav.pci.vobu_s_ptm, DEFAULT_INITIAL_PTM + 14 * 45_000);
}

#[test]
fn scrambled_media_is_rejected_before_counting_gops() {
    use quark_mux::demux::{StreamingVobDemuxer, demux_vob};
    let dir = std::env::temp_dir().join(format!("quark_scrambled_media_{}", std::process::id()));
    for stream in [0xe0, 0xc0, 0xbd] {
        let mut sector = [0; SECTOR_SIZE];
        sector[..4].copy_from_slice(&[0, 0, 1, 0xba]);
        sector[14..27].copy_from_slice(&[0, 0, 1, stream, 0, 7, 0x80, 0, 0, 0, 0, 1, 0xb8]);
        assert!(demux_vob(&sector).is_ok());
        let mut streaming = StreamingVobDemuxer::new(&dir, &dir, &dir, "sample");
        for scrambling in [0x10, 0x20, 0x30] {
            sector[20] = 0x80 | scrambling;
            assert!(
                demux_vob(&sector)
                    .unwrap_err()
                    .to_string()
                    .contains("scrambled DVD media")
            );
            assert_eq!(
                streaming.feed_sector(&sector).unwrap_err().kind(),
                std::io::ErrorKind::InvalidData
            );
            assert_eq!(streaming.gop_count(), 0);
        }
    }
    assert!(!dir.exists());
}

#[test]
fn evangelion_subtitle_bursts_follow_video_deadlines_and_first_synci() {
    let source = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 4, 12);
    let mut video = Vec::new();
    let mut start = 0;
    for (offset, _) in source
        .windows(4)
        .enumerate()
        .filter(|(_, b)| *b == [0, 0, 1, 1])
    {
        video.extend_from_slice(&source[start..offset + 4]);
        video.resize(video.len() + 26_000, 0x55);
        start = offset + 4;
    }
    video.extend_from_slice(&source[start..]);
    let mut packet = vec![0xab; 18_000];
    packet[..2].copy_from_slice(&18_000u16.to_be_bytes());
    let cues = [(0, 0), (0, 48_000), (1, 26_000), (1, 62_000)];
    let job = MuxJob {
        video_data: &video,
        video_info: analyze_mpeg2_video(&video).unwrap(),
        audio_tracks: vec![],
        spu_events: cues
            .iter()
            .map(|&(stream_idx, pts_offset_ticks)| MuxSpuEvent {
                stream_idx,
                pts_offset_ticks,
                packet: packet.clone(),
            })
            .collect(),
        vob_id: 1,
        cell_start_gops: vec![0],
        hli: None,
        uop_ctl: PuoMask(0),
        initial_ptm: DEFAULT_INITIAL_PTM,
    };
    let out = mux_vob(&job).unwrap();
    let nav = NavPack::parse(&out.vob_bytes[..2048]).unwrap();
    let mut order = Vec::new();
    for (lbn, sector) in out
        .vob_bytes
        .as_chunks::<2048>()
        .0
        .iter()
        .enumerate()
        .take(nav.dsi.vobu_ea as usize + 1)
    {
        if sector[17] == 0xbd && sector[21] & 0x80 != 0 {
            let stream = sector[23 + usize::from(sector[22])] - 0x20;
            if !order.contains(&stream) {
                assert_eq!(nav.dsi.subp_synci[usize::from(stream)], lbn as u32);
            }
            order.push(stream);
        }
    }
    assert_eq!(order, [0, 1, 0, 1]);
    let streams = quark_mux::demux::demux_vob(&out.vob_bytes).unwrap();
    for (idx, offset) in cues {
        assert!(
            streams.spu_tracks[&(0x20 + idx)]
                .iter()
                .any(|e| e.pts_90khz == u64::from(DEFAULT_INITIAL_PTM) + offset
                    && e.packet == packet)
        );
    }
}

#[test]
fn split_ac3_frames_keep_their_bytes_and_access_unit_pointers() {
    let video = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 4, 12);
    let mut frame = build_synthetic_ac3_stream(1);
    frame[4] = 30;
    frame.resize(1792, 0x55);
    let audio = frame.repeat(40);
    let out = mux_vob(&MuxJob {
        video_data: &video,
        video_info: analyze_mpeg2_video(&video).unwrap(),
        audio_tracks: vec![MuxAudioTrack {
            data: &audio,
            info: analyze_ac3(&audio).unwrap(),
        }],
        spu_events: vec![],
        vob_id: 1,
        cell_start_gops: vec![0],
        hli: None,
        uop_ctl: PuoMask(0),
        initial_ptm: DEFAULT_INITIAL_PTM,
    })
    .unwrap();
    let mut consumed = 0;
    let mut split = false;
    for s in out
        .vob_bytes
        .as_chunks::<2048>()
        .0
        .iter()
        .filter(|s| s[17] == 0xbd)
    {
        let h = 23 + usize::from(s[22]);
        assert_eq!(s[h], 0x80);
        let payload = &s[h + 4..20 + usize::from(u16::from_be_bytes([s[18], s[19]]))];
        let starts: Vec<_> = (0..payload.len())
            .filter(|i| (consumed + i) % 1792 == 0)
            .collect();
        assert_eq!(s[h + 1] as usize, starts.len());
        assert_eq!(
            usize::from(u16::from_be_bytes([s[h + 2], s[h + 3]])),
            starts.first().map_or(0, |i| i + 1)
        );
        if let Some(&i) = starts.first() {
            let b = &s[23..28];
            let pts = (u64::from(b[0] >> 1 & 7) << 30)
                | (u64::from(b[1]) << 22)
                | (u64::from(b[2] >> 1) << 15)
                | (u64::from(b[3]) << 7)
                | u64::from(b[4] >> 1);
            assert_eq!(
                pts,
                u64::from(DEFAULT_INITIAL_PTM) + ((consumed + i) / 1792) as u64 * 2880
            );
            split |= i > 0;
        }
        assert_eq!(payload, &audio[consumed..consumed + payload.len()]);
        consumed += payload.len();
    }
    assert!(split);
    assert_eq!(consumed, audio.len());
}

#[test]
fn dual_448k_audio_keeps_reordered_video_on_time() {
    // Only the sizes and decode order from the high-bitrate VTS burst are reproduced.
    let video = reordered_video_with_picture_sizes(&[
        &[
            108_048, 6208, 7216, 30144, 9176, 7480, 38064, 2864, 20896, 39056, 5664, 4960,
        ],
        &[62080, 19368, 21832],
        &[
            50584, 10256, 7944, 88720, 4408, 19008, 106_544, 21752, 33856, 70968, 37176, 23016,
        ],
        &[
            130_760, 37000, 45088, 61352, 15016, 40464, 20728, 9768, 9208, 17312, 8944, 8760,
        ],
        &[
            117_368, 11312, 6560, 31432, 14744, 11136, 38424, 10264, 12520, 37912, 10112, 9872,
        ],
    ]);
    let mut frame = build_synthetic_ac3_stream(1);
    frame[4] = 30;
    frame.resize(1792, 0);
    let audio = frame.repeat(53);
    let track = MuxAudioTrack {
        data: &audio,
        info: analyze_ac3(&audio).unwrap(),
    };
    let out = mux_vob(&MuxJob {
        video_data: &video,
        video_info: analyze_mpeg2_video(&video).unwrap(),
        audio_tracks: vec![track; 2],
        spu_events: vec![],
        vob_id: 1,
        cell_start_gops: vec![0],
        hli: None,
        uop_ctl: PuoMask(0),
        initial_ptm: DEFAULT_INITIAL_PTM,
    })
    .unwrap();
    let streams = quark_mux::demux::demux_vob(&out.vob_bytes).unwrap();
    assert_eq!(streams.video_m2v, video);
    assert_eq!(streams.ac3_tracks[&0x80], audio);
    assert_eq!(streams.ac3_tracks[&0x81], audio);
    assert_eq!(
        (
            out.pstd_stats.underflow_count,
            out.pstd_stats.overflow_count
        ),
        (0, 0)
    );
}

#[test]
fn dense_video_pes_stamps_the_first_picture_start_and_preserves_cell_boundaries() {
    use quark_es::mpeg2::PictureType;
    let sizes = [
        2500, 200, 230, 3400, 850, 900, 2400, 260, 300, 2350, 740, 250,
    ];
    let video = reordered_video_with_picture_sizes(&[&sizes, &sizes]);
    let info = analyze_mpeg2_video(&video).unwrap();
    let mut expected = Vec::new();
    let mut previous_anchor = u64::from(DEFAULT_INITIAL_PTM) - 3003;
    let mut begin = u64::from(DEFAULT_INITIAL_PTM);
    for gop in &info.gops {
        for pic in &gop.pictures {
            let pts = begin + u64::from(pic.temporal_reference) * 3003;
            let dts = if pic.coding_type == PictureType::B {
                pts
            } else {
                std::mem::replace(&mut previous_anchor, pts)
            };
            expected.push((pic.offset, pts, dts));
        }
        begin += u64::from(gop.duration_ticks);
    }
    let boundary = info.gops[1].start_offset;
    let out = mux_vob(&MuxJob {
        video_data: &video,
        video_info: info,
        audio_tracks: vec![],
        spu_events: vec![],
        vob_id: 1,
        cell_start_gops: vec![0, 1],
        hli: None,
        uop_ctl: PuoMask(0),
        initial_ptm: DEFAULT_INITIAL_PTM,
    })
    .unwrap();
    let stamp = |b: &[u8]| {
        (u64::from((b[0] >> 1) & 7) << 30)
            | (u64::from(b[1]) << 22)
            | (u64::from(b[2] >> 1) << 15)
            | (u64::from(b[3]) << 7)
            | u64::from(b[4] >> 1)
    };
    let mut pos = 0;
    let mut multiple = false;
    let mut mixed_tail = false;
    for sector in out.vob_bytes.as_chunks::<2048>().0 {
        if NavPack::is_nav_pack(sector) {
            let nav = NavPack::parse(sector).unwrap();
            if nav.dsi.vobu_c_idn == 2 {
                assert_eq!(pos, boundary);
            }
            continue;
        }
        assert_eq!(sector[17], 0xe0);
        let end = 20 + usize::from(u16::from_be_bytes([sector[18], sector[19]]));
        let data = &sector[23 + usize::from(sector[22])..end];
        let stop = pos + data.len();
        assert_eq!(data, &video[pos..stop]);
        let starts: Vec<_> = expected
            .iter()
            .filter(|u| u.0 >= pos && u.0 < stop)
            .collect();
        if let Some(&&(code, pts, dts)) = starts.first() {
            assert_eq!(stamp(&sector[23..28]), pts);
            assert_eq!(sector[21] >> 6, if pts == dts { 2 } else { 3 });
            if pts != dts {
                assert_eq!(stamp(&sector[28..33]), dts);
            }
            assert!(starts.last().unwrap().0 + 4 <= stop);
            multiple |= starts.len() > 1;
            mixed_tail |= pos != 0 && pos != boundary && code > pos;
        } else {
            assert_eq!(sector[21] >> 6, 0);
        }
        pos = stop;
    }
    assert_eq!(pos, video.len());
    assert!(multiple && mixed_tail);
}

#[test]
fn dense_ac3_packets_stop_at_independently_addressable_cells() {
    let video = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 4, 12);
    let info = analyze_mpeg2_video(&video).unwrap();
    let first_cell_ticks = u64::from(info.gops[0].duration_ticks);
    let total_ticks = info.total_duration_ticks;
    let mut frame = build_synthetic_ac3_stream(1);
    frame[4] = 30;
    frame.resize(1792, 0x55);
    // Deliberately provide a longer audio asset than the authored title.
    let audio = frame.repeat(80);
    let out = mux_vob(&MuxJob {
        video_data: &video,
        video_info: info,
        audio_tracks: vec![MuxAudioTrack {
            data: &audio,
            info: analyze_ac3(&audio).unwrap(),
        }],
        spu_events: vec![],
        vob_id: 1,
        cell_start_gops: vec![0, 1],
        hli: None,
        uop_ctl: PuoMask(0),
        initial_ptm: DEFAULT_INITIAL_PTM,
    })
    .unwrap();
    let second = out.cell_entries[1].start_sector as usize * 2048;
    let first = quark_mux::demux::demux_vob(&out.vob_bytes[..second]).unwrap();
    let first_audio = &first.ac3_tracks[&0x80];
    assert!(first_audio.len() <= first_cell_ticks.div_ceil(2880) as usize * frame.len());
    let all = quark_mux::demux::demux_vob(&out.vob_bytes).unwrap();
    assert_eq!(
        all.ac3_tracks[&0x80],
        audio[..total_ticks.div_ceil(2880) as usize * frame.len()]
    );
}
