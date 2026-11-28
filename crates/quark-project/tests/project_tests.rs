use std::fs;
use std::path::PathBuf;

use quark_project::{
    NamedChapter, NamedScript, ProjectAsset, ProjectLinkAnnotation, QuarkProject, build_project,
};

#[test]
fn project_v2_roundtrip_preserves_studio_metadata_and_builds_clean_dvd() {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("quark_project_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);

    let mut proj = QuarkProject::default();
    proj.meta.name = "My Indie Film".to_string();
    proj.meta.author = "Director".to_string();
    proj.meta.notes = "Director's cut with commentary".to_string();
    proj.settings.volume_id = "INDIE_FILM_DVD".to_string();
    proj.assets.push(ProjectAsset {
        id: "a1".to_string(),
        name: "Feature Video".to_string(),
        category: "video".to_string(),
        path: "/media/feature.m2v".to_string(),
        folder: String::new(),
        notes: "2-pass VBR 6 Mbps".to_string(),
    });
    proj.scripts.push(NamedScript {
        id: "s_intro".to_string(),
        name: "Intro Logic".to_string(),
        domain: "fp".to_string(),
        notes: "Skip intro on replay".to_string(),
        source: "g0 = 1;\njump_ss_vtsm(1, 1, 3);".to_string(),
    });
    proj.titles[0].chapters.push(NamedChapter {
        name: "Act II".to_string(),
        gop_index: 3,
        still_time: 0,
        seamless: false,
        cell_cmd: String::new(),
    });
    proj.links.push(ProjectLinkAnnotation {
        id: "l1".to_string(),
        from_node: "VTSM:1:1".to_string(),
        to_node: "VTST:1:1".to_string(),
        label: "Play Movie Button".to_string(),
        notes: "Main CTA".to_string(),
    });

    let proj_path = dir.join("film.quark.json");
    proj.save(&proj_path).unwrap();
    let loaded = QuarkProject::load(&proj_path).unwrap();
    assert_eq!(loaded, proj);

    // Verify legacy v1 migration also succeeds
    let v1 = r#"{"version":1,"volumeId":"LEGACY_V1","standard":"PAL","buttons":[{"id":1,"label":"Play","x1":100,"y1":100,"x2":300,"y2":160,"scheme":1,"up":1,"down":1,"left":1,"right":1,"command":"JumpVTS_TT 1"}]}"#;
    let migrated = QuarkProject::from_json_str(v1).unwrap();
    assert_eq!(migrated.settings.volume_id, "LEGACY_V1");
    assert_eq!(migrated.settings.standard, "PAL");
    assert_eq!(migrated.menus[0].buttons.len(), 1);

    // Build disc + ISO headlessly from v2 project
    let out_dir = dir.join("built_disc");
    let out_iso = dir.join("built_disc.iso");
    let res = build_project(&loaded, Some(&out_dir), Some(&out_iso)).unwrap();
    assert!(
        res.verification.is_ok(),
        "{:?}",
        res.verification.diagnostics
    );
    assert_eq!(res.verification.error_count(), 0);
    assert!(out_iso.exists());

    // Also verify full PAL (720x576 @ 25 fps) project build + verify + ISO mastering!
    let mut pal_proj = loaded;
    pal_proj.settings.volume_id = "INDIE_PAL_DVD".to_string();
    pal_proj.settings.standard = "PAL".to_string();
    let pal_out_dir = dir.join("built_pal_disc");
    let pal_out_iso = dir.join("built_pal_disc.iso");
    let pal_res = build_project(&pal_proj, Some(&pal_out_dir), Some(&pal_out_iso)).unwrap();
    assert!(
        pal_res.verification.is_ok(),
        "PAL verify failed: {:?}",
        pal_res.verification.diagnostics
    );
    assert_eq!(pal_res.verification.error_count(), 0);
    assert_eq!(pal_res.verification.warning_count(), 0);
    assert!(pal_out_iso.exists());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn opening_a_project_rejects_lossy_numeric_fields_and_future_versions() {
    for text in [
        r#"{"schemaVersion":3}"#,
        r#"{"schemaVersion":2,"titles":[{"vts":1.5}]}"#,
        r#"{"schemaVersion":2,"menus":[{"stillTime":256}]}"#,
        r#"{"buttons":[{"x1":-1}]}"#,
    ] {
        assert!(
            quark_project::QuarkProject::from_json_str(text).is_err(),
            "{text}"
        );
    }
}
