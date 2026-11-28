//! Synthetic, copyright-free DVD-Video test fixture generator (NTSC & PAL).

use std::fs;
use std::io;
use std::path::Path;

use quark_spec::ifo::{
    CellAddrEntry, CellAddrTable, MenuLanguageUnit, PgcEntry, PgciUt, Pgcit, PttEntry, TimeMap,
    TitleInfo, VmgIfo, VobuAddrMap, VtsIfo, VtsPttSrpt, VtsTmapti,
};
use quark_spec::io::Writer;
use quark_spec::pgc::{CellPlayback, CellPosition, Pgc, PgcCommandTable};
use quark_spec::types::{
    AudioAttributes, DvdTime, FrameRate, PuoMask, SubpictureAttributes, VideoAttributes,
    VideoStandard,
};
use quark_spec::vm::VmCommand;
use quark_spec::vob::{
    ButtonInfo, DVD_MUX_RATE, DsiPacket, Hli, HliGi, NavPack, PackHeader, PciPacket,
    SYNCI_AUDIO_ABSENT, SmlAgliEntry, SmlPbi, VOBU_SRI_NO_VIDEO, VOBU_SRI_NONE,
};
use quark_spec::{DVD_SPEC_VERSION_1_1, SECTOR_SIZE};

/// Writes a complete, spec-compliant synthetic `VIDEO_TS` directory under `root/VIDEO_TS`.
pub fn write_synthetic_disc(root: &Path, standard: VideoStandard) -> io::Result<()> {
    let video_ts = root.join("VIDEO_TS");
    fs::create_dir_all(&video_ts)?;

    let (video_attr, zero_time, one_sec) = match standard {
        VideoStandard::Ntsc => (
            VideoAttributes::ntsc_16x9_mpeg2(),
            DvdTime::ZERO_NTSC,
            DvdTime {
                hours: 0,
                minutes: 0,
                seconds: 1,
                frames: 0,
                frame_rate: FrameRate::Ntsc2997,
            },
        ),
        VideoStandard::Pal => (
            VideoAttributes::pal_16x9_mpeg2(),
            DvdTime::ZERO_PAL,
            DvdTime {
                hours: 0,
                minutes: 0,
                seconds: 1,
                frames: 0,
                frame_rate: FrameRate::Pal25,
            },
        ),
    };

    // --- 1. Build VTS_01_0.VOB (Root Menu: 1 still VOBU = 2 sectors: NV_PCK + dummy video pack) ---
    let menu_buttons = vec![
        ButtonInfo {
            color_scheme: 1,
            x_start: 120,
            x_end: 340,
            auto_action: false,
            y_start: 160,
            y_end: 210,
            up: 2,
            down: 2,
            left: 1,
            right: 1,
            command: VmCommand::jump_vts_tt(1),
        },
        ButtonInfo {
            color_scheme: 1,
            x_start: 120,
            x_end: 340,
            auto_action: false,
            y_start: 240,
            y_end: 290,
            up: 1,
            down: 1,
            left: 2,
            right: 2,
            command: VmCommand::link_pgcn(1),
        },
    ];
    let menu_vob = build_vob(&[(
        0,
        1,
        1,
        1,
        zero_time,
        Some(menu_buttons),
        VOBU_SRI_NONE,
        VOBU_SRI_NONE,
    )]);

    // --- 2. Build VTS_01_1.VOB (Title 1: 2 cells, 1 VOBU each, 2 sectors per VOBU = 4 sectors) ---
    let title_vob = build_vob(&[
        (0, 1, 1, 1, zero_time, None, 0x8000_0002, VOBU_SRI_NONE),
        (2, 1, 1, 2, one_sec, None, VOBU_SRI_NONE, 0x8000_0002),
    ]);

    // --- 3. Build VTS_01_0.IFO ---
    let mut root_menu_pgc = Pgc::dummy(one_sec);
    root_menu_pgc.still_time = 255;
    root_menu_pgc.program_map = vec![1];
    root_menu_pgc.cell_playback = vec![CellPlayback::simple(0, 1, one_sec)];
    root_menu_pgc.cell_position = vec![CellPosition {
        vob_id: 1,
        cell_id: 1,
    }];
    root_menu_pgc.commands = PgcCommandTable {
        pre_commands: vec![VmCommand::set_hl_btn(1)],
        post_commands: vec![VmCommand::link_pgcn(1)],
        cell_commands: vec![],
    };

    let two_secs = DvdTime {
        seconds: 2,
        ..one_sec
    };
    let mut title_pgc = Pgc::dummy(two_secs);
    title_pgc.audio_control[0] = 0x8000;
    title_pgc.subp_control[0] = 0x8000_0000;
    title_pgc.program_map = vec![1, 2];
    title_pgc.cell_playback = vec![
        CellPlayback::simple(0, 1, one_sec),
        CellPlayback::simple(2, 3, one_sec),
    ];
    title_pgc.cell_position = vec![
        CellPosition {
            vob_id: 1,
            cell_id: 1,
        },
        CellPosition {
            vob_id: 1,
            cell_id: 2,
        },
    ];
    title_pgc.commands = PgcCommandTable {
        pre_commands: vec![],
        post_commands: vec![VmCommand::call_ss_vtsm(3, 1)],
        cell_commands: vec![],
    };

    let mut vts_ifo = VtsIfo {
        vts_last_sector: 0,
        vtsi_last_sector: 0,
        spec_version: DVD_SPEC_VERSION_1_1,
        vts_category: 0,
        vtsm_vobs_sector: 0,
        vtstt_vobs_sector: 0,
        vtsm_video_attr: video_attr,
        vtsm_audio_attr: None,
        vtsm_subp_attr: Some(SubpictureAttributes::rle(*b"en")),
        vts_video_attr: video_attr,
        vts_audio_attrs: vec![AudioAttributes::ac3_stereo(*b"en")],
        vts_subp_attrs: vec![SubpictureAttributes::rle(*b"en")],
        ptt_srpt: VtsPttSrpt {
            titles: vec![vec![
                PttEntry { pgcn: 1, pgn: 1 },
                PttEntry { pgcn: 1, pgn: 2 },
            ]],
        },
        pgcit: Pgcit {
            entries: vec![PgcEntry {
                category_byte0: 0x81,
                block_mode: 0,
                parental_mask: 0,
                pgc: title_pgc,
            }],
        },
        vtsm_pgci_ut: Some(PgciUt {
            units: vec![MenuLanguageUnit {
                language_code: *b"en",
                menu_existence: 0x80,
                pgcit: Pgcit {
                    entries: vec![PgcEntry {
                        category_byte0: 0x83, // Entry PGC + Root Menu (3)
                        block_mode: 0,
                        parental_mask: 0,
                        pgc: root_menu_pgc,
                    }],
                },
            }],
        }),
        tmapti: Some(VtsTmapti {
            maps: vec![TimeMap {
                time_unit: 1,
                entries: vec![0, 2],
            }],
        }),
        vtsm_c_adt: Some(CellAddrTable {
            nr_of_vobs: 1,
            cells: vec![CellAddrEntry {
                vob_id: 1,
                cell_id: 1,
                start_sector: 0,
                last_sector: 1,
            }],
        }),
        vtsm_vobu_admap: Some(VobuAddrMap {
            vobu_start_sectors: vec![0],
        }),
        vts_c_adt: CellAddrTable {
            nr_of_vobs: 1,
            cells: vec![
                CellAddrEntry {
                    vob_id: 1,
                    cell_id: 1,
                    start_sector: 0,
                    last_sector: 1,
                },
                CellAddrEntry {
                    vob_id: 1,
                    cell_id: 2,
                    start_sector: 2,
                    last_sector: 3,
                },
            ],
        },
        vts_vobu_admap: VobuAddrMap {
            vobu_start_sectors: vec![0, 2],
        },
    };

    // Two-pass sector calculation for VTS_01_0.IFO
    let vts_probe = vts_ifo.serialize().map_err(io::Error::other)?;
    let vtsi_sectors = (vts_probe.len() / SECTOR_SIZE) as u32;
    let menu_vob_sectors = (menu_vob.len() / SECTOR_SIZE) as u32;
    let title_vob_sectors = (title_vob.len() / SECTOR_SIZE) as u32;
    vts_ifo.vtsm_vobs_sector = vtsi_sectors;
    vts_ifo.vtstt_vobs_sector = vtsi_sectors + menu_vob_sectors;
    vts_ifo.vts_last_sector =
        vtsi_sectors + menu_vob_sectors + title_vob_sectors + vtsi_sectors - 1;
    let vts_bytes = vts_ifo.serialize().map_err(io::Error::other)?;

    // --- 4. Build VIDEO_TS.IFO ---
    let mut fp_pgc = Pgc::dummy(zero_time);
    fp_pgc.commands = PgcCommandTable {
        pre_commands: vec![VmCommand::jump_ss_vtsm(1, 1, 3)],
        post_commands: vec![],
        cell_commands: vec![],
    };

    let mut vmg_title_menu = Pgc::dummy(zero_time);
    vmg_title_menu.commands = PgcCommandTable {
        pre_commands: vec![VmCommand::jump_ss_vtsm(1, 1, 3)],
        post_commands: vec![],
        cell_commands: vec![],
    };

    let mut vmg_ifo = VmgIfo {
        vmg_last_sector: 0,
        vmgi_last_sector: 0,
        spec_version: DVD_SPEC_VERSION_1_1,
        vmg_category: 0,
        nbr_of_volumes: 1,
        volume_number: 1,
        disc_side: 1,
        nr_of_title_sets: 1,
        provider_id: *b"QUARK-DVD SYNTHETIC FIXTURE     ",
        vmg_pos_code: 0,
        vmgm_vobs_sector: 0,
        vmgm_video_attr: video_attr,
        vmgm_audio_attr: None,
        vmgm_subp_attr: None,
        first_play_pgc: fp_pgc,
        titles: vec![TitleInfo {
            playback_type: 0x3C,
            nr_of_angles: 1,
            nr_of_ptts: 2,
            parental_id: 0,
            vts_nr: 1,
            vts_title_nr: 1,
            vts_start_sector: 0,
        }],
        vmgm_pgci_ut: Some(PgciUt {
            units: vec![MenuLanguageUnit {
                language_code: *b"en",
                menu_existence: 0x80,
                pgcit: Pgcit {
                    entries: vec![PgcEntry {
                        category_byte0: 0x82, // Title Menu
                        block_mode: 0,
                        parental_mask: 0,
                        pgc: vmg_title_menu,
                    }],
                },
            }],
        }),
        ptl_mait: None,
        vmgm_c_adt: None,
        vmgm_vobu_admap: None,
    };

    let vmg_probe = vmg_ifo.serialize().map_err(io::Error::other)?;
    let vmgi_sectors = (vmg_probe.len() / SECTOR_SIZE) as u32;
    // Leave a 16-sector (32 KiB) ECC gap if no VIDEO_TS.VOB is present
    let vmg_total_sectors = vmgi_sectors.max(16) + vmgi_sectors;
    vmg_ifo.vmg_last_sector = vmg_total_sectors - 1;
    vmg_ifo.titles[0].vts_start_sector = vmg_total_sectors;
    let vmg_bytes = vmg_ifo.serialize().map_err(io::Error::other)?;

    fs::write(video_ts.join("VIDEO_TS.IFO"), &vmg_bytes)?;
    fs::write(video_ts.join("VIDEO_TS.BUP"), &vmg_bytes)?;
    fs::write(video_ts.join("VTS_01_0.IFO"), &vts_bytes)?;
    fs::write(video_ts.join("VTS_01_0.BUP"), &vts_bytes)?;
    fs::write(video_ts.join("VTS_01_0.VOB"), &menu_vob)?;
    fs::write(video_ts.join("VTS_01_1.VOB"), &title_vob)?;

    Ok(())
}

#[allow(clippy::type_complexity)]
fn build_vob(
    vobus: &[(
        u32,
        u32,
        u16,
        u8,
        DvdTime,
        Option<Vec<ButtonInfo>>,
        u32,
        u32,
    )],
) -> Vec<u8> {
    let mut out = Vec::new();
    for (idx, &(lbn, vobu_ea, vob_id, cell_id, eltm, ref btns, next_vobu, prev_vobu)) in
        vobus.iter().enumerate()
    {
        let start_ptm = 45_000 + (idx as u32) * 90_000;
        let end_ptm = start_ptm + 90_000;
        let hli = if let Some(buttons) = btns {
            Hli {
                gi: HliGi {
                    hli_ss: 1,
                    hli_s_ptm: start_ptm,
                    hli_e_ptm: 0xFFFF_FFFF,
                    btn_se_e_ptm: 0xFFFF_FFFF,
                    btn_md_groups: 1,
                    btn_group_types: [1, 0, 0],
                    btn_offset: 0,
                    nr_of_buttons: buttons.len() as u8,
                    nr_of_numeric_buttons: buttons.len() as u8,
                    forced_selected_btn: 1,
                    forced_activated_btn: 0,
                },
                color_schemes: [(0x1230_FF00, 0x2310_FF00), (0, 0), (0, 0)],
                buttons: buttons.clone(),
            }
        } else {
            Hli::default()
        };

        let nav_scr = start_ptm.saturating_sub(22_500);
        let nav = NavPack {
            pack_header: PackHeader {
                scr_base: u64::from(nav_scr),
                scr_ext: 0,
                mux_rate: DVD_MUX_RATE,
                stuffing_len: 0,
            },
            pci: PciPacket {
                nv_pck_lbn: lbn,
                vobu_cat: 0,
                vobu_uop_ctl: PuoMask(0),
                vobu_s_ptm: start_ptm,
                vobu_e_ptm: end_ptm,
                vobu_se_e_ptm: end_ptm,
                e_eltm: eltm,
                nsml_agli: [0; 9],
                hli,
            },
            dsi: DsiPacket {
                nv_pck_scr: nav_scr,
                nv_pck_lbn: lbn,
                vobu_ea,
                vobu_1stref_ea: 1,
                vobu_2ndref_ea: 0,
                vobu_3rdref_ea: 0,
                vobu_vob_idn: vob_id,
                vobu_c_idn: cell_id,
                c_eltm: eltm,
                sml_pbi: SmlPbi::default(),
                sml_agli: [SmlAgliEntry::default(); 9],
                next_video: if next_vobu == VOBU_SRI_NONE {
                    VOBU_SRI_NO_VIDEO
                } else {
                    next_vobu
                },
                fwda: [VOBU_SRI_NONE; 19],
                next_vobu,
                prev_vobu,
                bwda: [VOBU_SRI_NONE; 19],
                prev_video: if prev_vobu == VOBU_SRI_NONE {
                    VOBU_SRI_NO_VIDEO
                } else {
                    prev_vobu
                },
                audio_synci: [SYNCI_AUDIO_ABSENT; 8],
                subp_synci: [0; 32],
            },
        };
        out.extend_from_slice(&nav.serialize());

        // Minimal synthetic MPEG-2 video pack (1 sector) following the NV_PCK
        let mut w = Writer::with_capacity(SECTOR_SIZE);
        PackHeader {
            scr_base: u64::from(nav_scr) + 147,
            scr_ext: 0,
            mux_rate: DVD_MUX_RATE,
            stuffing_len: 0,
        }
        .write(&mut w);
        // Video PES header (stream 0xE0) with accurate PTS = start_ptm + minimal MPEG-2 sequence start code
        let pts = u64::from(start_ptm);
        let p0 = 0x20 | (((pts >> 29) as u8) & 0x0E) | 0x01;
        let p1 = ((pts >> 22) & 0xFF) as u8;
        let p2 = (((pts >> 14) as u8) & 0xFE) | 0x01;
        let p3 = ((pts >> 7) & 0xFF) as u8;
        let p4 = (((pts << 1) as u8) & 0xFE) | 0x01;
        w.write_bytes(&[
            0x00, 0x00, 0x01, 0xE0, 0x07, 0xEC, 0x80, 0x80, 0x05, p0, p1, p2, p3, p4, 0x00, 0x00,
            0x01, 0xB3, // sequence header start code
        ]);
        w.pad_to_len(SECTOR_SIZE);
        out.extend_from_slice(w.as_slice());
    }
    out
}
