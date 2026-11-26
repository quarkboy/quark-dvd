//! Pure-Rust ISO/IEC 13818-2 MP@ML MPEG-2 software decoder and broadcast-grade DVD-Video encoder.
//!
//! Zero external crate dependencies, `unsafe_code = "forbid"`.

pub mod bitstream;
pub mod dct;
pub mod decoder;
pub mod encoder;
pub mod filters;
pub mod tables;
pub mod y4m;

use std::fmt;

/// Errors produced by `quark-mpeg2` decoding or encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mpeg2Error {
    InvalidBitstream(String),
    InvalidInput(String),
    Unsupported(String),
    Cancelled,
}

impl fmt::Display for Mpeg2Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidBitstream(m) => write!(f, "MPEG-2 bitstream error: {m}"),
            Self::InvalidInput(m) => write!(f, "MPEG-2 input error: {m}"),
            Self::Unsupported(m) => write!(f, "MPEG-2 unsupported feature: {m}"),
            Self::Cancelled => write!(f, "MPEG-2 encode cancelled"),
        }
    }
}

impl std::error::Error for Mpeg2Error {}

pub type Mpeg2Result<T> = Result<T, Mpeg2Error>;

/// Decoded or source 4:2:0 planar YCbCr frame (ITU-R BT.601 studio range).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Yuv420Frame {
    pub width: u32,
    pub height: u32,
    /// `width * height` luminance samples.
    pub y: Vec<u8>,
    /// `(width / 2) * (height / 2)` Cb samples.
    pub cb: Vec<u8>,
    /// `(width / 2) * (height / 2)` Cr samples.
    pub cr: Vec<u8>,
    /// Picture temporal reference within GOP.
    pub temporal_ref: u16,
    /// `1` = I, `2` = P, `3` = B.
    pub picture_type: u8,
    /// Pulldown / interlacing metadata.
    pub top_field_first: bool,
    pub repeat_first_field: bool,
}

impl Yuv420Frame {
    pub fn new_blank(width: u32, height: u32) -> Self {
        let w = width as usize;
        let h = height as usize;
        Self {
            width,
            height,
            y: vec![16u8; w * h],
            cb: vec![128u8; (w / 2) * (h / 2)],
            cr: vec![128u8; (w / 2) * (h / 2)],
            temporal_ref: 0,
            picture_type: 1,
            top_field_first: true,
            repeat_first_field: false,
        }
    }

    /// Converts an RGB24 buffer (`width * height * 3`) into studio-range BT.601 4:2:0 YCbCr.
    #[allow(clippy::cast_sign_loss, clippy::many_single_char_names)]
    pub fn from_rgb24(width: u32, height: u32, rgb: &[u8]) -> Mpeg2Result<Self> {
        let w = width as usize;
        let h = height as usize;
        if rgb.len() != w * h * 3 || !w.is_multiple_of(2) || !h.is_multiple_of(2) {
            return Err(Mpeg2Error::InvalidInput(format!(
                "invalid RGB24 dimensions {w}x{h} for {} bytes",
                rgb.len()
            )));
        }
        let mut y_plane = vec![16u8; w * h];
        let mut cb_plane = vec![128u8; (w / 2) * (h / 2)];
        let mut cr_plane = vec![128u8; (w / 2) * (h / 2)];

        for py in 0..h {
            for px in 0..w {
                let off = (py * w + px) * 3;
                let r = f64::from(rgb[off]);
                let g = f64::from(rgb[off + 1]);
                let b = f64::from(rgb[off + 2]);
                let yv = (16.0 + 0.257 * r + 0.504 * g + 0.098 * b)
                    .round()
                    .clamp(16.0, 235.0) as u8;
                y_plane[py * w + px] = yv;
            }
        }

        let cw = w / 2;
        for cy in 0..(h / 2) {
            for cx in 0..cw {
                let mut r_sum = 0.0;
                let mut g_sum = 0.0;
                let mut b_sum = 0.0;
                for dy in 0..2 {
                    for dx in 0..2 {
                        let off = ((cy * 2 + dy) * w + (cx * 2 + dx)) * 3;
                        r_sum += f64::from(rgb[off]);
                        g_sum += f64::from(rgb[off + 1]);
                        b_sum += f64::from(rgb[off + 2]);
                    }
                }
                let r = r_sum * 0.25;
                let g = g_sum * 0.25;
                let b = b_sum * 0.25;
                cb_plane[cy * cw + cx] = (128.0 - 0.148 * r - 0.291 * g + 0.439 * b)
                    .round()
                    .clamp(16.0, 240.0) as u8;
                cr_plane[cy * cw + cx] = (128.0 + 0.439 * r - 0.368 * g - 0.071 * b)
                    .round()
                    .clamp(16.0, 240.0) as u8;
            }
        }

        Ok(Self {
            width,
            height,
            y: y_plane,
            cb: cb_plane,
            cr: cr_plane,
            temporal_ref: 0,
            picture_type: 1,
            top_field_first: true,
            repeat_first_field: false,
        })
    }

    /// Converts 4:2:0 BT.601 YCbCr to RGB24 bytes (`width * height * 3`).
    #[allow(clippy::cast_sign_loss, clippy::many_single_char_names)]
    pub fn to_rgb24(&self) -> Vec<u8> {
        let w = self.width as usize;
        let h = self.height as usize;
        let cw = w / 2;
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            let cy = y / 2;
            for x in 0..w {
                let cx = x / 2;
                let yv = f64::from(self.y[y * w + x]) - 16.0;
                let cb = f64::from(self.cb[cy * cw + cx]) - 128.0;
                let cr = f64::from(self.cr[cy * cw + cx]) - 128.0;
                let r = (1.164 * yv + 1.596 * cr).clamp(0.0, 255.0) as u8;
                let g = (1.164 * yv - 0.392 * cb - 0.813 * cr).clamp(0.0, 255.0) as u8;
                let b = (1.164 * yv + 2.017 * cb).clamp(0.0, 255.0) as u8;
                let off = (y * w + x) * 3;
                rgb[off] = r;
                rgb[off + 1] = g;
                rgb[off + 2] = b;
            }
        }
        rgb
    }

    /// Encodes this frame as an uncompressed top-down 24-bit BMP.
    pub fn to_bmp_bytes(&self) -> Vec<u8> {
        let rgb = self.to_rgb24();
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
                out[dst_row + x * 3] = rgb[src_row + x * 3 + 2];
                out[dst_row + x * 3 + 1] = rgb[src_row + x * 3 + 1];
                out[dst_row + x * 3 + 2] = rgb[src_row + x * 3];
            }
        }
        out
    }

    /// Computes luminance PSNR (dB) against another frame of the same dimensions.
    #[allow(clippy::cast_precision_loss)]
    pub fn psnr_y(&self, other: &Self) -> f64 {
        if self.y.len() != other.y.len() || self.y.is_empty() {
            return 0.0;
        }
        let mse: f64 = self
            .y
            .iter()
            .zip(&other.y)
            .map(|(&a, &b)| {
                let d = f64::from(a) - f64::from(b);
                d * d
            })
            .sum::<f64>()
            / (self.y.len() as f64);
        if mse <= 1e-12 {
            99.0
        } else {
            10.0 * (255.0 * 255.0 / mse).log10()
        }
    }
}
