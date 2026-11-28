use quark_json::{JsonValue, JsonWriter, parse_json};
use quark_project::QuarkProject;
use quark_studio_bridge::{StudioState, dispatch};
use std::path::Path;

fn proof(
    p: &QuarkProject,
    menu: &str,
    mode: &str,
    button: u8,
    state: &str,
    ticks: u64,
    disc: &Path,
) -> JsonValue {
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("projectJson", p.to_json_pretty().as_str());
        o.field("menu", menu);
        o.field("mode", mode);
        o.field("button", button);
        o.field("state", state);
        o.field("ticks", ticks);
        o.field("disc", disc.to_str().unwrap());
    });
    parse_json(&dispatch("menu_overlay_proof", &w.finish(), &StudioState::new()).unwrap()).unwrap()
}

#[test]
fn prepared_mask_survives_iso_and_only_focused_rectangle_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mask.sup");
    let disc = dir.path().join("proof.iso");
    let mut p = QuarkProject::default();
    let req = format!(
        r#"{{"standard":"NTSC","menu":true,"output":{},"cues":[{{"startTicks":0,"x":120,"y":150,"width":4,"height":2,"pixels":"01233210","colors":"3210","alpha":"0000"}}]}}"#,
        quote(path.to_str().unwrap())
    );
    dispatch("prepare_subpictures", &req, &StudioState::new()).unwrap();
    assert!(dispatch("prepare_subpictures", &req, &StudioState::new()).is_err());
    let original = std::fs::read(&path).unwrap();
    let revised = req
        .replace("\"menu\":true", "\"menu\":true,\"update\":true")
        .replace("01233210", "33333333");
    dispatch("prepare_subpictures", &revised, &StudioState::new()).unwrap();
    let updated = std::fs::read(&path).unwrap();
    assert_ne!(updated, original);
    assert!(
        dispatch(
            "prepare_subpictures",
            &revised.replace("33333333", "x"),
            &StudioState::new()
        )
        .is_err()
    );
    assert_eq!(std::fs::read(&path).unwrap(), updated);
    dispatch(
        "prepare_subpictures",
        &revised.replace("33333333", "01233210"),
        &StudioState::new(),
    )
    .unwrap();
    let title_path = dir.path().join("title.sup");
    let cue = req
        .replace(
            &quote(path.to_str().unwrap()),
            &quote(title_path.to_str().unwrap()),
        )
        .replace("\"menu\":true", "\"menu\":false")
        .replace("\"startTicks\":0", "\"startTicks\":0,\"endTicks\":8192")
        .replace("\"alpha\":\"0000\"", "\"alpha\":\"fff0\"");
    dispatch("prepare_subpictures", &cue, &StudioState::new()).unwrap();
    p.titles[0].subtitle_tracks.push(quark_project::TrackRef {
        path: title_path.to_string_lossy().into_owned(),
        physical_index: None,
        label: "English".into(),
        language: "en".into(),
        code_extension: 1,
        application_mode: 0,
        subp_modes: "all".into(),
    });
    let m = &mut p.menus[0];
    m.overlay_image_path = path.to_str().unwrap().into();
    m.buttons[1].x1 = 122;
    m.buttons[1].x2 = 135;
    m.buttons[1].y1 = 150;
    m.buttons[1].y2 = 165;
    m.color_schemes = [[0x3210_ffff, 0x3210_0000]; 3];
    let menu = m.id.clone();
    quark_project::build_project(&p, Some(&dir.path().join("disc")), Some(&disc)).unwrap();
    for (button, state, count) in [
        (1, "normal", 0),
        (1, "selected", 8),
        (2, "selected", 4),
        (1, "activated", 0),
    ] {
        let f = proof(&p, &menu, "standard", button, state, 0, &disc);
        assert_eq!(f.get_u64("differentPixels"), Some(0));
        assert_eq!(f.get_u64("visiblePixels"), Some(count));
    }
    for (ticks, visible) in [(0, 6), (8191, 6), (8192, 0)] {
        let mut w = JsonWriter::new();
        w.object(|o| {
            o.field("projectJson", p.to_json_pretty().as_str());
            o.field("title", p.titles[0].id.as_str());
            o.field("track", 0);
            o.field("ticks", ticks);
            o.field("disc", disc.to_str().unwrap());
        });
        let f =
            parse_json(&dispatch("title_overlay_proof", &w.finish(), &StudioState::new()).unwrap())
                .unwrap();
        assert_eq!(f.get_u64("visiblePixels"), Some(visible));
        assert_eq!(f.get_u64("differentPixels"), Some(0));
    }
    p.menus[0].clut[1] ^= 0xff;
    assert_eq!(
        proof(&p, &menu, "standard", 1, "selected", 0, &disc).get_u64("differentPixels"),
        Some(2)
    );
}
fn quote(s: &str) -> String {
    let mut w = JsonWriter::new();
    w.value(s);
    w.finish()
}

#[test]
#[ignore = "uses a local imported DVD project and its matching source or rebuilt ISO"]
fn reference_disc_overlay() {
    let doc = std::env::var("QUARK_PROOF_PROJECT").unwrap();
    let doc = Path::new(&doc).canonicalize().unwrap();
    let mut p = QuarkProject::load(&doc).unwrap();
    p.resolve_paths(doc.parent().unwrap());
    let disc = std::env::var("QUARK_PROOF_DISC").unwrap();
    let menu = std::env::var("QUARK_PROOF_MENU").unwrap();
    let modes = std::env::var("QUARK_PROOF_MODES").unwrap();
    for mode in modes.split(',') {
        let mut focused = Vec::new();
        for (button, state) in [
            (1, "normal"),
            (1, "selected"),
            (2, "selected"),
            (1, "activated"),
        ] {
            let f = proof(&p, &menu, mode, button, state, 45_000, Path::new(&disc));
            println!(
                "{menu} {mode} {button} {state} stream {:?} group {:?} visible {:?} differences {:?}",
                f.get_u64("stream"),
                f.get_u64("group"),
                f.get_u64("visiblePixels"),
                f.get_u64("differentPixels")
            );
            assert_eq!(f.get_u64("differentPixels"), Some(0));
            if state == "selected" && f.get_u64("group").is_some() {
                assert!(f.get_u64("visiblePixels").unwrap() > 0);
                focused.push(f.get_str("dataUrl").unwrap().to_owned());
            }
        }
        if focused.is_empty() {
            assert_eq!(mode, "panScan", "Expected an authored button bank");
        } else {
            assert!(
                focused.len() == 2 && focused[0] != focused[1],
                "Changing focus must change the overlay"
            );
        }
    }
}
