use std::fs;
use std::path::PathBuf;

use quark_es::mpeg2::{analyze_mpeg2_video, build_synthetic_mpeg2_stream};
use quark_ifo::celltimes::{map_frames_to_chapter_gops, parse_cell_times};
use quark_ifo::fix_sectors::fix_vts_sectors;
use quark_ifo::{DiscSpec, TitleSpec, VtsSpec, compile_disc};
use quark_spec::types::{PuoMask, VideoStandard};
use quark_verify::verify_video_ts;

#[test]
fn celltimes_parser_and_gop_snapper() {
    let txt = "# Chapter frame indices\n12\n36\n60\n";
    let frames = parse_cell_times(txt).unwrap();
    assert_eq!(frames, vec![12, 36, 60]);

    let m2v = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 6, 12);
    let info = analyze_mpeg2_video(&m2v).unwrap();
    let gops = map_frames_to_chapter_gops(&frames, &info);
    assert_eq!(gops, vec![0, 1, 3, 5]);
}

#[test]
fn fix_vts_sectors_repairs_corrupted_pointers_and_bup() {
    let m2v = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 2, 12);
    let spec = DiscSpec {
        volume_id: "FIX_SECTORS_TEST".to_string(),
        provider_id: "QUARK-DVD".to_string(),
        standard: VideoStandard::Ntsc,
        first_play_script: "jump_tt(1);".to_string(),
        vmgm_language: *b"en",
        vmgm_menus: Vec::new(),
        title_sets: vec![VtsSpec {
            language_code: *b"en",
            menus: Vec::new(),
            titles: vec![TitleSpec {
                audio_ids: vec![],
                subp_ids: vec![],
                layout: None,
                subtitle_languages: Vec::new(),
                video_es: m2v,
                audio_tracks: Vec::new(),
                audio_extensions: Vec::new(),
                subp_extensions: Vec::new(),
                spu_events: Vec::new(),
                chapter_gops: vec![0],
                chapter_cells: Vec::new(),
                clut: None,
                pre_script: String::new(),
                post_script: "exit;".to_string(),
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
    let dir: PathBuf =
        std::env::temp_dir().join(format!("quark_fix_sectors_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    compiled.write_video_ts(&dir).unwrap();

    // A shorter rebuild removes obsolete authored segments and preserves adjacent material.
    let video_dir = dir.join("VIDEO_TS");
    fs::write(video_dir.join("VTS_02_1.VOB"), b"obsolete").unwrap();
    fs::write(video_dir.join("author-notes.txt"), b"keep").unwrap();
    compiled.write_video_ts(&dir).unwrap();
    assert!(!video_dir.join("VTS_02_1.VOB").exists());
    assert_eq!(
        fs::read(video_dir.join("author-notes.txt")).unwrap(),
        b"keep"
    );
    let mut invalid = compiled.clone();
    invalid.files.push(invalid.files[0].clone());
    assert!(invalid.write_video_ts(&dir).is_err());
    assert_eq!(
        fs::read(video_dir.join(&compiled.files[0].name)).unwrap(),
        compiled.files[0].data
    );

    // Corrupt VIDEO_TS.IFO vts_start_sector and break VIDEO_TS.BUP
    let ifo_path = dir.join("VIDEO_TS/VIDEO_TS.IFO");
    let mut original = fs::read(&ifo_path).unwrap();
    let sector = |bytes: &[u8]| u32::from_be_bytes(bytes.try_into().unwrap()) as usize * 2048;
    let atrt = sector(&original[0xd0..0xd4]);
    let attr = u32::from_be_bytes(original[atrt + 8..atrt + 12].try_into().unwrap()) as usize;
    original[atrt + attr + 8] = 0x53; // Imported title-set attributes outside the VMG model
    fs::write(&ifo_path, &original).unwrap();
    let bup = ifo_path.with_extension("BUP");
    fs::remove_file(&bup).unwrap();
    let repair = fix_vts_sectors(&dir).unwrap();
    assert_eq!(repair.changes, Vec::<String>::new());
    assert_eq!(repair.files_updated, 1);
    assert_eq!(fs::read(&ifo_path).unwrap(), original);
    assert_eq!(fs::read(&bup).unwrap(), original);

    let mut damaged = original.clone();
    let title = sector(&original[0xc4..0xc8]) + 16;
    damaged[title..title + 4].copy_from_slice(&9999u32.to_be_bytes());
    fs::write(&ifo_path, &damaged).unwrap();
    fs::write(&bup, &damaged).unwrap();

    let report = fix_vts_sectors(&dir).unwrap();
    assert_eq!(report.changes.len(), 1);
    assert_eq!(report.files_updated, 2);
    assert_eq!(fs::read(&ifo_path).unwrap(), original);
    assert_eq!(fs::read(&bup).unwrap(), original);
    assert_eq!(fix_vts_sectors(&dir).unwrap().files_updated, 0);
    assert!(verify_video_ts(&dir).is_ok());

    let _ = fs::remove_dir_all(&dir);
}
