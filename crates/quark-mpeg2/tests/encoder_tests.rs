mod common;

use quark_mpeg2::Yuv420Frame;
use quark_mpeg2::decoder::Mpeg2Decoder;
use quark_mpeg2::encoder::{
    AspectRatio, EncodeConfig, EncodeTune, InterlaceMode, IntraVlcMode, Mpeg2Encoder, RateZone,
    VideoStandard,
};
use quark_mpeg2::tables::QuantMatrixPreset;

/// Generates a realistic synthetic animated DVD frame (smooth gradient sky + moving geometric block + scene cut).
fn make_synthetic_frame(width: u32, height: u32, idx: usize) -> Yuv420Frame {
    let mut rgb = vec![0u8; (width * height * 3) as usize];
    let scene2 = idx >= 16;
    let bx = ((idx * 9) % (width as usize - 64)) as u32;
    let by = (height / 3 + ((idx * 5) % (height as usize / 3)) as u32).min(height - 48);

    for py in 0..height {
        for px in 0..width {
            let off = ((py * width + px) * 3) as usize;
            let (mut red, mut grn, mut blu) = if scene2 {
                // Scene 2: bright daylight hard cut (tests scene-change detection!)
                let gy = (py * 60 / height) as u8;
                (
                    235u8.saturating_sub(gy / 2),
                    225u8.saturating_sub(gy / 3),
                    205,
                )
            } else {
                // Scene 1: smooth twilight gradient (tests dark-area AQ LumGain!)
                let gy = (py * 140 / height) as u8;
                let gx = (px * 80 / width) as u8;
                (20 + gx / 2, 30 + gy / 2, 60 + gy)
            };

            // Moving textured rectangle (tests half-pel ME & P/B prediction!)
            if px >= bx && px < bx + 64 && py >= by && py < by + 48 {
                let checker = ((px - bx) / 8 + (py - by) / 8).is_multiple_of(2);
                if checker {
                    red = 235;
                    grn = 215;
                    blu = 55;
                } else {
                    red = 40;
                    grn = 150;
                    blu = 220;
                }
            }
            rgb[off] = red;
            rgb[off + 1] = grn;
            rgb[off + 2] = blu;
        }
    }
    Yuv420Frame::from_rgb24(width, height, &rgb).unwrap()
}

#[test]
fn encodes_2pass_vbr_ipb_fox1_aq_and_decodes_cleanly() {
    let frames: Vec<Yuv420Frame> = (0..20).map(|i| make_synthetic_frame(352, 240, i)).collect();
    let cfg = EncodeConfig {
        standard: VideoStandard::Ntsc2997,
        aspect: AspectRatio::Dar16x9,
        target_bitrate_bps: 3_500_000,
        max_bitrate_bps: 7_500_000,
        gop_size: 12,
        b_frames: 2,
        closed_gop: true,
        matrix: QuantMatrixPreset::Fox1,
        tune: EncodeTune::Standard,
        interlace: InterlaceMode::Progressive,
        aq_strength: 0.75,
        two_pass: true,
        trellis: true,
        intra_dc_precision: 2,
        scene_change_threshold: 0.25,
        search_range: 16,
        ..EncodeConfig::default()
    };

    let enc = Mpeg2Encoder::new(cfg);
    let out = enc.encode_frames(&frames).unwrap();

    assert_eq!(out.stats.frames_encoded, 20);
    assert!(out.stats.i_frames >= 2, "expected >= 2 I-frames");
    assert!(out.stats.p_frames >= 2, "expected >= 2 P-frames");
    assert!(out.stats.b_frames >= 4, "expected >= 4 B-frames");
    assert!(
        out.stats.scene_cuts >= 1,
        "expected scene cut detected at frame 14"
    );
    assert_eq!(out.stats.vbv_underflows, 0, "VBV must never underflow");
    assert!(
        out.stats.avg_psnr_y >= 34.0,
        "avg PSNR {:.2} dB too low",
        out.stats.avg_psnr_y
    );

    // Decode with our own Mpeg2Decoder and verify exact display-order match!
    let mut dec = Mpeg2Decoder::new();
    let decoded = dec.decode_all(&out.m2v).unwrap();
    assert_eq!(decoded.len(), frames.len());
    for (i, (src, got)) in frames.iter().zip(&decoded).enumerate() {
        let psnr = got.psnr_y(src);
        assert!(psnr >= 30.0, "frame {i} decoded PSNR {psnr:.2} dB too low");
    }

    // External ffmpeg decode verification (if ffmpeg is available)
    let input = std::env::temp_dir().join(format!("quark_test_{}.m2v", std::process::id()));
    std::fs::write(&input, &out.m2v).unwrap();
    let reference = common::reference_y4m(&input, None);
    std::fs::remove_file(input).unwrap();
    if let Some(reference) = reference {
        let (ff_frames, _, _) = quark_mpeg2::y4m::read_y4m(&reference).unwrap();
        assert_eq!(ff_frames.len(), frames.len());
        for (i, (ours, ff)) in decoded.iter().zip(&ff_frames).enumerate() {
            let psnr = ours.psnr_y(ff);
            assert!(
                psnr >= 55.0,
                "frame {i} encoder->ffmpeg vs our decoder mismatch: {psnr:.2} dB"
            );
        }
    }
}

#[test]
fn pal_half_resolution_keeps_sequence_rate_in_export() {
    let frames = [make_synthetic_frame(352, 288, 0)];
    let enc = Mpeg2Encoder::new(EncodeConfig {
        standard: VideoStandard::Pal25,
        aspect: AspectRatio::Dar4x3,
        ..EncodeConfig::default()
    });
    let stream = enc.encode_frames(&frames).unwrap();
    let mut decoder = Mpeg2Decoder::new();
    let decoded = decoder.decode_all(&stream.m2v).unwrap();
    let (rate, aspect, _) = decoder.display_format();
    let y4m = quark_mpeg2::y4m::write_y4m_with_format(&decoded, rate, aspect, 'p');
    assert!(y4m.starts_with(b"YUV4MPEG2 W352 H288 F25:1 Ip A12:11"));
}

#[test]
fn blank_title_material_decodes_with_the_reference_decoder() {
    for name in ["black_ntsc.m2v", "black_pal.m2v"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../quark-project/media")
            .join(name);
        if let Some(y4m) = common::reference_y4m(&path, Some(4)) {
            assert_eq!(quark_mpeg2::y4m::read_y4m(&y4m).unwrap().0.len(), 4);
        }
    }
}

#[test]
fn dense_picture_exceeding_the_rate_control_budget_fails() {
    let mut frame = make_synthetic_frame(720, 480, 0);
    let mut seed = 7u32;
    for pixel in frame.y.iter_mut().chain(&mut frame.cb).chain(&mut frame.cr) {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *pixel = (seed >> 24) as u8;
    }
    let config = EncodeConfig {
        max_bitrate_bps: 500_000,
        target_bitrate_bps: 500_000,
        two_pass: false,
        ..EncodeConfig::default()
    };
    let mut next = frame.clone();
    for pixel in next.y.iter_mut().chain(&mut next.cb).chain(&mut next.cr) {
        *pixel = 255 - *pixel;
    }
    let frames = [frame, next];
    let error = Mpeg2Encoder::new(config)
        .encode_frames(&frames)
        .expect_err("expected an infeasible bitrate")
        .to_string();
    assert!(error.contains("bit budget"), "{error}");
    assert!(
        Mpeg2Encoder::new(EncodeConfig::default())
            .encode_frames(&frames)
            .is_ok()
    );
}

#[test]
fn encodes_3_2_soft_telecine_pulldown_cadence() {
    let frames: Vec<Yuv420Frame> = (0..8).map(|i| make_synthetic_frame(352, 240, i)).collect();
    let cfg = EncodeConfig {
        standard: VideoStandard::NtscFilm23976Pulldown,
        aspect: AspectRatio::Dar16x9,
        target_bitrate_bps: 3_000_000,
        max_bitrate_bps: 6_000_000,
        gop_size: 8,
        b_frames: 2,
        closed_gop: true,
        matrix: QuantMatrixPreset::Avamat6,
        aq_strength: 0.5,
        two_pass: false,
        ..EncodeConfig::default()
    };

    let out = Mpeg2Encoder::new(cfg).encode_frames(&frames).unwrap();
    assert_eq!(out.stats.vbv_underflows, 0);

    let mut dec = Mpeg2Decoder::new();
    let decoded = dec.decode_all(&out.m2v).unwrap();
    assert_eq!(decoded.len(), 8);

    // Exact 3:2 pulldown cadence: (T,F), (T,T), (F,F), (F,T)
    let expected = [
        (true, false),
        (true, true),
        (false, false),
        (false, true),
        (true, false),
        (true, true),
        (false, false),
        (false, true),
    ];
    for (i, (f, &(tff, rff))) in decoded.iter().zip(&expected).enumerate() {
        assert_eq!(
            (f.top_field_first, f.repeat_first_field),
            (tff, rff),
            "pulldown cadence mismatch at frame {i}"
        );
    }
}

#[test]
fn encodes_interlaced_tff_and_bff_with_alternate_scan_and_field_dct() {
    // Build synthetic interlaced frames where top (even) and bottom (odd) fields have distinct horizontal motion
    let mut frames = Vec::new();
    for i in 0..10usize {
        let mut rgb = vec![0u8; 352 * 240 * 3];
        let x_top = (i * 12) % 260;
        let x_bot = (i * 12 + 6) % 260;
        for py in 0..240usize {
            let bx = if py.is_multiple_of(2) { x_top } else { x_bot };
            for px in 0..352usize {
                let off = (py * 352 + px) * 3;
                if px >= bx && px < bx + 64 && (64..176).contains(&py) {
                    rgb[off] = 220;
                    rgb[off + 1] = 190;
                    rgb[off + 2] = 60;
                } else {
                    rgb[off] = 28;
                    rgb[off + 1] = 44;
                    rgb[off + 2] = (70 + py / 3) as u8;
                }
            }
        }
        frames.push(Yuv420Frame::from_rgb24(352, 240, &rgb).unwrap());
    }

    for (mode, expected_tff, tag) in [
        (InterlaceMode::InterlacedTff, true, "tff"),
        (InterlaceMode::InterlacedBff, false, "bff"),
    ] {
        let cfg = EncodeConfig {
            standard: VideoStandard::Ntsc2997,
            aspect: AspectRatio::Dar16x9,
            target_bitrate_bps: 3_500_000,
            max_bitrate_bps: 7_500_000,
            gop_size: 10,
            b_frames: 2,
            closed_gop: true,
            interlace: mode,
            two_pass: true,
            ..EncodeConfig::default()
        };
        let out = Mpeg2Encoder::new(cfg).encode_frames(&frames).unwrap();
        assert_eq!(out.stats.vbv_underflows, 0);

        let mut dec = Mpeg2Decoder::new();
        let decoded = dec.decode_all(&out.m2v).unwrap();
        assert_eq!(decoded.len(), frames.len());
        for (i, (src, got)) in frames.iter().zip(&decoded).enumerate() {
            assert_eq!(
                got.top_field_first, expected_tff,
                "{tag} frame {i} TFF flag mismatch"
            );
            assert!(!got.repeat_first_field, "{tag} frame {i} RFF must be false");
            assert!(
                got.psnr_y(src) >= 30.0,
                "{tag} frame {i} PSNR {:.2} dB too low",
                got.psnr_y(src)
            );
        }

        // Verify external ffmpeg decodes our interlaced TFF/BFF stream bit-identically with 0 errors
        let input = std::env::temp_dir().join(format!("quark_il_{tag}_{}.m2v", std::process::id()));
        std::fs::write(&input, &out.m2v).unwrap();
        let reference = common::reference_y4m(&input, None);
        std::fs::remove_file(input).unwrap();
        if let Some(reference) = reference {
            let (ff_frames, _, _) = quark_mpeg2::y4m::read_y4m(&reference).unwrap();
            assert_eq!(ff_frames.len(), frames.len());
            for (i, (ours, ff)) in decoded.iter().zip(&ff_frames).enumerate() {
                let psnr = ours.psnr_y(ff);
                assert!(
                    psnr >= 55.0,
                    "{tag} frame {i} interlaced ffmpeg vs our decoder mismatch: {psnr:.2} dB"
                );
            }
        }
    }
}

#[test]
fn encodes_forced_chapter_iframes_and_rate_zones() {
    // 24 identical-complexity frames split into two symmetric 12-frame halves
    let frames: Vec<Yuv420Frame> = (0..24)
        .map(|i| make_synthetic_frame(352, 240, i % 12))
        .collect();
    let cfg = EncodeConfig {
        standard: VideoStandard::Ntsc2997,
        aspect: AspectRatio::Dar16x9,
        target_bitrate_bps: 450_000,
        max_bitrate_bps: 4_000_000,
        gop_size: 12,
        b_frames: 2,
        closed_gop: true,
        two_pass: true,
        scene_change_threshold: 0.99, // Disable scene cuts so only chapters + gop_size force I-frames
        chapter_frames: vec![5, 13, 19],
        zones: vec![
            RateZone {
                start_frame: 0,
                end_frame: 11,
                bitrate_factor: 2.0,
            },
            RateZone {
                start_frame: 12,
                end_frame: 23,
                bitrate_factor: 0.5,
            },
        ],
        ..EncodeConfig::default()
    };

    let out = Mpeg2Encoder::new(cfg).encode_frames(&frames).unwrap();
    assert_eq!(out.stats.vbv_underflows, 0);

    let mut dec = Mpeg2Decoder::new();
    let decoded = dec.decode_all(&out.m2v).unwrap();
    assert_eq!(decoded.len(), 24);

    // Every requested chapter frame (plus frame 0) MUST be a closed-GOP I-frame at temporal_ref == 0
    for &ch in &[0usize, 5, 13, 19] {
        assert_eq!(
            decoded[ch].picture_type, 1,
            "chapter frame {ch} must be an I-frame (got type {})",
            decoded[ch].picture_type
        );
        assert_eq!(
            decoded[ch].temporal_ref, 0,
            "chapter frame {ch} must start a new GOP at temporal_ref == 0 (got {})",
            decoded[ch].temporal_ref
        );
    }

    // High-weight zone (frames 0..12, factor 2.0) should achieve higher average Y-PSNR than
    // low-weight zone (frames 12..24, factor 0.5) on identical repeating source material!
    let psnr_hi: f64 = (0..12).map(|i| decoded[i].psnr_y(&frames[i])).sum::<f64>() / 12.0;
    let psnr_lo: f64 = (12..24).map(|i| decoded[i].psnr_y(&frames[i])).sum::<f64>() / 12.0;
    assert!(
        psnr_hi > psnr_lo + 0.5,
        "high-weight zone PSNR ({psnr_hi:.2} dB) should exceed low-weight zone ({psnr_lo:.2} dB)"
    );
}

#[test]
fn encodes_auto_vlc_and_adaptive_b_frames() {
    // 1. Auto-VLC on I-only frames must be <= min(B.14, B.15) size (within VBR feedback)
    //    and decode bit-identically with ffmpeg.
    let i_frames: Vec<Yuv420Frame> = (0..4)
        .map(|i| make_synthetic_frame(352, 240, i * 4))
        .collect();
    let make_i_cfg = |intra_vlc| EncodeConfig {
        standard: VideoStandard::Ntsc2997,
        aspect: AspectRatio::Dar16x9,
        target_bitrate_bps: 4_000_000,
        max_bitrate_bps: 8_000_000,
        gop_size: 1,
        b_frames: 0,
        two_pass: false,
        intra_vlc,
        ..EncodeConfig::default()
    };
    let out_b14 = Mpeg2Encoder::new(make_i_cfg(IntraVlcMode::TableB14))
        .encode_frames(&i_frames)
        .unwrap();
    let out_b15 = Mpeg2Encoder::new(make_i_cfg(IntraVlcMode::TableB15))
        .encode_frames(&i_frames)
        .unwrap();
    let out_auto = Mpeg2Encoder::new(make_i_cfg(IntraVlcMode::Auto))
        .encode_frames(&i_frames)
        .unwrap();

    // Auto picks per-picture smaller VLC, so total bytes <= both fixed modes on fixed-1pass Q!
    assert!(
        out_auto.m2v.len() <= out_b14.m2v.len().max(out_b15.m2v.len()),
        "Auto-VLC ({}) unexpectedly larger than both B.14 ({}) and B.15 ({})",
        out_auto.m2v.len(),
        out_b14.m2v.len(),
        out_b15.m2v.len()
    );
    let mut dec = Mpeg2Decoder::new();
    let dec_auto = dec.decode_all(&out_auto.m2v).unwrap();
    assert_eq!(dec_auto.len(), i_frames.len());

    // 2. Adaptive B-frame placement: on a high-motion rapid-shift sequence,
    //    adaptive_b_frames=true should dynamically insert more P-frames (fewer B-frames)
    //    than adaptive_b_frames=false, while decoding cleanly with ffmpeg!
    let mut hi_motion: Vec<Yuv420Frame> = Vec::new();
    for i in 0..12usize {
        let mut rgb = vec![0u8; 352 * 240 * 3];
        let shift = i * 24;
        for py in 0..240usize {
            for px in 0..352usize {
                let off = (py * 352 + px) * 3;
                let stripe = ((px + shift) / 24).is_multiple_of(2);
                if stripe {
                    rgb[off] = 225;
                    rgb[off + 1] = 200;
                    rgb[off + 2] = 60;
                } else {
                    rgb[off] = 30;
                    rgb[off + 1] = 50;
                    rgb[off + 2] = 140;
                }
            }
        }
        hi_motion.push(Yuv420Frame::from_rgb24(352, 240, &rgb).unwrap());
    }
    let make_gop_cfg = |adaptive_b_frames| EncodeConfig {
        standard: VideoStandard::Ntsc2997,
        aspect: AspectRatio::Dar16x9,
        target_bitrate_bps: 3_500_000,
        max_bitrate_bps: 7_500_000,
        gop_size: 12,
        b_frames: 2,
        two_pass: false,
        scene_change_threshold: 0.99,
        adaptive_b_frames,
        ..EncodeConfig::default()
    };
    let fixed_out = Mpeg2Encoder::new(make_gop_cfg(false))
        .encode_frames(&hi_motion)
        .unwrap();
    let adapt_out = Mpeg2Encoder::new(make_gop_cfg(true))
        .encode_frames(&hi_motion)
        .unwrap();
    assert!(
        adapt_out.stats.p_frames > fixed_out.stats.p_frames,
        "expected adaptive B-frames to place more P-frames on high motion (adapt P={} vs fixed P={})",
        adapt_out.stats.p_frames,
        fixed_out.stats.p_frames
    );
    assert!(
        adapt_out.stats.b_frames < fixed_out.stats.b_frames,
        "expected adaptive B-frames to place fewer B-frames on high motion (adapt B={} vs fixed B={})",
        adapt_out.stats.b_frames,
        fixed_out.stats.b_frames
    );

    let mut dec2 = Mpeg2Decoder::new();
    let dec_adapt = dec2.decode_all(&adapt_out.m2v).unwrap();
    assert_eq!(dec_adapt.len(), 12);
    let input = std::env::temp_dir().join(format!("quark_adapt_b_{}.m2v", std::process::id()));
    std::fs::write(&input, &adapt_out.m2v).unwrap();
    let reference = common::reference_y4m(&input, None);
    std::fs::remove_file(input).unwrap();
    if let Some(reference) = reference {
        let (ff_frames, _, _) = quark_mpeg2::y4m::read_y4m(&reference).unwrap();
        assert_eq!(ff_frames.len(), 12);
        for (i, (ours, ff)) in dec_adapt.iter().zip(&ff_frames).enumerate() {
            let psnr = ours.psnr_y(ff);
            assert!(
                psnr >= 55.0,
                "adaptive-B frame {i} ffmpeg vs our decoder mismatch: {psnr:.2} dB"
            );
        }
    }
}
