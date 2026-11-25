use std::fs;
use std::path::Path;

use quark_mpeg2::decoder::Mpeg2Decoder;
use quark_mpeg2::y4m::read_y4m;

#[test]
fn decodes_real_ffmpeg_ipb_mpeg2_stream_matching_reference() {
    let m2v_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../templates/assets/video/feature_short_ntsc_16x9.m2v");
    let ref_y4m = std::env::temp_dir().join("quark_ref_ntsc_15.y4m");
    if !m2v_path.exists() || !ref_y4m.exists() {
        return;
    }

    let m2v = fs::read(m2v_path).unwrap();
    let mut dec = Mpeg2Decoder::new();
    let frames = dec.decode_up_to(&m2v, 15).unwrap();
    assert_eq!(frames.len(), 15);

    let (ref_frames, _, _) = read_y4m(&fs::read(ref_y4m).unwrap()).unwrap();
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
