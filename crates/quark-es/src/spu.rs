//! Complete DVD-Video Subpicture Unit (`SPU`) packet builder & compliance validator.

use quark_spec::io::Writer;
use quark_spec::spu::{MAX_SPU_PACKET_BYTES, SpuCommand, encode_rle_scanline, write_dcsq_commands};

use crate::{EsError, EsResult};

/// Configuration for encoding a 4-color bitmap into a DVD-Video Subpicture Unit (`SPU`).
#[derive(Debug, Clone)]
pub struct SpuEncodeConfig {
    pub x_start: u16,
    pub y_start: u16,
    pub width: u16,
    pub height: u16,
    /// 4-entry CLUT color indices `[emp2, emp1, pattern, background]`.
    pub colors: [u8; 4],
    /// 4-entry 4-bit alpha contrast `[emp2, emp1, pattern, background]`.
    pub contrast: [u8; 4],
    /// If `true`, emits `ForceStartDisplay` (`0x00`, required for menu highlight overlays).
    pub forced: bool,
    /// Optional display duration in 90 kHz ticks (if `Some`, appends a second DCSQ with `StopDisplay`).
    pub duration_ticks: Option<u32>,
}

/// Encodes a row-major 2-bit indexed bitmap (`pixels.len() == width * height`) into a complete
/// DVD-Video Subpicture Unit (`SPU`) packet ready for PES packetization.
pub fn encode_spu_packet(pixels: &[u8], cfg: &SpuEncodeConfig) -> EsResult<Vec<u8>> {
    encode_spu_with_color_changes(pixels, cfg, None)
}

pub fn encode_spu_with_color_changes(
    pixels: &[u8],
    cfg: &SpuEncodeConfig,
    changes: Option<quark_spec::spu::ColorChanges>,
) -> EsResult<Vec<u8>> {
    let w = usize::from(cfg.width);
    let h = usize::from(cfg.height);
    if w == 0 || h == 0 || pixels.len() != w * h {
        return Err(EsError::InvalidStream {
            kind: "SPU",
            message: format!(
                "bitmap dimensions {w}x{h} do not match pixel buffer length {}",
                pixels.len()
            ),
        });
    }

    if u32::from(cfg.x_start) + w as u32 > 720
        || u32::from(cfg.y_start) + h as u32 > 576
        || cfg.colors.iter().chain(&cfg.contrast).any(|&n| n > 15)
        || pixels.iter().any(|&n| n > 3)
    {
        return Err(spu_error(
            "invalid DVD raster coordinates, palette, or pixel code",
        ));
    }

    // DVD SPU graphics are interlaced: even lines (0, 2, 4, ...) = top field,
    // odd lines (1, 3, 5, ...) = bottom field.
    let mut top_field_rle = Vec::new();
    let mut bottom_field_rle = Vec::new();
    for y in 0..h {
        let row = &pixels[y * w..(y + 1) * w];
        let encoded = encode_rle_scanline(row)?;
        if y % 2 == 0 {
            top_field_rle.extend_from_slice(&encoded);
        } else {
            bottom_field_rle.extend_from_slice(&encoded);
        }
    }

    if 4 + top_field_rle.len() + bottom_field_rle.len() > MAX_SPU_PACKET_BYTES {
        return Err(spu_error("RLE pixel data exceeds DVD packet limit"));
    }
    let top_field_offset: u16 = 4; // right after 4-byte SPU header (packet_size + dcsqt_offset)
    let bottom_field_offset = top_field_offset
        .checked_add(top_field_rle.len() as u16)
        .ok_or_else(|| EsError::InvalidStream {
            kind: "SPU",
            message: "top field RLE exceeds 64 KiB".to_string(),
        })?;
    let dcsqt_offset = bottom_field_offset
        .checked_add(bottom_field_rle.len() as u16)
        .ok_or_else(|| EsError::InvalidStream {
            kind: "SPU",
            message: "RLE pixel data exceeds 64 KiB".to_string(),
        })?;

    let mut out = Writer::with_capacity(usize::from(dcsqt_offset) + 64);
    out.write_u16(0); // total SPU size (patched at end)
    out.write_u16(dcsqt_offset);
    out.write_bytes(&top_field_rle);
    out.write_bytes(&bottom_field_rle);
    debug_assert_eq!(out.len(), usize::from(dcsqt_offset));

    // First SP_DCSQ (immediate at PTS: delay = 0)
    let first_dcsq_start = out.len() as u16;
    out.write_u16(0); // SP_DCSQ_STM = 0
    let next_dcsq_ptr_pos = out.len();
    out.write_u16(first_dcsq_start); // points to self if last DCSQ, else patched below

    let start_cmd = if cfg.forced {
        SpuCommand::ForceStartDisplay
    } else {
        SpuCommand::StartDisplay
    };
    let cmds = [
        start_cmd,
        SpuCommand::SetColor(cfg.colors),
        SpuCommand::SetContrast(cfg.contrast),
        SpuCommand::SetDisplayArea {
            x_start: cfg.x_start,
            x_end: cfg.x_start + cfg.width - 1,
            y_start: cfg.y_start,
            y_end: cfg.y_start + cfg.height - 1,
        },
        SpuCommand::SetPixelOffsets {
            top_field: top_field_offset,
            bottom_field: bottom_field_offset,
        },
    ];
    write_dcsq_commands(&cmds, &mut out);
    if let Some(changes) = changes {
        write_dcsq_commands(&[SpuCommand::ChangeColorContrast(changes)], &mut out);
    }
    write_dcsq_commands(&[SpuCommand::End], &mut out);

    // Optional second SP_DCSQ to stop display after `duration_ticks`
    if let Some(ticks) = cfg.duration_ticks {
        let second_dcsq_start = out.len() as u16;
        out.patch_u16(next_dcsq_ptr_pos, second_dcsq_start);
        // SP_DCSQ_STM is in units of 1024 / 90000 seconds (~11.377 ms)
        let stm = (ticks / 1024).min(u32::from(u16::MAX)) as u16;
        out.write_u16(stm);
        out.write_u16(second_dcsq_start); // points to self (end of chain)
        write_dcsq_commands(&[SpuCommand::StopDisplay, SpuCommand::End], &mut out);
    }

    // Pad total SPU packet length to even byte count (per spu_notes.txt)
    if !out.len().is_multiple_of(2) {
        out.write_u8(0xFF);
    }

    if out.len() > MAX_SPU_PACKET_BYTES {
        return Err(EsError::InvalidStream {
            kind: "SPU",
            message: format!(
                "encoded SPU packet size {} exceeds DVD-Video limit of {MAX_SPU_PACKET_BYTES} bytes",
                out.len()
            ),
        });
    }

    out.patch_u16(0, out.len() as u16);
    Ok(out.into_vec())
}

/// A single timed Subpicture Unit from a `.sup` subtitle stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupEvent {
    /// Presentation timestamp in 90 kHz DVD clock ticks.
    pub pts_90khz: u64,
    /// Complete raw DVD-Video SPU packet bytes (starts with 2-byte big-endian size).
    pub packet: Vec<u8>,
}

/// Parses a `.sup` subtitle stream (`"SP"` + 8-byte LE 90 kHz PTS + SPU packet).
pub fn parse_sup_stream(data: &[u8]) -> EsResult<Vec<SupEvent>> {
    let mut events = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        if pos + 12 > data.len() {
            return Err(EsError::InvalidStream {
                kind: "SUP",
                message: format!("truncated .sup header at byte offset 0x{pos:X}"),
            });
        }
        if &data[pos..pos + 2] != b"SP" {
            return Err(EsError::InvalidStream {
                kind: "SUP",
                message: format!(
                    "expected `SP` magic at offset 0x{pos:X}, got {:02X?}",
                    &data[pos..pos + 2]
                ),
            });
        }
        let pts_90khz = u64::from_le_bytes([
            data[pos + 2],
            data[pos + 3],
            data[pos + 4],
            data[pos + 5],
            data[pos + 6],
            data[pos + 7],
            data[pos + 8],
            data[pos + 9],
        ]);
        let pkt_start = pos + 10;
        let pkt_len = usize::from(u16::from_be_bytes([data[pkt_start], data[pkt_start + 1]]));
        if !(4..=MAX_SPU_PACKET_BYTES).contains(&pkt_len) {
            return Err(EsError::InvalidStream {
                kind: "SUP",
                message: format!(
                    "invalid SPU packet size {pkt_len} at offset 0x{pkt_start:X} (valid: 4..={MAX_SPU_PACKET_BYTES})"
                ),
            });
        }
        if pkt_start + pkt_len > data.len() {
            return Err(EsError::InvalidStream {
                kind: "SUP",
                message: format!(
                    "truncated SPU packet at offset 0x{pkt_start:X} (needed {pkt_len} bytes)"
                ),
            });
        }
        events.push(SupEvent {
            pts_90khz,
            packet: data[pkt_start..pkt_start + pkt_len].to_vec(),
        });
        pos = pkt_start + pkt_len;
    }
    Ok(events)
}

/// Serializes timed SPU packets into the standard `.sup` format.
pub fn write_sup_stream(events: &[SupEvent]) -> Vec<u8> {
    let mut out = Vec::new();
    for ev in events {
        out.extend_from_slice(b"SP");
        out.extend_from_slice(&ev.pts_90khz.to_le_bytes());
        out.extend_from_slice(&ev.packet);
    }
    out
}

/// Decodes an uncompressed BMP image (1/4/8-bit indexed or 24/32-bit RGB/RGBA) into a row-major
/// 2-bit (`0..=3`) pixel buffer suitable for `encode_spu_packet`.
pub fn decode_bmp_to_2bit(data: &[u8]) -> EsResult<(u16, u16, Vec<u8>)> {
    if data.len() < 54 || &data[0..2] != b"BM" {
        return Err(EsError::InvalidStream {
            kind: "BMP",
            message: "not a valid BMP file".to_string(),
        });
    }
    let pixel_offset = u32::from_le_bytes([data[10], data[11], data[12], data[13]]) as usize;
    let width = i32::from_le_bytes([data[18], data[19], data[20], data[21]]);
    let height_raw = i32::from_le_bytes([data[22], data[23], data[24], data[25]]);
    let bpp = u16::from_le_bytes([data[28], data[29]]);
    let compression = u32::from_le_bytes([data[30], data[31], data[32], data[33]]);
    if compression != 0 || width <= 0 || height_raw == 0 {
        return Err(EsError::InvalidStream {
            kind: "BMP",
            message: format!("unsupported BMP (compression={compression}, {width}x{height_raw})"),
        });
    }
    let w = width.unsigned_abs() as usize;
    let h = height_raw.unsigned_abs() as usize;
    if w > 720 || h > 576 {
        return Err(EsError::InvalidStream {
            kind: "BMP",
            message: format!("BMP dimensions {w}x{h} exceed DVD maximum 720x576"),
        });
    }
    let top_down = height_raw < 0;
    let row_stride = ((w * usize::from(bpp)).div_ceil(8)).div_ceil(4) * 4;
    let needed = row_stride
        .checked_mul(h)
        .and_then(|n| pixel_offset.checked_add(n))
        .ok_or_else(|| EsError::InvalidStream {
            kind: "BMP",
            message: "BMP dimensions overflow buffer size".to_string(),
        })?;
    if needed > data.len() {
        return Err(EsError::InvalidStream {
            kind: "BMP",
            message: "truncated BMP pixel data".to_string(),
        });
    }

    let mut out = vec![0u8; w * h];
    for row_idx in 0..h {
        let dst_y = if top_down { row_idx } else { h - 1 - row_idx };
        let src = &data[pixel_offset + row_idx * row_stride..];
        for x in 0..w {
            let idx = match bpp {
                1 => (src[x / 8] >> (7 - (x % 8))) & 1,
                4 => {
                    let b = src[x / 2];
                    (if x % 2 == 0 { b >> 4 } else { b & 0x0F }) & 0x03
                }
                8 => src[x] & 0x03,
                24 => quantize_rgb_to_2bit(src[x * 3 + 2], src[x * 3 + 1], src[x * 3], 255),
                32 => {
                    quantize_rgb_to_2bit(src[x * 4 + 2], src[x * 4 + 1], src[x * 4], src[x * 4 + 3])
                }
                other => {
                    return Err(EsError::InvalidStream {
                        kind: "BMP",
                        message: format!("unsupported BMP bit depth {other}"),
                    });
                }
            };
            out[dst_y * w + x] = idx;
        }
    }
    Ok((w as u16, h as u16, out))
}

fn quantize_rgb_to_2bit(r: u8, g: u8, b: u8, a: u8) -> u8 {
    if a < 128 {
        return 0;
    }
    let luma = (u16::from(r) * 30 + u16::from(g) * 59 + u16::from(b) * 11) / 100;
    if luma < 40 {
        0 // background
    } else if luma < 128 {
        1 // pattern
    } else if luma < 205 {
        2 // emphasis 1
    } else {
        3 // emphasis 2
    }
}

/// Decodes a PNG image (indexed palette, grayscale, RGB, or RGBA — including DEFLATE-compressed
/// `IDAT` streams) into a row-major 2-bit (`0..=3`) pixel buffer suitable for `encode_spu_packet`.
pub fn decode_png_to_2bit(data: &[u8]) -> EsResult<(u16, u16, Vec<u8>)> {
    if data.len() < 33 || !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(EsError::InvalidStream {
            kind: "PNG",
            message: "not a valid PNG file".to_string(),
        });
    }
    let mut pos = 8usize;
    let mut width = 0usize;
    let mut height = 0usize;
    let mut transparency = &[][..];
    let mut bit_depth = 0u8;
    let mut color_type = 0u8;
    let mut idat = Vec::new();

    while pos + 12 <= data.len() {
        let len =
            u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as usize;
        let kind = &data[pos + 4..pos + 8];
        let body_start = pos + 8;
        let body_end = body_start.saturating_add(len);
        if body_end.saturating_add(4) > data.len() {
            break;
        }
        let body = &data[body_start..body_end];
        if kind == b"IHDR" && body.len() >= 13 {
            width = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) as usize;
            height = u32::from_be_bytes([body[4], body[5], body[6], body[7]]) as usize;
            bit_depth = body[8];
            color_type = body[9];
            if body[10..13] != [0, 0, 0]
                || !matches!(
                    (color_type, bit_depth),
                    (3, 1 | 2 | 4 | 8) | (0 | 2 | 4 | 6, 8)
                )
            {
                return Err(EsError::InvalidStream {
                    kind: "PNG",
                    message: "unsupported PNG encoding, bit depth or interlacing".into(),
                });
            }
        } else if kind == b"tRNS" {
            transparency = body;
        } else if kind == b"IDAT" {
            idat.extend_from_slice(body);
        } else if kind == b"IEND" {
            break;
        }
        pos = body_end + 4;
    }

    if width == 0 || height == 0 || width > 720 || height > 576 || idat.len() < 2 {
        return Err(EsError::InvalidStream {
            kind: "PNG",
            message: format!("invalid PNG dimensions {width}x{height} or missing IDAT data"),
        });
    }
    // Strip 2-byte zlib header and inflate RFC 1951 DEFLATE stream
    let raw = inflate_deflate(&idat[2..])?;
    let channels: usize = match color_type {
        0 | 3 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        other => {
            return Err(EsError::InvalidStream {
                kind: "PNG",
                message: format!("unsupported PNG color_type {other}"),
            });
        }
    };
    let bits_per_pixel = usize::from(bit_depth) * channels;
    let row_bytes = (width * bits_per_pixel).div_ceil(8);
    let bpp_bytes = bits_per_pixel.div_ceil(8).max(1);

    let mut prev_row = vec![0u8; row_bytes];
    let mut cur_row = vec![0u8; row_bytes];
    let mut out = vec![0u8; width * height];
    let mut rpos = 0usize;

    for y in 0..height {
        if rpos + 1 + row_bytes > raw.len() {
            return Err(EsError::InvalidStream {
                kind: "PNG",
                message: "truncated decompressed PNG scanline".to_string(),
            });
        }
        let filter = raw[rpos];
        if filter > 4 {
            return Err(EsError::InvalidStream {
                kind: "PNG",
                message: format!("unknown scanline filter {filter}"),
            });
        }
        rpos += 1;
        cur_row.copy_from_slice(&raw[rpos..rpos + row_bytes]);
        rpos += row_bytes;

        for i in 0..row_bytes {
            let a = if i >= bpp_bytes {
                cur_row[i - bpp_bytes]
            } else {
                0
            };
            let b = prev_row[i];
            let c = if i >= bpp_bytes {
                prev_row[i - bpp_bytes]
            } else {
                0
            };
            let recon = match filter {
                1 => cur_row[i].wrapping_add(a),
                2 => cur_row[i].wrapping_add(b),
                3 => cur_row[i].wrapping_add(u8::midpoint(a, b)),
                4 => cur_row[i].wrapping_add(paeth_predictor(a, b, c)),
                _ => cur_row[i],
            };
            cur_row[i] = recon;
        }

        for x in 0..width {
            let mut idx = match (color_type, bit_depth) {
                (3, 8) => cur_row[x],
                (3, 4) => {
                    let byte = cur_row[x / 2];
                    if x % 2 == 0 { byte >> 4 } else { byte & 0x0F }
                }
                (3, 2) => (cur_row[x / 4] >> (6 - (x % 4) * 2)) & 0x03,
                (3, 1) => (cur_row[x / 8] >> (7 - (x % 8))) & 1,
                (0, 8) => cur_row[x] >> 6,
                (2, 8) => quantize_rgb_to_2bit(
                    cur_row[x * 3],
                    cur_row[x * 3 + 1],
                    cur_row[x * 3 + 2],
                    255,
                ),
                (6, 8) => quantize_rgb_to_2bit(
                    cur_row[x * 4],
                    cur_row[x * 4 + 1],
                    cur_row[x * 4 + 2],
                    cur_row[x * 4 + 3],
                ),
                (4, 8) => {
                    let g = cur_row[2 * x];
                    quantize_rgb_to_2bit(g, g, g, cur_row[2 * x + 1])
                }
                _ => {
                    return Err(EsError::InvalidStream {
                        kind: "PNG",
                        message: "unsupported pixel format".into(),
                    });
                }
            };
            if color_type == 3 {
                idx = if transparency
                    .get(usize::from(idx))
                    .is_some_and(|&alpha| alpha < 128)
                {
                    0
                } else {
                    idx & 3
                };
            } else if (color_type == 0 && transparency == [0, cur_row[x]])
                || (color_type == 2
                    && transparency
                        == [
                            0,
                            cur_row[x * 3],
                            0,
                            cur_row[x * 3 + 1],
                            0,
                            cur_row[x * 3 + 2],
                        ])
            {
                idx = 0;
            }
            out[y * width + x] = idx;
        }
        prev_row.copy_from_slice(&cur_row);
    }

    Ok((width as u16, height as u16, out))
}

fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let ia = i32::from(a);
    let ib = i32::from(b);
    let ic = i32::from(c);
    let p = ia + ib - ic;
    let pa = (p - ia).abs();
    let pb = (p - ib).abs();
    let pc = (p - ic).abs();
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Auto-detects a PNG or BMP image and encodes it directly into a DVD-Video `SPU` RLE packet.
pub fn encode_image_to_spu(image_bytes: &[u8], base_cfg: &SpuEncodeConfig) -> EsResult<Vec<u8>> {
    let (w, h, pixels) = if image_bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        decode_png_to_2bit(image_bytes)?
    } else if image_bytes.starts_with(b"BM") {
        decode_bmp_to_2bit(image_bytes)?
    } else {
        return Err(EsError::InvalidStream {
            kind: "SPU-IMG",
            message: "unsupported image format (expected PNG or BMP)".to_string(),
        });
    };
    let mut cfg = base_cfg.clone();
    cfg.width = w;
    cfg.height = h;
    encode_spu_packet(&pixels, &cfg)
}

// --- Compact pure-Rust RFC 1951 DEFLATE decompressor (stored, fixed, and dynamic Huffman) ---

struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    fn read_bits(&mut self, n: usize) -> EsResult<u32> {
        let mut val = 0u32;
        for i in 0..n {
            let byte_idx = self.bit_pos / 8;
            let bit_idx = self.bit_pos % 8;
            let byte = *self
                .data
                .get(byte_idx)
                .ok_or_else(|| EsError::InvalidStream {
                    kind: "DEFLATE",
                    message: "unexpected EOF in DEFLATE stream".to_string(),
                })?;
            val |= u32::from((byte >> bit_idx) & 1) << i;
            self.bit_pos += 1;
        }
        Ok(val)
    }

    fn align_byte(&mut self) {
        let rem = self.bit_pos % 8;
        if rem != 0 {
            self.bit_pos += 8 - rem;
        }
    }
}

struct HuffTable {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffTable {
    fn from_lengths(lengths: &[u8]) -> Self {
        let mut counts = [0u16; 16];
        for &l in lengths {
            if l > 0 && usize::from(l) < 16 {
                counts[usize::from(l)] += 1;
            }
        }
        let mut offsets = [0usize; 16];
        let mut total = 0usize;
        for bits in 1..16 {
            offsets[bits] = total;
            total += usize::from(counts[bits]);
        }
        let mut symbols = vec![0u16; total];
        for (sym, &l) in lengths.iter().enumerate() {
            if l > 0 && usize::from(l) < 16 {
                symbols[offsets[usize::from(l)]] = sym as u16;
                offsets[usize::from(l)] += 1;
            }
        }
        Self { counts, symbols }
    }

    fn decode(&self, br: &mut BitReader<'_>) -> EsResult<u16> {
        let mut code = 0u32;
        let mut first = 0u32;
        let mut index = 0usize;
        for len in 1..16 {
            code |= br.read_bits(1)?;
            let count = u32::from(self.counts[len]);
            if code < first + count {
                return Ok(self.symbols[index + (code - first) as usize]);
            }
            index += count as usize;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(EsError::InvalidStream {
            kind: "DEFLATE",
            message: "invalid Huffman code".to_string(),
        })
    }
}

fn inflate_deflate(data: &[u8]) -> EsResult<Vec<u8>> {
    const LEN_BASE: [usize; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [usize; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [usize; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [usize; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    const CL_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];

    let mut br = BitReader::new(data);
    let mut out = Vec::new();

    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)?;
        if btype == 0 {
            br.align_byte();
            let len = br.read_bits(16)? as usize;
            let _nlen = br.read_bits(16)?;
            let start = br.bit_pos / 8;
            if start + len > data.len() {
                return Err(EsError::InvalidStream {
                    kind: "DEFLATE",
                    message: "truncated stored block".to_string(),
                });
            }
            out.extend_from_slice(&data[start..start + len]);
            br.bit_pos += len * 8;
        } else if btype == 1 || btype == 2 {
            let (lit_tbl, dist_tbl) = if btype == 1 {
                let mut lit_lens = vec![0u8; 288];
                lit_lens[0..144].fill(8);
                lit_lens[144..256].fill(9);
                lit_lens[256..280].fill(7);
                lit_lens[280..288].fill(8);
                let dist_lens = vec![5u8; 32];
                (
                    HuffTable::from_lengths(&lit_lens),
                    HuffTable::from_lengths(&dist_lens),
                )
            } else {
                let hlit = br.read_bits(5)? as usize + 257;
                let hdist = br.read_bits(5)? as usize + 1;
                let hclen = br.read_bits(4)? as usize + 4;
                let mut cl_lens = [0u8; 19];
                for i in 0..hclen {
                    cl_lens[CL_ORDER[i]] = br.read_bits(3)? as u8;
                }
                let cl_tbl = HuffTable::from_lengths(&cl_lens);
                let mut lengths = Vec::with_capacity(hlit + hdist);
                while lengths.len() < hlit + hdist {
                    let sym = cl_tbl.decode(&mut br)?;
                    match sym {
                        0..=15 => lengths.push(sym as u8),
                        16 => {
                            let rep = br.read_bits(2)? as usize + 3;
                            let prev = lengths.last().copied().unwrap_or(0);
                            lengths.resize(lengths.len() + rep, prev);
                        }
                        17 => {
                            let rep = br.read_bits(3)? as usize + 3;
                            lengths.resize(lengths.len() + rep, 0);
                        }
                        18 => {
                            let rep = br.read_bits(7)? as usize + 11;
                            lengths.resize(lengths.len() + rep, 0);
                        }
                        _ => break,
                    }
                }
                (
                    HuffTable::from_lengths(&lengths[..hlit]),
                    HuffTable::from_lengths(&lengths[hlit..hlit + hdist]),
                )
            };

            loop {
                let sym = lit_tbl.decode(&mut br)?;
                match sym.cmp(&256) {
                    std::cmp::Ordering::Less => out.push(sym as u8),
                    std::cmp::Ordering::Equal => break,
                    std::cmp::Ordering::Greater => {
                        let li = usize::from(sym - 257);
                        if li >= LEN_BASE.len() {
                            return Err(EsError::InvalidStream {
                                kind: "DEFLATE",
                                message: format!("invalid length symbol {sym}"),
                            });
                        }
                        let length = LEN_BASE[li] + br.read_bits(LEN_EXTRA[li])? as usize;
                        let di = usize::from(dist_tbl.decode(&mut br)?);
                        if di >= DIST_BASE.len() {
                            return Err(EsError::InvalidStream {
                                kind: "DEFLATE",
                                message: format!("invalid distance code {di}"),
                            });
                        }
                        let dist = DIST_BASE[di] + br.read_bits(DIST_EXTRA[di])? as usize;
                        if dist == 0 || dist > out.len() {
                            return Err(EsError::InvalidStream {
                                kind: "DEFLATE",
                                message: "invalid back-reference distance".to_string(),
                            });
                        }
                        if out.len().saturating_add(length) > 16 * 1024 * 1024 {
                            return Err(EsError::InvalidStream {
                                kind: "DEFLATE",
                                message: "decompressed PNG exceeds 16 MiB safety limit".to_string(),
                            });
                        }
                        for _ in 0..length {
                            let b = out[out.len() - dist];
                            out.push(b);
                        }
                    }
                }
            }
        } else {
            return Err(EsError::InvalidStream {
                kind: "DEFLATE",
                message: "invalid DEFLATE block type 3".to_string(),
            });
        }
        if bfinal != 0 {
            break;
        }
    }
    Ok(out)
}

/// Decoded DVD-Video Subpicture Unit (`SPU`) ready for live CLUT preview rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedSpu {
    pub x_start: u16,
    pub y_start: u16,
    pub width: u16,
    pub height: u16,
    /// `[emp2, emp1, pattern, background]` CLUT indices (`0..=15`).
    pub colors: [u8; 4],
    /// `[emp2, emp1, pattern, background]` 4-bit alpha contrast (`0..=15`).
    pub contrast: [u8; 4],
    pub forced: bool,
    pub changes: Option<quark_spec::spu::ColorChanges>,
    /// Row-major `width * height` 2-bit pixel values (`0 = bg, 1 = pattern, 2 = emp1, 3 = emp2`).
    pub pixels: Vec<u8>,
}

fn spu_error(message: impl Into<String>) -> EsError {
    EsError::InvalidStream {
        kind: "SPU",
        message: message.into(),
    }
}

/// First display-control snapshot, used by the asset inspector even for delayed cues.
pub fn decode_spu_packet(packet: &[u8]) -> EsResult<DecodedSpu> {
    decode_snapshot(packet, None)?.ok_or_else(|| spu_error("empty SPU snapshot"))
}

/// Evaluate the DVD display-control chain at a 90 kHz tick offset from the packet PTS.
/// Decodes an SPU packet at `elapsed` 90 kHz ticks after the packet's PTS,
/// returning `Ok(None)` if the subpicture is hidden at that time.
pub fn decode_spu_at(packet: &[u8], elapsed: u64) -> EsResult<Option<DecodedSpu>> {
    decode_snapshot(packet, Some(elapsed))
}

/// Returns `(start_delay_ticks, stop_delay_ticks)` relative to an SPU packet's PTS
/// by walking its DCSQ command chain (`STA_DSP` / `FSTA_DSP` and `STP_DSP`).
#[must_use]
pub fn spu_display_window_ticks(packet: &[u8]) -> (u64, Option<u64>) {
    let word = |i: usize| u16::from_be_bytes([packet[i], packet[i + 1]]);
    if packet.len() < 8 || usize::from(word(0)) != packet.len() {
        return (0, None);
    }
    let mut pos = usize::from(word(2));
    let mut visited = std::collections::BTreeSet::new();
    let mut start_delay: Option<u64> = None;
    let mut stop_delay: Option<u64> = None;

    while pos >= 4 && pos + 4 < packet.len() && visited.insert(pos) {
        let date = u64::from(word(pos)) * 1024;
        let next = usize::from(word(pos + 2));
        let end = if next > pos && next <= packet.len() {
            next
        } else {
            packet.len()
        };
        if end > pos + 4 {
            let mut r = quark_spec::io::Reader::new(&packet[pos + 4..end]);
            if let Ok(cmds) = quark_spec::spu::parse_dcsq_commands(&mut r) {
                for cmd in cmds {
                    match cmd {
                        SpuCommand::ForceStartDisplay | SpuCommand::StartDisplay => {
                            start_delay.get_or_insert(date);
                        }
                        SpuCommand::StopDisplay => {
                            stop_delay.get_or_insert(date);
                        }
                        _ => {}
                    }
                }
            }
        }
        if next == pos || next < 4 || next + 4 >= packet.len() {
            break;
        }
        pos = next;
    }

    (start_delay.unwrap_or(0), stop_delay)
}

fn decode_snapshot(packet: &[u8], elapsed: Option<u64>) -> EsResult<Option<DecodedSpu>> {
    let word = |i: usize| u16::from_be_bytes([packet[i], packet[i + 1]]);
    if packet.len() < 8 || usize::from(word(0)) != packet.len() {
        return Err(spu_error("invalid SPU packet length"));
    }
    let table = usize::from(word(2));
    let mut pos = table;
    let mut image = DecodedSpu {
        x_start: 0,
        y_start: 0,
        width: 0,
        height: 0,
        colors: [3, 2, 1, 0],
        contrast: [15, 15, 15, 0],
        forced: false,
        pixels: Vec::new(),
        changes: None,
    };
    let mut visible = false;
    let mut offsets = [0usize; 2];
    let mut last_date = 0;
    let mut controls = Vec::new();
    let mut visited = std::collections::BTreeSet::new();
    loop {
        if pos < 4 || pos + 4 >= packet.len() {
            return Err(spu_error("invalid DCSQ address"));
        }
        if !visited.insert(pos) {
            return Err(spu_error("cyclic DCSQ chain"));
        }
        let date = u64::from(word(pos)) * 1024;
        if date < last_date {
            return Err(spu_error("DCSQ dates go backwards"));
        }
        if elapsed.is_some_and(|t| date > t) {
            break;
        }
        last_date = date;
        let next = usize::from(word(pos + 2));
        if next < 4 || next + 4 >= packet.len() {
            return Err(spu_error("invalid DCSQ next pointer"));
        }
        let end = if next > pos { next } else { packet.len() };
        if end <= pos + 4 {
            return Err(spu_error("overlapping DCSQ headers"));
        }
        let mut r = quark_spec::io::Reader::new(&packet[pos + 4..end]);
        for cmd in
            quark_spec::spu::parse_dcsq_commands(&mut r).map_err(|e| spu_error(e.to_string()))?
        {
            match cmd {
                SpuCommand::ForceStartDisplay | SpuCommand::StartDisplay => {
                    image.forced = cmd == SpuCommand::ForceStartDisplay;
                    visible = true;
                }
                SpuCommand::StopDisplay => visible = false,
                SpuCommand::SetColor(c) => image.colors = c,
                SpuCommand::SetContrast(c) => image.contrast = c,
                SpuCommand::SetDisplayArea {
                    x_start,
                    x_end,
                    y_start,
                    y_end,
                } => {
                    if x_start > x_end || y_start > y_end || x_end >= 720 || y_end >= 576 {
                        return Err(spu_error("invalid SPU display area"));
                    }
                    image.x_start = x_start;
                    image.y_start = y_start;
                    image.width = x_end - x_start + 1;
                    image.height = y_end - y_start + 1;
                }
                SpuCommand::SetPixelOffsets {
                    top_field,
                    bottom_field,
                } => {
                    offsets = [usize::from(top_field), usize::from(bottom_field)];
                }
                SpuCommand::ChangeColorContrast(data) => {
                    image.changes = Some(data);
                }
                SpuCommand::End => {}
            }
        }
        controls.push(pos..pos + 4 + r.pos());
        if elapsed.is_none() || next == pos {
            break;
        }
        pos = next;
    }
    if elapsed.is_some() && !visible {
        return Ok(None);
    }
    if image.width == 0 || image.height == 0 {
        return Err(spu_error("missing SPU display area"));
    }
    // Pixel fields may follow the command table, or appear in reverse order.
    let mut ends = [packet.len(); 2];
    for (i, &start) in offsets.iter().enumerate() {
        if i == 1 && image.height == 1 {
            continue;
        }
        if controls.iter().any(|range| range.contains(&start)) {
            return Err(spu_error("SPU bitmap overlaps display commands"));
        }
        ends[i] = visited
            .iter()
            .copied()
            .chain(offsets)
            .filter(|&p| p > start)
            .min()
            .unwrap_or(packet.len());
    }
    for row in 0..usize::from(image.height) {
        let field = row % 2;
        let start = offsets[field];
        if start < 4 || start >= ends[field] {
            return Err(spu_error("truncated SPU bitmap field"));
        }
        let (line, used) = quark_spec::spu::decode_rle_scanline(
            &packet[start..ends[field]],
            usize::from(image.width),
        )
        .map_err(|e| spu_error(e.to_string()))?;
        image.pixels.extend(line);
        offsets[field] += used;
    }
    Ok(Some(image))
}

#[derive(Clone, Copy, Debug)]
pub struct ButtonHighlight {
    pub x1: u16,
    pub y1: u16,
    pub x2: u16,
    pub y2: u16,
    pub mapping: u32,
}

impl DecodedSpu {
    /// Each byte contains a four-bit PGC palette index followed by four-bit opacity.
    pub fn mapped_pixels(&self, highlight: Option<ButtonHighlight>) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len());
        for (y, row) in self
            .pixels
            .chunks_exact(usize::from(self.width))
            .enumerate()
        {
            let y = self.y_start + y as u16;
            let region = self
                .changes
                .as_ref()
                .map_or(&[][..], |c| c.regions())
                .iter()
                .rev()
                .find(|r| r.top <= y && y <= r.bottom);
            for (x, &px) in row.iter().enumerate() {
                let x = self.x_start + x as u16;
                let mapping = highlight
                    .filter(|b| b.x1 <= x && x <= b.x2 && b.y1 <= y && y <= b.y2)
                    .map(|b| b.mapping)
                    .or_else(|| {
                        region.and_then(|r| {
                            r.columns
                                .iter()
                                .rev()
                                .find(|(start, _)| *start <= x)
                                .map(|c| c.1)
                        })
                    });
                let slot = 3 - usize::from(px);
                out.push(if let Some(word) = mapping {
                    let shift = 4 * u32::from(px);
                    (((word >> (16 + shift)) & 15) << 4 | ((word >> shift) & 15)) as u8
                } else {
                    self.colors[slot] << 4 | self.contrast[slot]
                });
            }
        }
        out
    }

    pub fn to_rgba_png_bytes(&self, clut: &[u32; 16]) -> Vec<u8> {
        self.highlight_png(clut, None)
    }

    /// BT.601 limited-range conversion from on-disc Y, Cr, Cb palette words.
    pub fn highlight_png(&self, clut: &[u32; 16], highlight: Option<ButtonHighlight>) -> Vec<u8> {
        let rgb = clut.map(|word| {
            let y = ((word >> 16) & 255).cast_signed() - 16;
            let cr = ((word >> 8) & 255).cast_signed() - 128;
            let cb = (word & 255).cast_signed() - 128;
            let channel =
                |v: i32| u8::try_from(((298 * y + v + 128) >> 8).clamp(0, 255)).unwrap_or(0);
            [
                channel(409 * cr),
                channel(-100 * cb - 208 * cr),
                channel(516 * cb),
            ]
        });
        let mut raw = Vec::new();
        for row in self
            .mapped_pixels(highlight)
            .chunks_exact(usize::from(self.width))
        {
            raw.push(0);
            for &mapped in row {
                raw.extend_from_slice(&rgb[usize::from(mapped >> 4)]);
                raw.push((mapped & 15) * 17);
            }
        }

        let zlib = stored_zlib(&raw);
        let mut png = Vec::with_capacity(zlib.len() + 64);
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&u32::from(self.width).to_be_bytes());
        ihdr.extend_from_slice(&u32::from(self.height).to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
        write_png_chunk(&mut png, *b"IHDR", &ihdr);
        write_png_chunk(&mut png, *b"IDAT", &zlib);
        write_png_chunk(&mut png, *b"IEND", &[]);
        png
    }
}

fn stored_zlib(raw: &[u8]) -> Vec<u8> {
    // Wrap raw scanlines in valid RFC 1950 zlib stream using uncompressed DEFLATE blocks
    let mut zlib = Vec::with_capacity(raw.len() + 64);
    zlib.push(0x78); // CMF: DEFLATE, 32K window
    zlib.push(0x01); // FLG: no dict, check bits valid (0x7801 % 31 == 0)
    let mut offset = 0usize;
    while offset < raw.len() {
        let chunk_len = (raw.len() - offset).min(65_535);
        let is_final = u8::from(offset + chunk_len >= raw.len());
        zlib.push(is_final); // BFINAL | BTYPE=00 (stored)
        let len16 = chunk_len as u16;
        zlib.extend_from_slice(&len16.to_le_bytes());
        zlib.extend_from_slice(&(!len16).to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + chunk_len]);
        offset += chunk_len;
    }
    // Adler-32 checksum
    let mut s1: u32 = 1;
    let mut s2: u32 = 0;
    for &b in raw {
        s1 = (s1 + u32::from(b)) % 65_521;
        s2 = (s2 + s1) % 65_521;
    }
    zlib.extend_from_slice(&((s2 << 16) | s1).to_be_bytes());

    zlib
}

fn write_png_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in kind.iter().chain(data.iter()) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if (crc & 1) != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

#[cfg(test)]
mod png_tests {
    use super::*;

    fn two_pixels(color_type: u8, interlace: u8, samples: &[u8]) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        write_png_chunk(
            &mut png,
            *b"IHDR",
            &[0, 0, 0, 2, 0, 0, 0, 1, 8, color_type, 0, 0, interlace],
        );
        if color_type == 3 {
            write_png_chunk(&mut png, *b"PLTE", &[0, 0, 0, 255, 255, 255, 128, 128, 128]);
            write_png_chunk(&mut png, *b"tRNS", &[255, 0, 255]);
        }
        write_png_chunk(&mut png, *b"IDAT", &stored_zlib(samples));
        write_png_chunk(&mut png, *b"IEND", &[]);
        png
    }

    #[test]
    fn subtitle_png_honors_alpha_and_rejects_unsupported_encodings() {
        let gray = two_pixels(4, 0, &[0, 255, 0, 190, 255]);
        let rgba = two_pixels(6, 0, &[0, 255, 255, 255, 0, 190, 190, 190, 255]);
        assert_eq!(
            decode_png_to_2bit(&gray).unwrap(),
            decode_png_to_2bit(&rgba).unwrap()
        );
        assert_eq!(
            decode_png_to_2bit(&two_pixels(3, 0, &[0, 1, 2])).unwrap().2,
            [0, 2]
        );
        assert!(decode_png_to_2bit(&two_pixels(4, 1, &[0, 255, 0, 190, 255])).is_err());
        assert!(decode_png_to_2bit(&two_pixels(4, 0, &[5, 255, 0, 190, 255])).is_err());
    }
}
