use quark_es::audio::{analyze_ac3, build_synthetic_ac3_stream};
use quark_es::mpeg2::analyze_mpeg2_video;
use quark_json::{FromJson, parse_json};
use quark_mpeg2::Yuv420Frame;
use quark_mpeg2::encoder::{EncodeConfig, Mpeg2Encoder};
use quark_mux::{DEFAULT_INITIAL_PTM, MuxAudioTrack, MuxJob, mux_vob};
use quark_spec::types::PuoMask;
use quark_studio_bridge::encoder::StudioEncodeRequest;
use quark_verify::{VerificationReport, verify_vob_stream_deep};

#[test]
fn studio_bandwidth_reservation_is_opt_in_and_integer_checked() {
    let parse = |extra: &str| {
        StudioEncodeRequest::from_json(
            &parse_json(&format!(
                r#"{{"inputPath":"in.y4m","outputPath":"out.m2v"{extra}}}"#
            ))
            .unwrap(),
        )
        .map(|r| r.strict_mux_reserve_kbps)
    };
    assert_eq!(parse("").unwrap(), None);
    assert_eq!(parse(r#","strictMuxReserveKbps":0"#).unwrap(), Some(0));
    assert_eq!(
        parse(r#","strictMuxReserveKbps":1500"#).unwrap(),
        Some(1500)
    );
    for n in ["-1", "0.5", "10080", "4294967296", "false"] {
        assert!(parse(&format!(r#","strictMuxReserveKbps":{n}"#)).is_err());
    }
}

#[test]
fn strict_encoder_shapes_a_burst_and_muxes_with_two_audio_tracks() {
    // A detailed still needs a large initial I picture followed by small predicted pictures.
    let mut frame = Yuv420Frame::new_blank(352, 240);
    let mut rng = 1_u32;
    for y in &mut frame.y {
        rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *y = 16 + ((rng >> 24) as u8 % 220);
    }
    let frames = vec![frame; 16];
    let config = EncodeConfig {
        max_bitrate_bps: 8_900_000,
        target_bitrate_bps: 6_500_000,
        trellis: false,
        search_range: 4,
        ..EncodeConfig::default()
    };
    let encode = |reserve| {
        Mpeg2Encoder::new(EncodeConfig {
            strict_mux_reserve_kbps: reserve,
            ..config.clone()
        })
        .encode_frames(&frames)
    };
    // An intentionally tight reservation makes the burst limit observable on a small fixture.
    let normal = encode(None).unwrap();
    let strict = encode(Some(6800)).unwrap();
    let original = analyze_mpeg2_video(&normal.m2v).unwrap();
    let guarded = analyze_mpeg2_video(&strict.m2v).unwrap();
    let first_len = |v: &quark_es::mpeg2::Mpeg2VideoInfo| v.gops[0].pictures[1].offset;
    let first_budget_bytes = 19 * 2009; // 100 ms at 3.28 Mb/s buys 20 sectors including a NAV.
    assert!(first_len(&original) > first_budget_bytes);
    assert!(first_len(&guarded) <= first_budget_bytes);
    assert_eq!(guarded.total_frames, frames.len());
    assert_eq!(guarded.total_duration_ticks, original.total_duration_ticks);
    assert_eq!(guarded.bitrate_bps, 8_900_000);
    assert_eq!(guarded.bitrate_bps, original.bitrate_bps);

    let audio = build_synthetic_ac3_stream(16);
    let track = MuxAudioTrack {
        data: &audio,
        info: analyze_ac3(&audio).unwrap(),
    };
    let out = mux_vob(&MuxJob {
        video_data: &strict.m2v,
        video_info: guarded,
        audio_tracks: vec![track.clone(), track],
        spu_events: vec![],
        vob_id: 1,
        cell_start_gops: vec![0],
        hli: None,
        uop_ctl: PuoMask(0),
        initial_ptm: DEFAULT_INITIAL_PTM,
    })
    .unwrap();
    let mut report = VerificationReport::default();
    verify_vob_stream_deep(&out.vob_bytes, "strict encode", &mut report);
    assert_eq!(report.pstd_analysis.underflow_count, 0);
    assert_eq!(report.pstd_analysis.overflow_count, 0);

    let err = encode(Some(10_079)).unwrap_err().to_string();
    assert!(err.contains("strict disc delivery budget"), "{err}");
}
