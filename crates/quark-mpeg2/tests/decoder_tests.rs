mod common;
use std::fs;
use std::path::Path;

use quark_mpeg2::decoder::Mpeg2Decoder;
use quark_mpeg2::y4m::read_y4m;

#[test]
fn decodes_real_ffmpeg_ipb_mpeg2_stream_matching_reference() {
    let m2v_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../templates/assets/video/feature_short_ntsc_16x9.m2v");
    let Some(reference) = common::reference_y4m(&m2v_path, Some(15)) else {
        return;
    };

    let m2v = fs::read(m2v_path).unwrap();
    let mut dec = Mpeg2Decoder::new();
    let frames = dec.decode_up_to(&m2v, 15).unwrap();
    assert_eq!(frames.len(), 15);

    let (ref_frames, _, _) = read_y4m(&reference).unwrap();
    assert_eq!(ref_frames.len(), 15);

    let mut min_psnr = 99.0f64;
    for (got, expected) in frames.iter().zip(&ref_frames) {
        let psnr = got.psnr_y(expected);
        min_psnr = min_psnr.min(psnr);
    }
    assert!(
        min_psnr >= 55.0,
        "min PSNR {min_psnr:.2} dB across I/P/B frames too low"
    );
}
#[test]
fn y4m_streams_reject_partial_frames_and_high_bit_depth() {
    assert!(read_y4m(b"YUV4MPEG2 W4 H4 F25:1 C420mpeg2\nFRAME\nshort").is_err());
    assert!(read_y4m(b"YUV4MPEG2 W4 H4 F25:1 C420p10\n").is_err());
}

#[test]
fn pal_sequence_rate_and_aspect_survive_y4m_export() {
    let input = include_bytes!("../../quark-project/media/black_pal.m2v");
    let mut decoder = Mpeg2Decoder::new();
    let frames = decoder.decode_up_to(input, 1).unwrap();
    let (rate, aspect, _) = decoder.display_format();
    assert_eq!(rate, (25, 1));
    assert_eq!(aspect, (64, 45));
    let y4m = quark_mpeg2::y4m::write_y4m_with_format(&frames, rate, aspect, 'p');
    assert!(y4m.starts_with(b"YUV4MPEG2 W720 H576 F25:1 Ip A64:45"));
    // The same aspect code has different semantics in an MPEG-1 sequence.
    decoder
        .decode_all(&[
            0, 0, 1, 0xb3, 0x16, 0x01, 0x20, 0x23, 0xff, 0xff, 0xe3, 0x80,
        ])
        .unwrap();
    assert_eq!(decoder.display_format().1, (2000, 1347));
}
