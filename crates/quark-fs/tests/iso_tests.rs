use std::fs;
use std::path::PathBuf;

use quark_es::audio::build_synthetic_ac3_stream;
use quark_es::mpeg2::build_synthetic_mpeg2_stream;
use quark_es::spu::{SpuEncodeConfig, encode_spu_packet};
use quark_fs::layer_break::{DVD9_MAX_L0_SECTORS, plan_dvd9_layer_break};
use quark_fs::{build_dvd_iso, udf_crc16};
use quark_ifo::{DiscSpec, MenuSpec, TitleSpec, VtsSpec, compile_disc};
use quark_mux::MuxSpuEvent;
use quark_spec::types::{PuoMask, VideoStandard};
use quark_spec::vm::VmCommand;
use quark_spec::vob::{ButtonInfo, Hli, HliGi};
use quark_spec::{DVD_VMG_ID, ECC_BLOCK_SECTORS, SECTOR_SIZE};
use quark_verify::verify_video_ts;

#[test]
fn end_to_end_compile_verify_and_master_udf102_iso() {
    let menu_video = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 1, 6);
    let title_video = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 6, 12);
    let title_audio = build_synthetic_ac3_stream(80);
    let spu_pkt = encode_spu_packet(
        &vec![1u8; 64 * 16],
        &SpuEncodeConfig {
            x_start: 100,
            y_start: 380,
            width: 64,
            height: 16,
            colors: [3, 2, 1, 0],
            contrast: [15, 15, 15, 0],
            forced: false,
            duration_ticks: Some(45_000),
        },
    )
    .unwrap();

    let menu_hli = Hli {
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
        color_schemes: [(0x1230_FF00, 0x2310_FF00), (0, 0), (0, 0)],
        buttons: vec![
            ButtonInfo {
                color_scheme: 1,
                x_start: 100,
                x_end: 300,
                auto_action: false,
                y_start: 140,
                y_end: 190,
                up: 2,
                down: 2,
                left: 1,
                right: 1,
                command: VmCommand::jump_vts_tt(1),
            },
            ButtonInfo {
                color_scheme: 1,
                x_start: 100,
                x_end: 300,
                auto_action: false,
                y_start: 220,
                y_end: 270,
                up: 1,
                down: 1,
                left: 2,
                right: 2,
                command: VmCommand::link_pgcn(1),
            },
        ],
    };

    let spec = DiscSpec {
        volume_id: "QUARK_E2E_DEMO".to_string(),
        provider_id: "QUARK-DVD AUTHORING ENGINE".to_string(),
        standard: VideoStandard::Ntsc,
        first_play_script: "jump_ss_vtsm(1, 1, 3);".to_string(),
        vmgm_language: *b"en",
        vmgm_menus: vec![MenuSpec {
            layout: None,
            menu_id: 2,
            still_time: 0,
            pre_script: "jump_ss_vtsm(1, 1, 3);".to_string(),
            post_script: String::new(),
            video_es: None,
            audio_es: None,
            hli: None,
            spu_events: Vec::new(),
            clut: None,
            uop_ctl: PuoMask(0),
        }],
        title_sets: vec![VtsSpec {
            language_code: *b"en",
            menus: vec![MenuSpec {
                layout: None,
                menu_id: 3,
                still_time: 255,
                pre_script: "set_hl_btn(1);".to_string(),
                post_script: "link_pgcn(1);".to_string(),
                video_es: Some(menu_video),
                audio_es: None,
                hli: Some(menu_hli),
                spu_events: Vec::new(),
                clut: None,
                uop_ctl: PuoMask(0),
            }],
            titles: vec![TitleSpec {
                audio_ids: vec![],
                subp_ids: vec![],
                layout: None,
                subtitle_languages: Vec::new(),
                video_es: title_video,
                audio_tracks: vec![(*b"en", title_audio)],
                audio_extensions: Vec::new(),
                subp_extensions: Vec::new(),
                spu_events: vec![MuxSpuEvent {
                    stream_idx: 0,
                    pts_offset_ticks: 0,
                    packet: spu_pkt,
                }],
                chapter_gops: vec![0, 3],
                chapter_cells: Vec::new(),
                clut: None,
                pre_script: "set_audio(0);".to_string(),
                post_script: "call_ss_vtsm(3, 1);".to_string(),
                uop_ctl: PuoMask(0),
                still_time: 0,
                pg_playback_mode: 0,
                next_pgc_nr: 0,
                prev_pgc_nr: 0,
                goup_pgc_nr: 0,
                parental_level: 0,
            }],
        }],
        region_mask: 0,
        nbr_of_volumes: 1,
        volume_number: 1,
        disc_side: 1,
        parental_country: None,
        permit_letterbox: true,
        permit_pan_scan: false,
    };

    let compiled = compile_disc(&spec).unwrap();

    // 1. Write VIDEO_TS and verify with quark-verify (must pass with 0 errors, 0 warnings!)
    let dir: PathBuf = std::env::temp_dir().join(format!("quark_e2e_disc_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    compiled.write_video_ts(&dir).unwrap();
    let report = verify_video_ts(&dir);
    assert!(
        report.is_ok() && report.warning_count() == 0,
        "verification failed: {:#?}",
        report.diagnostics
    );
    let remastered = dir.join("directory.iso");
    quark_fs::write_directory_iso(&dir, &compiled.volume_id, 0, &remastered).unwrap();
    assert_eq!(
        build_dvd_iso(&compiled, 0).bytes,
        fs::read(remastered).unwrap()
    );
    let _ = fs::remove_dir_all(&dir);

    // 2. Master into native ISO 9660 + UDF 1.02 Bridge .iso
    let iso = build_dvd_iso(&compiled, 0);
    assert_eq!(iso.bytes.len() % SECTOR_SIZE, 0);

    // Check ISO 9660 PVD at Sector 16 & VDST at Sector 17
    assert_eq!(
        &iso.bytes[16 * SECTOR_SIZE..16 * SECTOR_SIZE + 6],
        b"\x01CD001"
    );
    assert_eq!(
        &iso.bytes[17 * SECTOR_SIZE..17 * SECTOR_SIZE + 6],
        b"\xFFCD001"
    );

    // Check UDF 1.02 VRS at Sectors 18..20
    assert_eq!(
        &iso.bytes[18 * SECTOR_SIZE + 1..18 * SECTOR_SIZE + 6],
        b"BEA01"
    );
    assert_eq!(
        &iso.bytes[19 * SECTOR_SIZE + 1..19 * SECTOR_SIZE + 6],
        b"NSR02"
    );
    assert_eq!(
        &iso.bytes[20 * SECTOR_SIZE + 1..20 * SECTOR_SIZE + 6],
        b"TEA01"
    );

    // Check UDF AVDP at Sector 256 (Tag ID 2 + valid ECMA-167 CRC-16 + Tag Checksum)
    let avdp = &iso.bytes[256 * SECTOR_SIZE..257 * SECTOR_SIZE];
    assert_eq!(u16::from_le_bytes([avdp[0], avdp[1]]), 2);
    let stored_crc = u16::from_le_bytes([avdp[8], avdp[9]]);
    let crc_len = usize::from(u16::from_le_bytes([avdp[10], avdp[11]]));
    assert_eq!(stored_crc, udf_crc16(&avdp[16..16 + crc_len]));
    let checksum: u8 = avdp[0..16]
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != 4)
        .fold(0u8, |acc, (_, &b)| acc.wrapping_add(b));
    assert_eq!(avdp[4], checksum);

    // Check 32 KiB (16-sector) ECC separation between VIDEO_TS.IFO and VIDEO_TS.BUP
    let ifo_lba = iso.layout.file_extents[0].1;
    let bup_lba = iso
        .layout
        .file_extents
        .iter()
        .find(|(n, _, _)| n == "VIDEO_TS.BUP")
        .unwrap()
        .1;
    assert!(bup_lba - ifo_lba >= ECC_BLOCK_SECTORS);

    // Verify VIDEO_TS.IFO magic sits at its exact physical sector inside the .iso
    let ifo_start = (ifo_lba as usize) * SECTOR_SIZE;
    assert_eq!(&iso.bytes[ifo_start..ifo_start + 12], DVD_VMG_ID);
}

#[test]
fn dvd9_layer_break_planner_enforces_ecc_and_l0_ge_l1() {
    let total_sectors = 3_800_000u32;
    let candidates = [
        1_500_000, // invalid: L0 < L1
        1_900_005, // valid with +11 sector ECC padding -> L0 = 1,900,016, L1 = 1,899,995
        2_000_000, // valid with 0 padding -> L0 = 2,000,000, L1 = 1,800,000
        2_100_000, // invalid: exceeds DVD9_MAX_L0_SECTORS
    ];
    let plan = plan_dvd9_layer_break(&candidates, total_sectors, DVD9_MAX_L0_SECTORS);
    assert_eq!(plan.len(), 2);

    // Best balanced candidate should be first (1_900_005 + 11 = 1_900_016)
    let best = plan[0];
    assert_eq!(best.original_cell_lba, 1_900_005);
    assert_eq!(best.alignment_pad_sectors, 11);
    assert_eq!(best.layer0_sectors % ECC_BLOCK_SECTORS, 0);
    assert!(best.layer0_sectors >= best.layer1_sectors);
    assert!(best.layer0_sectors <= DVD9_MAX_L0_SECTORS);
}

#[test]
fn ddp_2_00_and_mds_descriptor_export() {
    use quark_fs::ddp::{
        DdpMasterConfig, MdsLayerBreakDescriptor, export_ddp_2_00, export_mds_descriptor,
    };
    use quark_fs::layer_break::TrackPath;

    // 48-sector synthetic dual-layer ISO (L0 = 32 ECC-aligned sectors, L1 = 16 sectors)
    let total_sectors = 48u32;
    let l0_sectors = 32u32;
    let l1_sectors = 16u32;
    let mut iso_bytes = vec![0u8; (total_sectors as usize) * SECTOR_SIZE];
    for (i, b) in iso_bytes.iter_mut().enumerate() {
        *b = (i % 251) as u8;
    }

    let out_dir = std::env::temp_dir().join(format!("quark_ddp_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&out_dir);

    let cfg = DdpMasterConfig {
        volume_id: "QUARK_DVD9_MASTER".to_string(),
        track_path: TrackPath::Otp,
        layer0_sectors: l0_sectors,
        layer1_sectors: l1_sectors,
    };
    for (l0, l1) in [(1, 47), (16, 32), (32, 0), (32, 15)] {
        let bad = DdpMasterConfig {
            layer0_sectors: l0,
            layer1_sectors: l1,
            ..cfg.clone()
        };
        assert!(export_ddp_2_00(&iso_bytes, &bad, &out_dir).is_err());
    }
    let files = export_ddp_2_00(&iso_bytes, &cfg, &out_dir).unwrap();
    assert_eq!(files.ddpid.len(), 128);
    assert_eq!(&files.ddpid[0..8], b"DDP 2.00");
    assert_eq!(files.ddpms.len(), 128 * 3); // CONTROL.DAT + LAYER0.DAT + LAYER1.DAT
    assert_eq!(files.control_dat.len(), 16 * SECTOR_SIZE);
    // Byte 2: dual-layer OTP (layers=1 << 5 | otp=1 << 4 | embossed=1) = 0x31
    assert_eq!(files.control_dat[2], 0x31);

    let l0_disk = fs::read(out_dir.join("LAYER0.DAT")).unwrap();
    let l1_disk = fs::read(out_dir.join("LAYER1.DAT")).unwrap();
    assert_eq!(l0_disk.len() + l1_disk.len(), iso_bytes.len());
    assert_eq!(&l0_disk[..], &iso_bytes[..l0_disk.len()]);
    assert_eq!(&l1_disk[..], &iso_bytes[l0_disk.len()..]);

    // Export .mds descriptor and verify header + layer break + ECC flag
    let mds_path = out_dir.join("master.mds");
    export_mds_descriptor(
        MdsLayerBreakDescriptor {
            layer_break_lba: l0_sectors,
            total_sectors,
            track_path: TrackPath::Otp,
        },
        &mds_path,
    )
    .unwrap();
    let mds = fs::read(&mds_path).unwrap();
    let le = |off| u32::from_le_bytes(mds[off..off + 4].try_into().unwrap()) as usize;
    assert_eq!(&mds[..16], b"MEDIA DESCRIPTOR");
    let pfi = le(64) + 2052;
    assert_eq!(mds[pfi + 2], 0x31);
    assert_eq!(mds[pfi + 3], 0x10);
    assert_eq!(
        &mds[pfi + 12..pfi + 16],
        &(0x30000 + l0_sectors - 1).to_be_bytes()
    );
    let session = le(80);
    let track = le(session + 20);
    assert_eq!(le(track + 12), total_sectors as usize);
    let filename = le(le(track + 52));
    let words: Vec<_> = mds[filename..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|v| u16::from_le_bytes([v[0], v[1]]))
        .collect();
    assert_eq!(String::from_utf16(&words).unwrap(), "master.iso\0");
    let _ = fs::remove_dir_all(&out_dir);
}

#[test]
fn large_video_directory_lists_every_payload_in_both_filesystems() {
    use quark_fs::reader::IsoReader;
    use quark_ifo::{CompiledDisc, DiscFile};

    let files = (1..=60u8)
        .map(|nr| DiscFile {
            name: format!("VTS_{nr:02}_0.IFO"),
            data: vec![nr; SECTOR_SIZE],
            pre_gap_sectors: 0,
        })
        .collect();
    let disc = CompiledDisc {
        volume_id: "MANY".into(),
        files,
        total_sectors: 60,
    };
    let iso = build_dvd_iso(&disc, 0);
    let path = std::env::temp_dir().join(format!("quark_many_dirs_{}.iso", std::process::id()));
    iso.write_to_file(&path).unwrap();
    let mut reader = IsoReader::open(&path).unwrap();
    assert_eq!(reader.video_ts_files.len(), disc.files.len());
    for file in &disc.files {
        assert_eq!(reader.read_file(&file.name).unwrap(), file.data);
    }
    drop(reader);
    fs::remove_file(path).unwrap();

    // Follow the partition descriptor, directory FE, FIDs, and each file's short AD.
    let le =
        |b: &[u8], off: usize| u32::from_le_bytes(b[off..off + 4].try_into().unwrap()) as usize;
    let sector = |lba: usize| &iso.bytes[lba * SECTOR_SIZE..(lba + 1) * SECTOR_SIZE];
    let partition = le(sector(34), 188);
    let directory = sector(partition + 4);
    let length = le(directory, 56);
    assert!(length > SECTOR_SIZE);
    let start = le(directory, 180);
    let offset = (partition + start) * SECTOR_SIZE;
    let records = &iso.bytes[offset..offset + length];
    let mut pos = 40;
    for expected in &disc.files {
        let fid = &records[pos..];
        assert_eq!(le(fid, 12), start + pos / SECTOR_SIZE);
        let name_len = usize::from(fid[19]);
        let name = 38 + usize::from(u16::from_le_bytes([fid[36], fid[37]]));
        assert_eq!(&fid[name + 1..name + name_len], expected.name.as_bytes());
        let fe = sector(partition + le(fid, 24));
        assert_eq!(le(fe, 176), SECTOR_SIZE);
        assert_eq!(sector(partition + le(fe, 180)), expected.data);
        pos += (name + name_len).next_multiple_of(4);
    }
    assert_eq!(pos, length);
}

#[test]
fn hybrid_jacket_p_and_dvd_rom_iso_preserves_video_ts_and_extra_dirs() {
    use quark_fs::{collect_extra_dir, reader::IsoReader, write_dvd_iso_hybrid};
    use quark_ifo::{CompiledDisc, DiscFile};

    let tmp = std::env::temp_dir().join(format!("quark_hybrid_iso_{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let jacket_dir = tmp.join("jacket_src");
    let rom_dir = tmp.join("rom_src");
    fs::create_dir_all(&jacket_dir).unwrap();
    fs::create_dir_all(&rom_dir).unwrap();

    let jacket_payload = vec![0xA5u8; 3000];
    let rom_payload = b"Quark DVD-ROM Bonus Booklet PDF payload".to_vec();
    fs::write(jacket_dir.join("J00___5L.MP2"), &jacket_payload).unwrap();
    fs::write(rom_dir.join("booklet.pdf"), &rom_payload).unwrap();

    let extra_dirs = vec![
        collect_extra_dir("JACKET_P", &jacket_dir).unwrap().unwrap(),
        collect_extra_dir("DVD_ROM", &rom_dir).unwrap().unwrap(),
    ];

    let disc = CompiledDisc {
        volume_id: "HYBRID_TEST".into(),
        files: vec![
            DiscFile {
                name: "VIDEO_TS.IFO".into(),
                data: vec![0x11; SECTOR_SIZE],
                pre_gap_sectors: 0,
            },
            DiscFile {
                name: "VIDEO_TS.BUP".into(),
                data: vec![0x11; SECTOR_SIZE],
                pre_gap_sectors: 15,
            },
        ],
        total_sectors: 17,
    };

    let iso_path = tmp.join("hybrid.iso");
    let layout = write_dvd_iso_hybrid(&disc, 0, &extra_dirs, &iso_path).unwrap();

    // Verify VIDEO_TS files via IsoReader
    let mut reader = IsoReader::open(&iso_path).unwrap();
    assert_eq!(reader.video_ts_files.len(), 2);
    assert_eq!(
        reader.read_file("VIDEO_TS.IFO").unwrap(),
        disc.files[0].data
    );
    assert_eq!(
        reader.read_file("VIDEO_TS.BUP").unwrap(),
        disc.files[1].data
    );
    drop(reader);

    // Verify ISO 9660 root dir lists JACKET_P and DVD_ROM, and UDF 1.02 LVID records 4 files / 5 dirs
    let iso_bytes = fs::read(&iso_path).unwrap();
    let sector = |lba: usize| &iso_bytes[lba * SECTOR_SIZE..(lba + 1) * SECTOR_SIZE];
    let le32 = |b: &[u8], off: usize| u32::from_le_bytes(b[off..off + 4].try_into().unwrap());
    let lvid = sector(64);
    assert_eq!(
        le32(lvid, 120),
        4,
        "UDF LVID file count (2 VIDEO_TS + 2 hybrid)"
    );
    assert_eq!(
        le32(lvid, 124),
        5,
        "UDF LVID dir count (root + AUDIO_TS + VIDEO_TS + JACKET_P + DVD_ROM)"
    );

    // Locate JACKET_P and DVD_ROM in ISO root dir (sector 259) and verify file payloads live after VIDEO_TS
    let vts_last_lba = layout
        .file_extents
        .iter()
        .map(|(_, lba, sz)| lba + sz.div_ceil(SECTOR_SIZE as u32))
        .max()
        .unwrap();
    let root_sec = sector(259);
    let mut found_dirs = std::collections::BTreeMap::new();
    let mut off = 0usize;
    while off < SECTOR_SIZE && root_sec[off] > 0 {
        let len = usize::from(root_sec[off]);
        let name_len = usize::from(root_sec[off + 32]);
        let name = String::from_utf8_lossy(&root_sec[off + 33..off + 33 + name_len]).into_owned();
        let lba = le32(root_sec, off + 2) as usize;
        found_dirs.insert(name, lba);
        off += len;
    }
    assert!(found_dirs.contains_key("JACKET_P"));
    assert!(found_dirs.contains_key("DVD_ROM"));

    let read_first_iso_file = |dir_lba: usize| -> (String, u32, Vec<u8>) {
        let ds = sector(dir_lba);
        let mut p = 0usize;
        while p < SECTOR_SIZE && ds[p] > 0 {
            let len = usize::from(ds[p]);
            let is_dir = (ds[p + 25] & 2) != 0;
            if !is_dir {
                let nl = usize::from(ds[p + 32]);
                let name = String::from_utf8_lossy(&ds[p + 33..p + 33 + nl]).into_owned();
                let lba = le32(ds, p + 2);
                let sz = le32(ds, p + 10) as usize;
                let start = lba as usize * SECTOR_SIZE;
                return (name, lba, iso_bytes[start..start + sz].to_vec());
            }
            p += len;
        }
        panic!("no file found in dir lba {dir_lba}");
    };

    let (j_name, j_lba, j_data) = read_first_iso_file(found_dirs["JACKET_P"]);
    assert_eq!(j_name, "J00___5L.MP2;1");
    assert!(j_lba >= vts_last_lba);
    assert_eq!(j_data, jacket_payload);

    let (r_name, r_lba, r_data) = read_first_iso_file(found_dirs["DVD_ROM"]);
    assert_eq!(r_name, "BOOKLET.PDF;1");
    assert!(r_lba >= vts_last_lba);
    assert_eq!(r_data, rom_payload);

    let _ = fs::remove_dir_all(&tmp);
}
