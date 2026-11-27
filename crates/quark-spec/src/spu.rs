//! Subpicture Unit (`SPU`) 4-color RLE encoder/decoder and Display Control Sequence Table (`SP_DCSQT`).

use crate::io::{Reader, Writer};
use crate::{SpecError, SpecResult};

/// Maximum size of a single DVD-Video SPU packet in bytes (53,220 bytes).
pub const MAX_SPU_PACKET_BYTES: usize = 53_220;

/// Maximum bits allowed per RLE-encoded scanline (1,440 bits = 180 bytes).
pub const MAX_SPU_SCANLINE_BITS: usize = 1_440;

/// Display Control Command inside `SP_DCSQT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpuCommand {
    /// `0x00`: Force display (used for menu highlights & forced subtitles).
    ForceStartDisplay,
    /// `0x01`: Start display.
    StartDisplay,
    /// `0x02`: Stop display.
    StopDisplay,
    /// `0x03`: Set 4-color palette indices `[emp2, emp1, pattern, background]`.
    SetColor([u8; 4]),
    /// `0x04`: Set 4-bit alpha contrast `[emp2, emp1, pattern, background]`.
    SetContrast([u8; 4]),
    /// `0x05`: Set display area `(x_start, x_end, y_start, y_end)`.
    SetDisplayArea {
        x_start: u16,
        x_end: u16,
        y_start: u16,
        y_end: u16,
    },
    /// `0x06`: Set byte offsets of top-field and bottom-field RLE pixel data.
    SetPixelOffsets { top_field: u16, bottom_field: u16 },
    /// Validated CHG_COLCON line and column table (including its end marker).
    ChangeColorContrast(ColorChanges),
    /// `0xFF`: End of display control sequence.
    End,
}

/// Encodes a single scanline of 2-bit pixel indices (`0..=3`) using DVD-Video nibble RLE.
pub fn encode_rle_scanline(pixels: &[u8]) -> SpecResult<Vec<u8>> {
    let mut nibbles: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < pixels.len() {
        let color = pixels[i] & 0x03;
        let mut run = 1usize;
        while i + run < pixels.len() && (pixels[i + run] & 0x03) == color && run < 255 {
            run += 1;
        }
        // If run reaches end of line and is >= 4, emit end-of-line code (0x0000 | color)
        if i + run == pixels.len() && run >= 4 {
            nibbles.push(0);
            nibbles.push(0);
            nibbles.push(0);
            nibbles.push(color);
        } else if run <= 3 {
            nibbles.push(((run as u8) << 2) | color);
        } else if run <= 15 {
            nibbles.push((run >> 2) as u8);
            nibbles.push((((run & 0x03) as u8) << 2) | color);
        } else if run <= 63 {
            nibbles.push(0);
            nibbles.push((run >> 2) as u8);
            nibbles.push((((run & 0x03) as u8) << 2) | color);
        } else {
            nibbles.push(0);
            nibbles.push((run >> 6) as u8);
            nibbles.push(((run >> 2) & 0x0F) as u8);
            nibbles.push((((run & 0x03) as u8) << 2) | color);
        }
        i += run;
    }

    // Pad to byte boundary
    if !nibbles.len().is_multiple_of(2) {
        nibbles.push(0);
    }
    if nibbles.len() * 4 > MAX_SPU_SCANLINE_BITS {
        return Err(SpecError::InvalidField {
            context: "spu::encode_rle_scanline",
            message: format!(
                "RLE scanline uses {} bits (max {MAX_SPU_SCANLINE_BITS})",
                nibbles.len() * 4
            ),
        });
    }
    let mut bytes = Vec::with_capacity(nibbles.len() / 2);
    for pair in nibbles.as_chunks::<2>().0 {
        bytes.push((pair[0] << 4) | (pair[1] & 0x0F));
    }
    Ok(bytes)
}

/// Decodes a single DVD-Video nibble-RLE scanline into `width` 2-bit pixel values.
pub fn decode_rle_scanline(data: &[u8], width: usize) -> SpecResult<(Vec<u8>, usize)> {
    let mut out = Vec::with_capacity(width);
    let mut nibble_idx = 0usize;
    let total_nibbles = data.len() * 2;

    let read_nibble = |idx: &mut usize| -> SpecResult<u8> {
        if *idx >= total_nibbles {
            return Err(SpecError::UnexpectedEof {
                context: "spu::decode_rle_scanline",
                offset: *idx / 2,
                needed: 1,
                available: 0,
            });
        }
        let byte = data[*idx / 2];
        let val = if (*idx).is_multiple_of(2) {
            (byte >> 4) & 0x0F
        } else {
            byte & 0x0F
        };
        *idx += 1;
        Ok(val)
    };

    while out.len() < width {
        let n0 = read_nibble(&mut nibble_idx)?;
        let (run, color) = if n0 >= 4 {
            (usize::from(n0 >> 2), n0 & 0x03)
        } else if n0 >= 1 {
            let n1 = read_nibble(&mut nibble_idx)?;
            let code = (usize::from(n0) << 4) | usize::from(n1);
            (code >> 2, (code & 0x03) as u8)
        } else {
            let n1 = read_nibble(&mut nibble_idx)?;
            if n1 >= 4 {
                let n2 = read_nibble(&mut nibble_idx)?;
                let code = (usize::from(n1) << 4) | usize::from(n2);
                (code >> 2, (code & 0x03) as u8)
            } else {
                let n2 = read_nibble(&mut nibble_idx)?;
                let n3 = read_nibble(&mut nibble_idx)?;
                let code = (usize::from(n1) << 8) | (usize::from(n2) << 4) | usize::from(n3);
                let run = code >> 2;
                let color = (code & 0x03) as u8;
                if run == 0 {
                    // End-of-line fill
                    (width - out.len(), color)
                } else {
                    (run, color)
                }
            }
        };
        for _ in 0..run.min(width - out.len()) {
            out.push(color);
        }
    }

    // Byte-align at end of scanline
    if !nibble_idx.is_multiple_of(2) {
        nibble_idx += 1;
    }
    Ok((out, nibble_idx / 2))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorRegion {
    pub top: u16,
    pub bottom: u16,
    pub columns: Vec<(u16, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorChanges {
    data: Vec<u8>,
    regions: Vec<ColorRegion>,
}
impl ColorChanges {
    pub fn bytes(&self) -> &[u8] {
        &self.data
    }
    pub fn regions(&self) -> &[ColorRegion] {
        &self.regions
    }
}
pub fn parse_color_regions(data: &[u8]) -> SpecResult<ColorChanges> {
    if data.len() > usize::from(u16::MAX) - 2 {
        return Err(SpecError::InvalidField {
            context: "CHG_COLCON",
            message: "table too large".into(),
        });
    }
    let mut r = Reader::new(data);
    let mut regions = Vec::new();
    loop {
        let line = r.read_u32("LN_CTLI")?;
        if line == 0x0fff_ffff {
            if r.remaining() != 0 {
                return Err(SpecError::InvalidField {
                    context: "CHG_COLCON",
                    message: "bytes after end marker".into(),
                });
            }
            return Ok(ColorChanges {
                data: data.to_vec(),
                regions,
            });
        }
        let top = ((line >> 16) & 0xfff) as u16;
        let bottom = (line & 0xfff) as u16;
        let count = (line >> 12) & 15;
        if line >> 28 != 0 || top > bottom || count == 0 {
            return Err(SpecError::InvalidField {
                context: "LN_CTLI",
                message: "invalid line range or column count".into(),
            });
        }
        let mut columns = Vec::new();
        for _ in 0..count {
            let x = r.read_u16("PX_CTLI column")?;
            let word = r.read_u32("PX_CTLI mapping")?;
            columns.push((x, word));
        }
        regions.push(ColorRegion {
            top,
            bottom,
            columns,
        });
    }
}

/// Parses a single `SP_DCSQ` command block.
pub fn parse_dcsq_commands(r: &mut Reader<'_>) -> SpecResult<Vec<SpuCommand>> {
    let mut cmds = Vec::new();
    loop {
        let op = r.read_u8("SpuCommand.opcode")?;
        match op {
            0x00 => cmds.push(SpuCommand::ForceStartDisplay),
            0x01 => cmds.push(SpuCommand::StartDisplay),
            0x02 => cmds.push(SpuCommand::StopDisplay),
            0x03 => {
                let b = r.read_array::<2>("SpuCommand.SetColor")?;
                cmds.push(SpuCommand::SetColor([
                    b[0] >> 4,
                    b[0] & 0x0F,
                    b[1] >> 4,
                    b[1] & 0x0F,
                ]));
            }
            0x04 => {
                let b = r.read_array::<2>("SpuCommand.SetContrast")?;
                cmds.push(SpuCommand::SetContrast([
                    b[0] >> 4,
                    b[0] & 0x0F,
                    b[1] >> 4,
                    b[1] & 0x0F,
                ]));
            }
            0x05 => {
                let b = r.read_array::<6>("SpuCommand.SetDisplayArea")?;
                let x_start = (u16::from(b[0]) << 4) | u16::from(b[1] >> 4);
                let x_end = (u16::from(b[1] & 0x0F) << 8) | u16::from(b[2]);
                let y_start = (u16::from(b[3]) << 4) | u16::from(b[4] >> 4);
                let y_end = (u16::from(b[4] & 0x0F) << 8) | u16::from(b[5]);
                cmds.push(SpuCommand::SetDisplayArea {
                    x_start,
                    x_end,
                    y_start,
                    y_end,
                });
            }
            0x06 => {
                let top_field = r.read_u16("SpuCommand.top_field")?;
                let bottom_field = r.read_u16("SpuCommand.bottom_field")?;
                cmds.push(SpuCommand::SetPixelOffsets {
                    top_field,
                    bottom_field,
                });
            }
            0x07 => {
                let size = r
                    .read_u16("CHG_COLCON size")?
                    .checked_sub(2)
                    .ok_or_else(|| SpecError::InvalidField {
                        context: "CHG_COLCON",
                        message: "size excludes length word".into(),
                    })?;
                let data = r.read_bytes(usize::from(size), "CHG_COLCON")?;
                cmds.push(SpuCommand::ChangeColorContrast(parse_color_regions(data)?));
            }
            0xFF => {
                cmds.push(SpuCommand::End);
                break;
            }
            other => {
                return Err(SpecError::InvalidField {
                    context: "SpuCommand",
                    message: format!("unsupported SPU command opcode 0x{other:02X}"),
                });
            }
        }
    }
    Ok(cmds)
}

/// Serializes a list of `SpuCommand`s into a `SP_DCSQ` command stream.
pub fn write_dcsq_commands(cmds: &[SpuCommand], w: &mut Writer) {
    for cmd in cmds {
        match cmd {
            SpuCommand::ForceStartDisplay => w.write_u8(0x00),
            SpuCommand::StartDisplay => w.write_u8(0x01),
            SpuCommand::StopDisplay => w.write_u8(0x02),
            SpuCommand::SetColor(c) => {
                w.write_u8(0x03);
                w.write_u8(((c[0] & 0x0F) << 4) | (c[1] & 0x0F));
                w.write_u8(((c[2] & 0x0F) << 4) | (c[3] & 0x0F));
            }
            SpuCommand::SetContrast(c) => {
                w.write_u8(0x04);
                w.write_u8(((c[0] & 0x0F) << 4) | (c[1] & 0x0F));
                w.write_u8(((c[2] & 0x0F) << 4) | (c[3] & 0x0F));
            }
            SpuCommand::SetDisplayArea {
                x_start,
                x_end,
                y_start,
                y_end,
            } => {
                w.write_u8(0x05);
                w.write_u8((x_start >> 4) as u8);
                w.write_u8((((x_start & 0x0F) as u8) << 4) | ((x_end >> 8) as u8 & 0x0F));
                w.write_u8((x_end & 0xFF) as u8);
                w.write_u8((y_start >> 4) as u8);
                w.write_u8((((y_start & 0x0F) as u8) << 4) | ((y_end >> 8) as u8 & 0x0F));
                w.write_u8((y_end & 0xFF) as u8);
            }
            SpuCommand::SetPixelOffsets {
                top_field,
                bottom_field,
            } => {
                w.write_u8(0x06);
                w.write_u16(*top_field);
                w.write_u16(*bottom_field);
            }
            SpuCommand::ChangeColorContrast(data) => {
                w.write_u8(7);
                w.write_u16((data.bytes().len() + 2) as u16);
                w.write_bytes(data.bytes());
            }
            SpuCommand::End => w.write_u8(0xFF),
        }
    }
}
