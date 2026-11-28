use std::fs;
use std::path::PathBuf;

use quark_fixtures::write_synthetic_disc;
use quark_json::parse_json;
use quark_project::{ProjectButton, QuarkProject};
use quark_spec::types::VideoStandard;
use quark_studio_bridge::{
    StudioState, StudioVmSession, build_project_json, compile_script_json,
    decode_disc_menu_preview_data_url, dispatch, extract_menus_json, extract_nav_graph_json,
    get_quant_matrix_presets_json, inspect_disc_json, list_dir_entries_json,
    list_verify_rules_json, load_text_file, plan_layer_break_json, probe_asset_json,
    read_file_data_url, save_text_file, scan_asset_folder_json, snap_chapters_json,
    verify_disc_json,
};

#[test]
fn source_debug_sessions_are_isolated() {
    let state = StudioState::default();
    let debug = |request: &str| dispatch("debug_qvm", request, &state);
    for (session, value) in [("first", 34), ("second", 57)] {
        let start = format!(
            r#"{{"session":"{session}","action":"start","source":"g0 += 1;","domain":"vtsm","initial":{{"g0":{value}}}}}"#
        );
        debug(&start).unwrap();
    }
    debug(r#"{"session":"first","action":"close"}"#).unwrap();
    let step = r#"{"session":"second","action":"step","steps":0,"breakpoints":[]}"#;
    assert!(debug(&step.replace("second", "first")).is_err());
    let snapshot = parse_json(&debug(step).unwrap()).unwrap();
    assert_eq!(
        snapshot.get("gprm").unwrap().as_array().unwrap()[0].as_u64(),
        Some(58)
    );
    assert_eq!(snapshot.get_bool("ended"), Some(true));
    assert!(debug(step).is_err());
}

#[test]
fn studio_bridge_inspect_verify_script_and_vm_session() {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("quark_studio_bridge_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    write_synthetic_disc(&dir, VideoStandard::Ntsc).unwrap();

    let verify_json = verify_disc_json(&dir);
    let vj = parse_json(&verify_json).unwrap();
    assert_eq!(vj.get_bool("ok"), Some(true));
    assert_eq!(vj.get_u64("errors"), Some(0));

    let rules_json = list_verify_rules_json();
    let rj = parse_json(&rules_json).unwrap();
    assert!(rj.get_array("rules").is_some_and(|a| a.len() >= 50));

    let presets_json = get_quant_matrix_presets_json();
    let pj = parse_json(&presets_json).unwrap();
    assert_eq!(pj.get_array("presets").map(<[_]>::len), Some(7));

    let inspect_json = inspect_disc_json(&dir).unwrap();
    let ij = parse_json(&inspect_json).unwrap();
    assert_eq!(ij.get_u64("vtsCount"), Some(1));
    assert!(inspect_json.contains("\"chapters\":2"));

    let script_json = compile_script_json("g0 = 1;\njump_ss_vtsm(1, 1, 3);", "fp").unwrap();
    let _ = parse_json(&script_json).unwrap();
    assert!(script_json.contains("30 06 00 01 01 83 00 00"));

    let mut session = StudioVmSession::load_and_boot(&dir).unwrap();
    let _ = parse_json(&session.snapshot_json()).unwrap();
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

    // Exercise unified table-driven dispatch()
    let state = StudioState::new();
    let req = format!(
        "{{\"path\":\"{}\"}}",
        quark_json::json_escape(&dir.to_string_lossy())
    );
    let d_verify = dispatch("verify_disc", &req, &state).unwrap();
    assert_eq!(parse_json(&d_verify).unwrap().get_bool("ok"), Some(true));
    let d_boot = dispatch("vm_boot", &req, &state).unwrap();
    assert!(d_boot.contains("\"kind\":\"menu\""));
    let d_act = dispatch("vm_activate", "{}", &state).unwrap();
    assert!(d_act.contains("\"kind\":\"title\""));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn studio_bridge_project_build_io_and_dir_browser() {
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
    let _ = parse_json(&listing).unwrap();
    assert!(listing.contains("my.quark.json"));

    let out_disc = dir.join("out_disc");
    let out_iso = dir.join("out_disc.iso");
    let mut project = QuarkProject::default();
    project.settings.volume_id = "AUTHOR_TEST".to_string();
    project.settings.standard = "NTSC".to_string();
    project.settings.output_dir = out_disc.to_string_lossy().to_string();
    project.settings.iso_path = out_iso.to_string_lossy().to_string();
    if let Some(menu) = project.menus.first_mut() {
        menu.buttons = vec![
            ProjectButton {
                id: 1,
                name: "Play".to_string(),
                label: "Play".to_string(),
                x1: 120,
                y1: 150,
                x2: 360,
                y2: 204,
                scheme: 1,
                up: 2,
                down: 2,
                left: 1,
                right: 1,
                auto_action: false,
                command: "JumpVTS_TT 1".to_string(),
                image_path: String::new(),
                notes: String::new(),
            },
            ProjectButton {
                id: 2,
                name: "Loop".to_string(),
                label: "Loop".to_string(),
                x1: 120,
                y1: 230,
                x2: 360,
                y2: 284,
                scheme: 1,
                up: 1,
                down: 1,
                left: 2,
                right: 2,
                auto_action: false,
                command: "LinkPGCN 1".to_string(),
                image_path: String::new(),
                notes: String::new(),
            },
        ];
    }

    let build_json = build_project_json(&project.to_json_pretty()).unwrap();
    let bj = parse_json(&build_json).unwrap();
    assert_eq!(bj.get_bool("ok"), Some(true));
    assert_eq!(bj.get_u64("verifyErrors"), Some(0));
    assert!(out_iso.exists());

    let mut session = StudioVmSession::load_and_boot(&out_iso).unwrap();
    assert!(session.snapshot_json().contains("\"kind\":\"menu\""));
    assert!(session.activate().unwrap().contains("\"kind\":\"title\""));

    // Verify dynamic nav-graph & menu extraction on both VIDEO_TS dir and .iso
    let nav_dir = extract_nav_graph_json(&out_disc).unwrap();
    let nav_iso = extract_nav_graph_json(&out_iso).unwrap();
    assert_eq!(nav_dir, nav_iso);
    let _ = parse_json(&nav_iso).unwrap();
    assert!(nav_iso.contains("\"id\":\"FP\""));
    assert!(nav_iso.contains("\"from\":\"FP\",\"to\":\"VTSM:1:1\""));

    let menus_dir = extract_menus_json(&out_disc).unwrap();
    let menus_iso = extract_menus_json(&out_iso).unwrap();
    assert_eq!(menus_dir, menus_iso);
    let _ = parse_json(&menus_iso).unwrap();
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
    let _ = parse_json(&probe_img).unwrap();
    assert!(probe_img.contains("\"kind\":\"image\""));
    assert!(probe_img.contains("\"width\":720,\"height\":480"));
    assert!(probe_img.contains("\"dvdResolutionMatch\":true"));

    let data_url = read_file_data_url(&png_path).unwrap();
    assert!(data_url.starts_with("data:image/png;base64,"));

    let scanned = scan_asset_folder_json(&dir).unwrap();
    let _ = parse_json(&scanned).unwrap();
    assert!(scanned.contains("menu_bg.png"));
    assert!(scanned.contains("\"category\":\"image\""));

    // Verify NTSC and PAL chapter I-frame snapping
    let snap_ntsc =
        snap_chapters_json(std::path::Path::new(""), "00:00:00:00\n00:00:01:06", "NTSC").unwrap();
    let _ = parse_json(&snap_ntsc).unwrap();
    assert!(snap_ntsc.contains("\"gopIndex\":0"));
    assert!(snap_ntsc.contains("\"gopIndex\":3"));
    assert!(snap_ntsc.contains("\"iframeNumber\":36"));

    let snap_pal =
        snap_chapters_json(std::path::Path::new(""), "00:00:00:00\n00:00:01:11", "PAL").unwrap();
    let _ = parse_json(&snap_pal).unwrap();
    assert!(snap_pal.contains("\"standard\":\"Pal\""));
    assert!(snap_pal.contains("\"iframeNumber\":36"));

    // If a local Big Buck Bunny ISO is present, verify real MPEG-2 I-frame decode & DVD-9 layer break.
    let bbb = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../test_isos/big-buck-bunny-NTSC.iso");
    if bbb.exists() {
        let preview = decode_disc_menu_preview_data_url(&bbb, 1, 1, 1).unwrap();
        assert!(preview.starts_with("data:image/bmp;base64,"));
        let lb = plan_layer_break_json(&bbb).unwrap();
        let _ = parse_json(&lb).unwrap();
        assert!(lb.contains("\"isDvd9\":true"));
        assert!(lb.contains("\"plans\":["));
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn studio_bridge_imports_iso_to_editable_project_and_assets() {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("quark_studio_import_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);

    let out_disc = dir.join("src_disc");
    let out_iso = dir.join("src_disc.iso");
    let mut project = QuarkProject::default();
    project.settings.volume_id = "IMPORT_SRC".to_string();
    project.settings.output_dir = out_disc.to_string_lossy().to_string();
    project.settings.iso_path = out_iso.to_string_lossy().to_string();
    build_project_json(&project.to_json_pretty()).unwrap();
    assert!(out_iso.exists());

    let imported_dir = dir.join("imported_proj");
    let res_json =
        quark_studio_bridge::import_disc_to_project_json(&out_iso, &imported_dir).unwrap();
    let res = parse_json(&res_json).unwrap();
    assert_eq!(res.get_bool("ok"), Some(true));
    assert!(res.get_u64("menusImported").unwrap_or(0) >= 1);
    assert!(res.get_u64("titlesImported").unwrap_or(0) >= 1);
    assert!(res.get_u64("assetsExtracted").unwrap_or(0) >= 2);
    assert!(imported_dir.join("project.quark.json").is_file());
    assert!(imported_dir.join("assets").join("video").is_dir());

    // Ensure the saved project.quark.json uses portable relative paths and parses cleanly
    let saved = fs::read_to_string(imported_dir.join("project.quark.json")).unwrap();
    assert!(saved.contains("./assets/video/"));
    let parsed_proj = QuarkProject::from_json_str(&saved).unwrap();
    assert_eq!(parsed_proj.settings.volume_id, "IMPORT_SRC");
    assert_eq!(parsed_proj.titles.len(), 1);

    let _ = fs::remove_dir_all(&dir);
}
