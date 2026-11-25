use std::fs;
use std::path::PathBuf;

use quark_fixtures::write_synthetic_disc;
use quark_spec::types::VideoStandard;
use quark_studio_bridge::{
    AuthoringBuildSpec, AuthoringButton, StudioVmSession, build_authoring_disc_json,
    compile_script_json, decode_disc_menu_preview_data_url, extract_menus_json,
    extract_nav_graph_json, inspect_disc_json, list_dir_entries_json, load_text_file,
    plan_layer_break_json, probe_asset_json, read_file_data_url, save_text_file,
    scan_asset_folder_json, snap_chapters_json, verify_disc_json,
};

#[test]
fn studio_bridge_inspect_verify_script_and_vm_session() {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("quark_studio_bridge_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    write_synthetic_disc(&dir, VideoStandard::Ntsc).unwrap();

    let verify_json = verify_disc_json(&dir);
    assert!(verify_json.contains("\"ok\":true"));
    assert!(verify_json.contains("\"errors\":0"));

    let inspect_json = inspect_disc_json(&dir).unwrap();
    assert!(inspect_json.contains("\"vtsCount\":1"));
    assert!(inspect_json.contains("\"chapters\":2"));

    let script_json = compile_script_json("g0 = 1;\njump_ss_vtsm(1, 1, 3);", "fp").unwrap();
    assert!(script_json.contains("30 06 00 01 01 83 00 00"));

    let mut session = StudioVmSession::load_and_boot(&dir).unwrap();
    assert!(session.snapshot_json().contains("\"kind\":\"menu\""));
    assert!(session.press_dir("down").unwrap().contains("\"button\":2"));
    assert!(session.press_dir("up").unwrap().contains("\"button\":1"));
    assert!(session.activate().unwrap().contains("\"kind\":\"title\""));
    assert!(
        session
            .finish_title()
            .unwrap()
            .contains("\"kind\":\"menu\"")
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn studio_bridge_authoring_build_project_io_and_dir_browser() {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("quark_studio_author_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);

    let proj_file = dir.join("my.quark.json");
    save_text_file(&proj_file, "{\"volumeId\":\"TEST\"}").unwrap();
    assert_eq!(
        load_text_file(&proj_file).unwrap(),
        "{\"volumeId\":\"TEST\"}"
    );

    let listing = list_dir_entries_json(&dir).unwrap();
    assert!(listing.contains("my.quark.json"));

    let out_disc = dir.join("out_disc");
    let out_iso = dir.join("out_disc.iso");
    let build_json = build_authoring_disc_json(&AuthoringBuildSpec {
        volume_id: "AUTHOR_TEST".to_string(),
        standard: "NTSC".to_string(),
        output_dir: out_disc.to_string_lossy().to_string(),
        iso_path: Some(out_iso.to_string_lossy().to_string()),
        video_path: None,
        audio_path: None,
        subp_path: None,
        menu_video_path: None,
        buttons: vec![
            AuthoringButton {
                x1: 120,
                y1: 150,
                x2: 360,
                y2: 204,
                scheme: 1,
                up: 2,
                down: 2,
                left: 1,
                right: 1,
                command: "JumpVTS_TT 1".to_string(),
            },
            AuthoringButton {
                x1: 120,
                y1: 230,
                x2: 360,
                y2: 284,
                scheme: 1,
                up: 1,
                down: 1,
                left: 2,
                right: 2,
                command: "LinkPGCN 1".to_string(),
            },
        ],
    })
    .unwrap();
    assert!(build_json.contains("\"ok\":true"));
    assert!(build_json.contains("\"verifyErrors\":0"));
    assert!(out_iso.exists());

    let mut session = StudioVmSession::load_and_boot(&out_iso).unwrap();
    assert!(session.snapshot_json().contains("\"kind\":\"menu\""));
    assert!(session.activate().unwrap().contains("\"kind\":\"title\""));

    // Verify dynamic nav-graph & menu extraction on both VIDEO_TS dir and .iso
    let nav_dir = extract_nav_graph_json(&out_disc).unwrap();
    let nav_iso = extract_nav_graph_json(&out_iso).unwrap();
    assert_eq!(nav_dir, nav_iso);
    assert!(nav_iso.contains("\"id\":\"FP\""));
    assert!(nav_iso.contains("\"from\":\"FP\",\"to\":\"VTSM:1:1\""));

    let menus_dir = extract_menus_json(&out_disc).unwrap();
    let menus_iso = extract_menus_json(&out_iso).unwrap();
    assert_eq!(menus_dir, menus_iso);
    assert!(menus_iso.contains("JumpVTS_TT 1"));
    assert!(menus_iso.contains("LinkPGCN 1"));

    // Verify image probing, data-URL encoding, and folder asset scanning
    let png_path = dir.join("menu_bg.png");
    let mut fake_png = Vec::new();
    fake_png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    fake_png.extend_from_slice(&13u32.to_be_bytes());
    fake_png.extend_from_slice(b"IHDR");
    fake_png.extend_from_slice(&720u32.to_be_bytes());
    fake_png.extend_from_slice(&480u32.to_be_bytes());
    fs::write(&png_path, &fake_png).unwrap();

    let probe_img = probe_asset_json(&png_path).unwrap();
    assert!(probe_img.contains("\"kind\":\"image\""));
    assert!(probe_img.contains("\"width\":720,\"height\":480"));
    assert!(probe_img.contains("\"dvdResolutionMatch\":true"));

    let data_url = read_file_data_url(&png_path).unwrap();
    assert!(data_url.starts_with("data:image/png;base64,"));

    let scanned = scan_asset_folder_json(&dir).unwrap();
    assert!(scanned.contains("menu_bg.png"));
    assert!(scanned.contains("\"category\":\"image\""));

    // Verify NTSC and PAL chapter I-frame snapping
    let snap_ntsc =
        snap_chapters_json(std::path::Path::new(""), "00:00:00:00\n00:00:01:06", "NTSC").unwrap();
    assert!(snap_ntsc.contains("\"gopIndex\":0"));
    assert!(snap_ntsc.contains("\"gopIndex\":3"));
    assert!(snap_ntsc.contains("\"iframeNumber\":36"));

    let snap_pal =
        snap_chapters_json(std::path::Path::new(""), "00:00:00:00\n00:00:01:11", "PAL").unwrap();
    assert!(snap_pal.contains("\"standard\":\"Pal\""));
    assert!(snap_pal.contains("\"iframeNumber\":36"));

    // If a local Big Buck Bunny ISO is present, verify real MPEG-2 I-frame decode & DVD-9 layer break.
    let bbb = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../test_isos/big-buck-bunny-NTSC.iso");
    if bbb.exists() {
        let preview = decode_disc_menu_preview_data_url(&bbb, 1, 1, 1).unwrap();
        assert!(preview.starts_with("data:image/bmp;base64,"));
        let lb = plan_layer_break_json(&bbb).unwrap();
        assert!(lb.contains("\"isDvd9\":true"));
        assert!(lb.contains("\"plans\":["));
    }

    let _ = fs::remove_dir_all(&dir);
}
