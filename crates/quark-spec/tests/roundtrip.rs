use quark_spec::ifo::{
    CellAddrEntry, CellAddrTable, MenuLanguageUnit, PgcEntry, PgciUt, Pgcit, PttEntry, TimeMap,
    TitleInfo, VmgIfo, VobuAddrMap, VtsIfo, VtsPttSrpt, VtsTmapti,
};
use quark_spec::io::{Reader, Writer};
use quark_spec::pgc::{CellPlayback, CellPosition, Pgc, PgcCommandTable};
use quark_spec::spu::{
    SpuCommand, decode_rle_scanline, encode_rle_scanline, parse_dcsq_commands, write_dcsq_commands,
};
use quark_spec::types::{
    AudioAttributes, DvdTime, FrameRate, PuoMask, SubpictureAttributes, VideoAttributes,
};
use quark_spec::vm::{BranchTarget, VmCommand};
use quark_spec::vob::{
    ButtonInfo, DVD_MUX_RATE, DsiPacket, Hli, HliGi, NavPack, PackHeader, PciPacket,
    SYNCI_AUDIO_ABSENT, SmlAgliEntry, SmlPbi, VOBU_SRI_NO_VIDEO, VOBU_SRI_NONE,
};
use quark_spec::{DVD_SPEC_VERSION_1_1, SECTOR_SIZE};

#[test]
fn dvd_time_and_attributes_roundtrip() {
    let time = DvdTime {
        hours: 1,
        minutes: 23,
        seconds: 45,
        frames: 19,
        frame_rate: FrameRate::Ntsc2997,
    };
    let mut writer = Writer::new();
    time.write(&mut writer);
    let mut reader = Reader::new(writer.as_slice());
    assert_eq!(DvdTime::parse(&mut reader).unwrap(), time);

    let video = VideoAttributes::ntsc_16x9_mpeg2();
    assert_eq!(VideoAttributes::from_u16(video.to_u16()), video);

    let audio = AudioAttributes::ac3_stereo(*b"en");
    let mut writer = Writer::new();
    audio.write(&mut writer);
    let mut reader = Reader::new(writer.as_slice());
    assert_eq!(AudioAttributes::parse(&mut reader).unwrap(), audio);
}

#[test]
fn vm_command_decode_and_disassemble() {
    let cmd = VmCommand::jump_tt(3);
    assert_eq!(cmd.decode_branch(), Some(BranchTarget::JumpTitle(3)));
    assert_eq!(cmd.disassemble(), "JumpTT 3");

    let cmd2 = VmCommand::jump_ss_vtsm(1, 1, 3);
    assert_eq!(
        cmd2.decode_branch(),
        Some(BranchTarget::JumpSsVtsm {
            vts: 1,
            title: 1,
            menu_id: 3
        })
    );

    let cmd3 = VmCommand::call_ss_vtsm(3, 1);
    assert_eq!(
        cmd3.decode_branch(),
        Some(BranchTarget::CallSsVtsmMenu {
            menu_id: 3,
            resume_cell: 1
        })
    );

    assert_eq!(VmCommand::set_hl_btn(2).disassemble(), "SetHL_BTN 2");
    assert_eq!(VmCommand::resume().disassemble(), "RSM");
}

#[test]
fn nav_pack_2048_byte_roundtrip() {
    let buttons = vec![
        ButtonInfo {
            color_scheme: 1,
            x_start: 100,
            x_end: 300,
            auto_action: false,
            y_start: 120,
            y_end: 170,
            up: 2,
            down: 2,
            left: 1,
            right: 1,
            command: VmCommand::jump_vts_tt(1),
        },
        ButtonInfo {
            color_scheme: 2,
            x_start: 100,
            x_end: 300,
            auto_action: true,
            y_start: 200,
            y_end: 250,
            up: 1,
            down: 1,
            left: 2,
            right: 2,
            command: VmCommand::link_pgcn(2),
        },
    ];

    let nav = NavPack {
        pack_header: PackHeader {
            scr_base: 123_456,
            scr_ext: 42,
            mux_rate: DVD_MUX_RATE,
            stuffing_len: 0,
        },
        pci: PciPacket {
            nv_pck_lbn: 0,
            vobu_cat: 0,
            vobu_uop_ctl: PuoMask(0),
            vobu_s_ptm: 45_000,
            vobu_e_ptm: 90_000,
            vobu_se_e_ptm: 90_000,
            e_eltm: DvdTime::ZERO_NTSC,
            nsml_agli: [0; 9],
            hli: Hli {
                gi: HliGi {
                    hli_ss: 1,
                    hli_s_ptm: 45_000,
                    hli_e_ptm: 0xFFFF_FFFF,
                    btn_se_e_ptm: 0xFFFF_FFFF,
                    btn_md_groups: 1,
                    btn_group_types: [1, 0, 0],
                    btn_offset: 0,
                    nr_of_buttons: 2,
                    nr_of_numeric_buttons: 2,
                    forced_selected_btn: 1,
                    forced_activated_btn: 0,
                },
                color_schemes: [(0x1234_5678, 0x9ABC_DEF0), (0, 0), (0, 0)],
                buttons,
            },
        },
        dsi: DsiPacket {
            nv_pck_scr: 123_456,
            nv_pck_lbn: 0,
            vobu_ea: 3,
            vobu_1stref_ea: 1,
            vobu_2ndref_ea: 0,
            vobu_3rdref_ea: 0,
            vobu_vob_idn: 1,
            vobu_c_idn: 1,
            c_eltm: DvdTime::ZERO_NTSC,
            sml_pbi: SmlPbi::default(),
            sml_agli: [SmlAgliEntry::default(); 9],
            next_video: VOBU_SRI_NO_VIDEO,
            fwda: [VOBU_SRI_NONE; 19],
            next_vobu: VOBU_SRI_NONE,
            prev_vobu: VOBU_SRI_NONE,
            bwda: [VOBU_SRI_NONE; 19],
            prev_video: VOBU_SRI_NO_VIDEO,
            audio_synci: [SYNCI_AUDIO_ABSENT; 8],
            subp_synci: [0; 32],
        },
    };

    let raw = nav.serialize();
    assert_eq!(raw.len(), SECTOR_SIZE);
    assert!(NavPack::is_nav_pack(&raw));
    // Verify exact DSI packet sector offsets per DVD-Video Book Part 3 §4.4.2
    assert_eq!(
        &raw[0x400..0x407],
        &[0x00, 0x00, 0x01, 0xBF, 0x03, 0xFA, 0x01]
    );
    assert_eq!(&raw[0x4F1..0x4F5], &VOBU_SRI_NO_VIDEO.to_be_bytes());
    assert_eq!(&raw[0x599..0x59B], &SYNCI_AUDIO_ABSENT.to_be_bytes());
    let parsed = NavPack::parse(&raw).unwrap();
    assert_eq!(parsed, nav);
}

#[test]
fn spu_rle_and_dcsq_roundtrip() {
    let mut line = vec![0u8; 720];
    for p in &mut line[10..15] {
        *p = 1;
    }
    for p in &mut line[15..90] {
        *p = 2;
    }
    line[91] = 3;
    line[92] = 3;

    let encoded = encode_rle_scanline(&line).unwrap();
    let (decoded, consumed) = decode_rle_scanline(&encoded, 720).unwrap();
    assert_eq!(consumed, encoded.len());
    assert_eq!(decoded, line);

    let cmds = vec![
        SpuCommand::ForceStartDisplay,
        SpuCommand::SetColor([3, 2, 1, 0]),
        SpuCommand::SetContrast([15, 15, 10, 0]),
        SpuCommand::SetDisplayArea {
            x_start: 0,
            x_end: 719,
            y_start: 2,
            y_end: 479,
        },
        SpuCommand::SetPixelOffsets {
            top_field: 4,
            bottom_field: 1024,
        },
        SpuCommand::End,
    ];
    let mut w = Writer::new();
    write_dcsq_commands(&cmds, &mut w);
    let mut r = Reader::new(w.as_slice());
    assert_eq!(parse_dcsq_commands(&mut r).unwrap(), cmds);
}

#[test]
fn vmg_and_vts_ifo_roundtrip() {
    let mut fp = Pgc::dummy(DvdTime::ZERO_NTSC);
    fp.commands = PgcCommandTable {
        pre_commands: vec![VmCommand::jump_tt(1)],
        post_commands: vec![],
        cell_commands: vec![],
    };

    let vmg = VmgIfo {
        vmg_last_sector: 15,
        vmgi_last_sector: 0,
        spec_version: DVD_SPEC_VERSION_1_1,
        vmg_category: 0,
        nbr_of_volumes: 1,
        volume_number: 1,
        disc_side: 1,
        nr_of_title_sets: 1,
        provider_id: *b"QUARK-DVD                       ",
        vmg_pos_code: 0,
        vmgm_vobs_sector: 0,
        vmgm_video_attr: VideoAttributes::ntsc_16x9_mpeg2(),
        vmgm_audio_attr: None,
        vmgm_subp_attr: None,
        first_play_pgc: fp,
        titles: vec![TitleInfo {
            playback_type: 0x3C,
            nr_of_angles: 1,
            nr_of_ptts: 1,
            parental_id: 0,
            vts_nr: 1,
            vts_title_nr: 1,
            vts_start_sector: 32,
        }],
        vmgm_pgci_ut: Some(PgciUt {
            units: vec![MenuLanguageUnit {
                language_code: *b"en",
                menu_existence: 0x80,
                pgcit: Pgcit {
                    entries: vec![PgcEntry {
                        category_byte0: 0x82,
                        block_mode: 0,
                        parental_mask: 0,
                        pgc: Pgc::dummy(DvdTime::ZERO_NTSC),
                    }],
                },
            }],
        }),
        ptl_mait: Some(quark_spec::ifo::PtlMait::standard_country(*b"US", 1)),
        vmgm_c_adt: None,
        vmgm_vobu_admap: None,
    };

    let bytes = vmg.serialize().unwrap();
    assert_eq!(bytes.len() % SECTOR_SIZE, 0);
    let parsed_vmg = VmgIfo::parse(&bytes).unwrap();
    assert_eq!(parsed_vmg.titles, vmg.titles);
    assert_eq!(parsed_vmg.first_play_pgc, vmg.first_play_pgc);
    assert_eq!(parsed_vmg.ptl_mait, vmg.ptl_mait);

    let mut title_pgc = Pgc::dummy(DvdTime {
        hours: 0,
        minutes: 0,
        seconds: 1,
        frames: 0,
        frame_rate: FrameRate::Ntsc2997,
    });
    title_pgc.program_map = vec![1];
    title_pgc.cell_playback = vec![CellPlayback::simple(0, 1, title_pgc.playback_time)];
    title_pgc.cell_position = vec![CellPosition {
        vob_id: 1,
        cell_id: 1,
    }];

    let vts = VtsIfo {
        vts_last_sector: 20,
        vtsi_last_sector: 0,
        spec_version: DVD_SPEC_VERSION_1_1,
        vts_category: 0,
        vtsm_vobs_sector: 0,
        vtstt_vobs_sector: 8,
        vtsm_video_attr: VideoAttributes::ntsc_16x9_mpeg2(),
        vtsm_audio_attr: None,
        vtsm_subp_attr: None,
        vts_video_attr: VideoAttributes::ntsc_16x9_mpeg2(),
        vts_audio_attrs: vec![AudioAttributes::ac3_stereo(*b"en")],
        vts_subp_attrs: vec![SubpictureAttributes::rle(*b"en")],
        ptt_srpt: VtsPttSrpt {
            titles: vec![vec![PttEntry { pgcn: 1, pgn: 1 }]],
        },
        pgcit: Pgcit {
            entries: vec![PgcEntry {
                category_byte0: 0x81,
                block_mode: 0,
                parental_mask: 0,
                pgc: title_pgc,
            }],
        },
        vtsm_pgci_ut: None,
        tmapti: Some(VtsTmapti {
            maps: vec![TimeMap {
                time_unit: 1,
                entries: vec![0],
            }],
        }),
        vtsm_c_adt: None,
        vtsm_vobu_admap: None,
        vts_c_adt: CellAddrTable {
            nr_of_vobs: 1,
            cells: vec![CellAddrEntry {
                vob_id: 1,
                cell_id: 1,
                start_sector: 0,
                last_sector: 1,
            }],
        },
        vts_vobu_admap: VobuAddrMap {
            vobu_start_sectors: vec![0],
        },
    };

    let vts_bytes = vts.serialize().unwrap();
    assert_eq!(vts_bytes.len() % SECTOR_SIZE, 0);
    let parsed_vts = VtsIfo::parse(&vts_bytes).unwrap();
    assert_eq!(parsed_vts.pgcit, vts.pgcit);
    assert_eq!(parsed_vts.ptt_srpt, vts.ptt_srpt);
    assert_eq!(parsed_vts.vts_c_adt, vts.vts_c_adt);
}
