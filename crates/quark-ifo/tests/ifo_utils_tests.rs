use std::fs;
use std::path::PathBuf;

use quark_es::mpeg2::{analyze_mpeg2_video, build_synthetic_mpeg2_stream};
use quark_ifo::celltimes::{map_frames_to_chapter_gops, parse_cell_times};
use quark_ifo::fix_sectors::fix_vts_sectors;
use quark_ifo::{DiscSpec, TitleSpec, VtsSpec, compile_disc};
use quark_spec::ifo::VmgIfo;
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
                video_es: m2v,
                audio_tracks: Vec::new(),
                spu_events: Vec::new(),
                chapter_gops: vec![0],
                clut: None,
                pre_script: String::new(),
                post_script: "exit;".to_string(),
                uop_ctl: PuoMask(0),
            }],
        }],
    };
    let compiled = compile_disc(&spec).unwrap();
    let dir: PathBuf =
        std::env::temp_dir().join(format!("quark_fix_sectors_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    compiled.write_video_ts(&dir).unwrap();

    // Corrupt VIDEO_TS.IFO vts_start_sector and break VIDEO_TS.BUP
    let ifo_path = dir.join("VIDEO_TS/VIDEO_TS.IFO");
    let mut vmg = VmgIfo::parse(&fs::read(&ifo_path).unwrap()).unwrap();
    vmg.titles[0].vts_start_sector = 9999;
    fs::write(&ifo_path, vmg.serialize().unwrap()).unwrap();

    let report = fix_vts_sectors(&dir).unwrap();
    assert_eq!(report.changes.len(), 1);
    assert!(report.files_updated >= 2);
    assert!(verify_video_ts(&dir).is_ok());

    let _ = fs::remove_dir_all(&dir);
}
