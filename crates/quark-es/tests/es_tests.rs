use quark_es::audio::{analyze_ac3, build_synthetic_ac3_stream};
use quark_es::mpeg2::{analyze_mpeg2_video, build_synthetic_mpeg2_stream};
use quark_es::spu::{
    SpuEncodeConfig, SupEvent, encode_spu_packet, parse_sup_stream, write_sup_stream,
};
use quark_spec::types::VideoStandard;

#[test]
fn synthetic_ntsc_and_pal_mpeg2_are_compliant() {
    for std in [VideoStandard::Ntsc, VideoStandard::Pal] {
        let data = build_synthetic_mpeg2_stream(std, 4, 12);
        let info = analyze_mpeg2_video(&data).unwrap();
        assert!(info.is_mpeg2);
        assert_eq!(info.standard, std);
        assert_eq!(info.gops.len(), 4);
        assert_eq!(info.total_frames, 48);
        assert!(info.is_dvd_compliant(), "issues: {:?}", info.issues);
    }
}

#[test]
fn mpeg2_detects_oversized_gop() {
    // 20 frames in one NTSC GOP = 40 fields > 36 max fields
    let data = build_synthetic_mpeg2_stream(VideoStandard::Ntsc, 1, 20);
    let info = analyze_mpeg2_video(&data).unwrap();
    assert!(!info.is_dvd_compliant());
    assert!(info.issues.iter().any(|i| i.code == "ES-VID-006"));
}

#[test]
fn ac3_parser_and_sample_rate_validation() {
    let ac3 = build_synthetic_ac3_stream(10);
    let info = analyze_ac3(&ac3).unwrap();
    assert_eq!(info.sample_rate_hz, 48_000);
    assert_eq!(info.bitrate_kbps, 192);
    assert_eq!(info.channels, 2);
    assert_eq!(info.frames.len(), 10);
    assert!(info.is_dvd_compliant());

    // Change sample rate to 44.1 kHz (fscod = 1 -> 0x40) -> illegal for DVD-Video
    let mut bad = ac3.clone();
    bad[4] |= 0x40;
    let bad_info = analyze_ac3(&bad).unwrap();
    assert!(!bad_info.is_dvd_compliant());
    assert!(bad_info.issues.iter().any(|i| i.code == "ES-AUD-001"));
}

#[test]
fn spu_packet_encoder_builds_valid_interlaced_packet() {
    let width = 120u16;
    let height = 32u16;
    let mut pixels = vec![0u8; usize::from(width) * usize::from(height)];
    for y in 4..28 {
        for x in 10..110 {
            pixels[y * usize::from(width) + x] = 2;
        }
    }
    let cfg = SpuEncodeConfig {
        x_start: 100,
        y_start: 200,
        width,
        height,
        colors: [3, 2, 1, 0],
        contrast: [15, 15, 10, 0],
        forced: true,
        duration_ticks: Some(90_000),
    };
    let pkt = encode_spu_packet(&pixels, &cfg).unwrap();
    assert_eq!(pkt.len() % 2, 0);
    let declared_size = u16::from_be_bytes([pkt[0], pkt[1]]) as usize;
    assert_eq!(declared_size, pkt.len());

    // Decode SPU packet back to 2-bit pixels and render transparent RGBA PNG with custom CLUT
    let decoded = quark_es::spu::decode_spu_packet(&pkt).unwrap();
    assert_eq!(
        (
            decoded.x_start,
            decoded.y_start,
            decoded.width,
            decoded.height
        ),
        (100, 200, width, height)
    );
    assert_eq!(decoded.colors, cfg.colors);
    assert_eq!(decoded.contrast, cfg.contrast);
    assert!(decoded.forced);
    assert_eq!(decoded.pixels, pixels);
    let png = decoded.to_rgba_png_bytes(&[0x0010_8080; 16]);
    assert_eq!(&png[0..8], b"\x89PNG\r\n\x1a\n");

    // Round-trip through .sup format
    let events = vec![
        SupEvent {
            pts_90khz: 90_000,
            packet: pkt.clone(),
        },
        SupEvent {
            pts_90khz: 270_000,
            packet: pkt,
        },
    ];
    let sup_bytes = write_sup_stream(&events);
    let parsed = parse_sup_stream(&sup_bytes).unwrap();
    assert_eq!(parsed, events);
}

#[test]
fn dts_sst_son_and_bmp_to_spu_pipeline() {
    use quark_es::audio::{analyze_audio_auto, build_synthetic_dts_stream};
    use quark_es::spu::encode_image_to_spu;
    use quark_es::sub_scripts::parse_subtitle_script;

    // 1. DTS core analyzer
    let dts = build_synthetic_dts_stream(12);
    let info = analyze_audio_auto(&dts).unwrap();
    assert!(info.is_dvd_compliant());
    assert_eq!(info.sample_rate_hz, 48_000);
    assert_eq!(info.bitrate_kbps, 768);
    assert_eq!(info.frames.len(), 12);

    // 2. .sst / .son bitmap subtitle script parser
    let sst = r"
        Directory ./subs
        Display_Area (0 2 719 478)
        Color (3 2 1 0)
        Contrast (15 15 15 0)
        0001 00:00:01:00 00:00:03:15 sub_0001.bmp
        Forced_Start yes
        0002 00:00:10:00 00:00:12:00 sub_0002.png
    ";
    let parsed = parse_subtitle_script(sst, VideoStandard::Ntsc).unwrap();
    assert_eq!(parsed.directory.as_deref(), Some("./subs"));
    assert_eq!(parsed.entries.len(), 2);
    assert_eq!(parsed.entries[0].start_pts_90khz, 90_000);
    assert!(!parsed.entries[0].forced);
    assert!(parsed.entries[1].forced);
    assert_eq!(parsed.entries[1].filename, "sub_0002.png");

    // 3. 8-bit indexed BMP -> SPU RLE packet
    let w = 16u32;
    let h = 8u32;
    let pixel_offset = 54u32;
    let file_size = pixel_offset + w * h;
    let mut bmp = vec![0u8; file_size as usize];
    bmp[0..2].copy_from_slice(b"BM");
    bmp[2..6].copy_from_slice(&file_size.to_le_bytes());
    bmp[10..14].copy_from_slice(&pixel_offset.to_le_bytes());
    bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
    bmp[18..22].copy_from_slice(&w.to_le_bytes());
    bmp[22..26].copy_from_slice(&h.to_le_bytes());
    bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
    bmp[28..30].copy_from_slice(&8u16.to_le_bytes());
    bmp[pixel_offset as usize..].fill(1);

    let cfg = SpuEncodeConfig {
        x_start: 100,
        y_start: 100,
        width: 16,
        height: 8,
        colors: [3, 2, 1, 0],
        contrast: [15, 15, 15, 0],
        forced: true,
        duration_ticks: Some(45_000),
    };
    let spu = encode_image_to_spu(&bmp, &cfg).unwrap();
    assert_eq!(u16::from_be_bytes([spu[0], spu[1]]) as usize, spu.len());
}

#[test]
fn multimode_16x9_letterbox_panscan_menu_compiles_and_validates() {
    use quark_es::menu_modes::{
        MenuDisplayMode, MenuModeLayer, MultiModeMenuSpec, compile_multimode_menu,
        project_rect_16x9_to_letterbox, project_rect_16x9_to_panscan,
    };
    use quark_spec::vm::VmCommand;
    use quark_spec::vob::ButtonInfo;

    let make_btn = |x1, y1, x2, y2| ButtonInfo {
        color_scheme: 1,
        x_start: x1,
        x_end: x2,
        auto_action: false,
        y_start: y1,
        y_end: y2,
        up: 1,
        down: 2,
        left: 1,
        right: 2,
        command: VmCommand::jump_vts_tt(1),
    };

    let b1_16x9 = make_btn(180, 120, 340, 180);
    let b2_16x9 = make_btn(180, 240, 340, 300);

    let (lb1_x1, lb1_y1, lb1_x2, lb1_y2) = project_rect_16x9_to_letterbox(180, 120, 340, 180, 480);
    let (lb2_x1, lb2_y1, lb2_x2, lb2_y2) = project_rect_16x9_to_letterbox(180, 240, 340, 300, 480);
    assert_eq!((lb1_y1, lb1_y2), (150, 195));

    let (ps1_x1, ps1_y1, ps1_x2, ps1_y2) = project_rect_16x9_to_panscan(180, 120, 340, 180);
    let (ps2_x1, ps2_y1, ps2_x2, ps2_y2) = project_rect_16x9_to_panscan(180, 240, 340, 300);
    assert!(ps1_x1 < ps1_x2 && ps1_x2 <= 720);

    let pixels = vec![1u8; 64 * 32];
    let spec = MultiModeMenuSpec {
        layers: vec![
            MenuModeLayer {
                mode: MenuDisplayMode::Widescreen16x9,
                buttons: vec![b1_16x9, b2_16x9],
                overlay_pixels: pixels.clone(),
                width: 64,
                height: 32,
            },
            MenuModeLayer {
                mode: MenuDisplayMode::Letterbox4x3,
                buttons: vec![
                    make_btn(lb1_x1, lb1_y1, lb1_x2, lb1_y2),
                    make_btn(lb2_x1, lb2_y1, lb2_x2, lb2_y2),
                ],
                overlay_pixels: pixels.clone(),
                width: 64,
                height: 32,
            },
            MenuModeLayer {
                mode: MenuDisplayMode::PanScan4x3,
                buttons: vec![
                    make_btn(ps1_x1, ps1_y1, ps1_x2, ps1_y2),
                    make_btn(ps2_x1, ps2_y1, ps2_x2, ps2_y2),
                ],
                overlay_pixels: pixels.clone(),
                width: 64,
                height: 32,
            },
        ],
    };

    let (hli, spu_packets) = compile_multimode_menu(&spec).unwrap();
    assert_eq!(hli.gi.btn_md_groups, 3);
    assert_eq!(hli.gi.btn_group_types, [1, 2, 4]);
    assert_eq!(hli.gi.nr_of_buttons, 2);
    assert_eq!(hli.buttons.len(), 36);
    assert_eq!(hli.buttons[0].y_start, 120);
    assert_eq!(hli.buttons[12].y_start, 150);
    assert_eq!(hli.buttons[24].x_start, ps1_x1);
    assert_eq!(spu_packets.len(), 3);
    for pkt in &spu_packets {
        assert_eq!(u16::from_be_bytes([pkt[0], pkt[1]]) as usize, pkt.len());
    }

    // Reject overlapping buttons
    let bad_overlap = MultiModeMenuSpec {
        layers: vec![MenuModeLayer {
            mode: MenuDisplayMode::Normal4x3,
            buttons: vec![make_btn(100, 100, 200, 160), make_btn(150, 120, 250, 180)],
            overlay_pixels: pixels,
            width: 64,
            height: 32,
        }],
    };
    assert!(compile_multimode_menu(&bad_overlap).is_err());
}

#[test]
fn mpeg2_iframe_decoder_produces_neutral_gray_without_magenta_shift() {
    use quark_es::mpeg2_decode::decode_mpeg2_iframe;

    // Minimal valid MPEG-2 16x16 I-frame with neutral gray (Y=128, Cb=128, Cr=128 -> DC diff = 0, EOB)
    let mut m2v = Vec::new();
    // Sequence Header (16x16, 4:3, 29.97fps, bitrate, vbv=112, constrained=0, load_intra=0, load_non_intra=0)
    m2v.extend_from_slice(&[0x00, 0x00, 0x01, 0xB3]);
    m2v.extend_from_slice(&[0x01, 0x00, 0x10, 0x24, 0xFF, 0xFF, 0xE3, 0x80]);
    // Sequence Extension (MPEG-2)
    m2v.extend_from_slice(&[0x00, 0x00, 0x01, 0xB5, 0x14, 0x8A, 0x00, 0x01, 0x00, 0x00]);
    // Picture Header (I-frame)
    m2v.extend_from_slice(&[0x00, 0x00, 0x01, 0x00, 0x00, 0x0F, 0xFF, 0xF8]);
    // Picture Coding Extension (intra_dc_precision=0, picture_structure=3, frame_pred_frame_dct=1, intra_vlc=0)
    m2v.extend_from_slice(&[0x00, 0x00, 0x01, 0xB5, 0x8F, 0xFF, 0xF3, 0x40, 0x00]);
    // Slice 1: q_scale_code=8 (01000), extra_bit_slice=0, mb_addr_inc=1 (1), mb_type=intra (1),
    // 4x Y blocks: dc_size_lum=0 (`100`) + B.14 EOB (`10`) = `10010` (5 bits each = 20 bits)
    // 2x C blocks: dc_size_chrom=0 (`00`) + B.14 EOB (`10`) = `0010` (4 bits each = 8 bits)
    // Total bits: 01000 0 1 1 10010 10010 10010 10010 0010 0010 = 36 bits -> 5 bytes padded with 0
    // Byte 0: 0100_0011 = 0x43
    // Byte 1: 1001_0100 = 0x94
    // Byte 2: 1010_0101 = 0xA5
    // Byte 3: 0010_0010 = 0x22
    // Byte 4: 0010_0000 = 0x20
    m2v.extend_from_slice(&[
        0x00, 0x00, 0x01, 0x01, 0x43, 0x94, 0xA5, 0x22, 0x20, 0x00, 0x00, 0x00,
    ]);
    m2v.extend_from_slice(&[0x00, 0x00, 0x01, 0xB7]);

    let frame = decode_mpeg2_iframe(&m2v, 0).unwrap();
    assert_eq!((frame.width, frame.height), (16, 16));
    // Neutral Y=128, Cb=128, Cr=128 -> BT.601 RGB ~= (130, 130, 130), zero magenta shift!
    let r = i32::from(frame.rgb[0]);
    let g = i32::from(frame.rgb[1]);
    let b = i32::from(frame.rgb[2]);
    assert!(
        (r - g).abs() <= 2 && (g - b).abs() <= 2,
        "expected neutral gray, got ({r}, {g}, {b})"
    );
    assert!((r - 130).abs() <= 3, "expected ~130 luma, got {r}");
}
