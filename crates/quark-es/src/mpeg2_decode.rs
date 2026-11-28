//! Spec-accurate pure-Rust ISO/IEC 13818-2 MPEG-2 video decoder facade (I-frames and full I/P/B).
//!
//! Delegates directly to `quark-mpeg2::decoder` so `quark-es` and Studio previews/playback
//! share a single verified codec implementation (`decode_mpeg2_iframe` and `decode_mpeg2_frames`).

use quark_mpeg2::decoder::{Mpeg2Decoder, extract_video_es_if_vob as mpeg2_extract_es};

use crate::{EsError, EsResult};

/// Decoded RGB24 video frame.
#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    /// Row-major `width * height * 3` RGB bytes.
    pub rgb: Vec<u8>,
}

impl DecodedFrame {
    /// Encodes this RGB24 frame into a standard uncompressed 24-bit BMP image.
    pub fn to_bmp_bytes(&self) -> Vec<u8> {
        let w = self.width as usize;
        let h = self.height as usize;
        let row_stride = (w * 3).div_ceil(4) * 4;
        let pixel_bytes = row_stride * h;
        let file_size = 54 + pixel_bytes;

        let mut out = vec![0u8; file_size];
        out[0..2].copy_from_slice(b"BM");
        out[2..6].copy_from_slice(&(file_size as u32).to_le_bytes());
        out[10..14].copy_from_slice(&54u32.to_le_bytes());
        out[14..18].copy_from_slice(&40u32.to_le_bytes());
        out[18..22].copy_from_slice(&self.width.to_le_bytes());
        out[22..26].copy_from_slice(&(self.height.wrapping_neg()).to_le_bytes());
        out[26..28].copy_from_slice(&1u16.to_le_bytes());
        out[28..30].copy_from_slice(&24u16.to_le_bytes());
        out[34..38].copy_from_slice(&(pixel_bytes as u32).to_le_bytes());

        for y in 0..h {
            let dst_row = 54 + y * row_stride;
            let src_row = y * w * 3;
            for x in 0..w {
                out[dst_row + x * 3] = self.rgb[src_row + x * 3 + 2];
                out[dst_row + x * 3 + 1] = self.rgb[src_row + x * 3 + 1];
                out[dst_row + x * 3 + 2] = self.rgb[src_row + x * 3];
            }
        }
        out
    }
}

/// Extracts MPEG-2 video elementary stream bytes from a `.VOB` buffer (stream ID `0xE0`),
/// or returns the input slice directly if it is already an elementary `.m2v` stream.
pub fn extract_video_es_if_vob(data: &[u8]) -> Vec<u8> {
    mpeg2_extract_es(data)
}

/// Decodes the `target_iframe_index`-th (0-based) Intra-Picture (I-frame) from an MPEG-1/2
/// elementary stream (`.m2v`/`.m1v`) or `.VOB` bytes into an RGB24 `DecodedFrame`.
pub fn decode_mpeg2_iframe(data: &[u8], target_iframe_index: usize) -> EsResult<DecodedFrame> {
    let yuv = Mpeg2Decoder::decode_iframe(data, target_iframe_index).map_err(|e| {
        EsError::InvalidStream {
            kind: "MPEG-2",
            message: e.to_string(),
        }
    })?;
    Ok(DecodedFrame {
        width: yuv.width,
        height: yuv.height,
        rgb: yuv.to_rgb24(),
    })
}

/// Decodes all pictures (I, P, and B) from an MPEG-1/2 elementary stream (`.m2v`/`.m1v`)
/// or `.VOB` bytes in exact display order.
pub fn decode_mpeg2_frames(data: &[u8]) -> EsResult<Vec<DecodedFrame>> {
    let frames = Mpeg2Decoder::new()
        .decode_all(data)
        .map_err(|e| EsError::InvalidStream {
            kind: "MPEG-2",
            message: e.to_string(),
        })?;
    Ok(frames
        .into_iter()
        .map(|yuv| DecodedFrame {
            width: yuv.width,
            height: yuv.height,
            rgb: yuv.to_rgb24(),
        })
        .collect())
}
