use quark_es::{audio::build_synthetic_ac3_stream, mpeg2::build_synthetic_mpeg2_stream};
use quark_json::{FromJson, JsonValue, JsonWriter, parse_json};
use quark_project::{QuarkProject, TrackRef};
use quark_spec::types::VideoStandard;
use quark_studio_bridge::{
    StudioState, dispatch,
    encoder::{StudioEncodeRequest, encode_mpeg2_video_json},
};
use std::fs;

#[test]
fn failed_encoder_retry_keeps_existing_stream() {
    let tmp = tempfile::tempdir().unwrap();
    let input = tmp.path().join("wrong-rate.y4m");
    let out = tmp.path().join("prepared.m2v");
    let mut raw = b"YUV4MPEG2 W720 H480 F25:1 Ip A1:1 C420jpeg\nFRAME\n".to_vec();
    raw.resize(raw.len() + 720 * 480 * 3 / 2, 128);
    fs::write(&input, raw).unwrap();
    let previous = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 1, 6);
    fs::write(&out, &previous).unwrap();
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("inputPath", input.to_str().unwrap());
        o.field("outputPath", out.to_str().unwrap());
        o.field("standard", "ntsc");
    });
    let req = StudioEncodeRequest::from_json(&parse_json(&w.finish()).unwrap()).unwrap();
    let error = encode_mpeg2_video_json(&req).unwrap_err();
    assert!(error.contains("25") && error.contains("30000"), "{error}");
    assert_eq!(fs::read(out).unwrap(), previous);
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 2);
}

#[test]
fn shared_slot_conflicts_name_every_assignment_and_duration_cache_tracks_revisions() {
    let tmp = tempfile::tempdir().unwrap();
    let video = tmp.path().join("six.m2v");
    let audio = tmp.path().join("long.ac3");
    fs::write(
        &video,
        build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 1, 6),
    )
    .unwrap();
    fs::write(&audio, build_synthetic_ac3_stream(40)).unwrap();
    let mut p = QuarkProject::default();
    p.titles[0].video_path = video.to_str().unwrap().into();
    p.titles[0].audio_tracks = vec![TrackRef {
        label: "Main".into(),
        language: "en".into(),
        path: audio.to_str().unwrap().into(),
        physical_index: None,
        code_extension: 1,
        application_mode: 0,
        subp_modes: "all".into(),
    }];
    let mut next = p.titles[0].clone();
    next.id = "two".into();
    next.name = "Episode Two".into();
    next.audio_tracks[0].language.clear();
    p.titles.push(next);
    let state = StudioState::new();
    let check = |p: &QuarkProject| -> JsonValue {
        let mut w = JsonWriter::new();
        w.object(|o| o.field("projectJson", p.to_json_pretty().as_str()));
        parse_json(&dispatch("preflight_project", &w.finish(), &state).unwrap()).unwrap()
    };
    let report = check(&p);
    let groups = report.get_array("audioConflicts").unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].get_u64("vts"), Some(1));
    assert_eq!(groups[0].get_u64("slot"), Some(1));
    let tracks = groups[0].get_array("tracks").unwrap();
    assert_eq!(
        tracks
            .iter()
            .map(|t| (t.get_str("id").unwrap(), t.get_str("language").unwrap()))
            .collect::<Vec<_>>(),
        vec![(p.titles[0].id.as_str(), "en"), ("two", "")]
    );
    assert_eq!(report.get_array("durations").unwrap().len(), 2);
    let has_tail = |r: &JsonValue| {
        r.get_array("findings")
            .unwrap()
            .iter()
            .any(|f| f.get_str("message").unwrap().contains("trimmed"))
    };
    assert!(has_tail(&report));
    p.titles[1].audio_tracks[0].language = "en".into();
    fs::write(&audio, build_synthetic_ac3_stream(6)).unwrap();
    let report = check(&p);
    assert_eq!(report.get_array("audioConflicts").unwrap(), []);
    assert!(!has_tail(&report));
}

#[test]
fn prepared_still_survives_reopen_and_renders_into_a_new_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = tmp.path().join("new/scenes");
    let mut p = QuarkProject::default();
    p.menus[0].still_artwork = Some(quark_project::StillArtwork {
        source_video: "source.m2v".into(),
        prepared_video: "page.m2v".into(),
    });
    let mut saved = QuarkProject::from_json_str(&p.to_json_pretty()).unwrap();
    assert_eq!(saved.menus[0].still_artwork, p.menus[0].still_artwork);
    saved.resolve_paths(tmp.path());
    assert!(
        saved
            .media_paths()
            .contains(tmp.path().join("source.m2v").to_str().unwrap())
    );

    let row = "000000".repeat(120) + &"ff0000".repeat(240) + &"000000".repeat(360);
    let pixels = "000000".repeat(720 * 80) + &row.repeat(52) + &"000000".repeat(720 * (480 - 132));
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("standard", "NTSC");
        o.field("aspect", "4:3");
        o.field("folder", folder.to_str().unwrap());
        o.field_array("pages", |a| a.elem(pixels.as_str()));
    });
    let result =
        parse_json(&dispatch("write_scene_pages", &w.finish(), &StudioState::new()).unwrap())
            .unwrap();
    let data = fs::read(result.get_array("paths").unwrap()[0].as_str().unwrap()).unwrap();
    assert_eq!(
        result.get_array("sizes").unwrap()[0].as_u64(),
        Some(data.len() as u64)
    );
    p.menus[0].video_path = result.get_array("paths").unwrap()[0]
        .as_str()
        .unwrap()
        .into();
    let iso = tmp.path().join("proof.iso");
    quark_project::build_project(&p, Some(&tmp.path().join("disc")), Some(&iso)).unwrap();
    let on_disc =
        quark_studio_bridge::menus::decode_disc_menu_preview_data_url(&iso, 1, 1, 1).unwrap();
    let expected = quark_studio_bridge::assets::decode_mpeg2_preview_data_url(
        std::path::Path::new(&p.menus[0].video_path),
        0,
    )
    .unwrap();
    assert!(
        on_disc == expected,
        "The decoded DVD menu must contain the prepared artwork"
    );
    let frame = quark_es::mpeg2_decode::decode_mpeg2_iframe(&data, 0).unwrap();
    let px = |x: usize, y: usize| {
        let i: usize = (y * 720 + x) * 3;
        &frame.rgb[i..i + 3]
    };
    let red = px(200, 100);
    assert!(red[0] > 225 && red[1] < 30 && red[2] < 30, "{red:?}");
    assert!(px(32, 100).iter().all(|&v| v < 20));
}
