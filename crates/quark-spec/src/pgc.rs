//! Program Chain (`PGC`), command tables, cell playback info, and cell position tables.

use crate::io::{Reader, Writer};
use crate::types::{DvdTime, PuoMask, YCbCrColor};
use crate::vm::VmCommand;
use crate::{SpecError, SpecResult};

/// Fixed size of the PGC header in bytes (`0xEC`).
pub const PGC_HEADER_SIZE: usize = 0xEC;

/// Complete DVD-Video Program Chain (`PGC`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pgc {
    pub playback_time: DvdTime,
    pub prohibited_ops: PuoMask,
    pub audio_control: [u16; 8],
    pub subp_control: [u32; 32],
    pub next_pgc_nr: u16,
    pub prev_pgc_nr: u16,
    pub goup_pgc_nr: u16,
    pub still_time: u8,
    pub pg_playback_mode: u8,
    pub palette: [YCbCrColor; 16],
    pub commands: PgcCommandTable,
    /// Program map: 1-based entry cell number for each program (PTT/chapter entry).
    pub program_map: Vec<u8>,
    pub cell_playback: Vec<CellPlayback>,
    pub cell_position: Vec<CellPosition>,
}

impl Pgc {
    /// Creates an empty dummy PGC (e.g., for `FP_PGC` or menu navigation trampolines).
    pub fn dummy(playback_time: DvdTime) -> Self {
        Self {
            playback_time,
            prohibited_ops: PuoMask::default(),
            audio_control: [0; 8],
            subp_control: [0; 32],
            next_pgc_nr: 0,
            prev_pgc_nr: 0,
            goup_pgc_nr: 0,
            still_time: 0,
            pg_playback_mode: 0,
            palette: default_clut(),
            commands: PgcCommandTable::default(),
            program_map: Vec::new(),
            cell_playback: Vec::new(),
            cell_position: Vec::new(),
        }
    }

    pub fn parse(data: &[u8]) -> SpecResult<Self> {
        let mut r = Reader::new(data);
        let _reserved = r.read_u16("Pgc.reserved")?;
        let nr_of_programs = r.read_u8("Pgc.nr_of_programs")?;
        let nr_of_cells = r.read_u8("Pgc.nr_of_cells")?;
        let playback_time = DvdTime::parse(&mut r)?;
        let prohibited_ops = PuoMask(r.read_u32("Pgc.prohibited_ops")?);

        let mut audio_control = [0u16; 8];
        for slot in &mut audio_control {
            *slot = r.read_u16("Pgc.audio_control")?;
        }
        let mut subp_control = [0u32; 32];
        for slot in &mut subp_control {
            *slot = r.read_u32("Pgc.subp_control")?;
        }

        let next_pgc_nr = r.read_u16("Pgc.next_pgc_nr")?;
        let prev_pgc_nr = r.read_u16("Pgc.prev_pgc_nr")?;
        let goup_pgc_nr = r.read_u16("Pgc.goup_pgc_nr")?;
        let still_time = r.read_u8("Pgc.still_time")?;
        let pg_playback_mode = r.read_u8("Pgc.pg_playback_mode")?;

        let mut palette = [YCbCrColor::BLACK; 16];
        for entry in &mut palette {
            *entry = YCbCrColor::parse(&mut r)?;
        }

        let command_tbl_offset = usize::from(r.read_u16("Pgc.command_tbl_offset")?);
        let program_map_offset = usize::from(r.read_u16("Pgc.program_map_offset")?);
        let cell_playback_offset = usize::from(r.read_u16("Pgc.cell_playback_offset")?);
        let cell_position_offset = usize::from(r.read_u16("Pgc.cell_position_offset")?);

        let commands = if command_tbl_offset != 0 {
            let mut cr = r.sub_reader(command_tbl_offset, "Pgc.command_tbl")?;
            PgcCommandTable::parse(&mut cr)?
        } else {
            PgcCommandTable::default()
        };

        let mut program_map = Vec::with_capacity(usize::from(nr_of_programs));
        if program_map_offset != 0 && nr_of_programs > 0 {
            let mut pr = r.sub_reader(program_map_offset, "Pgc.program_map")?;
            for _ in 0..nr_of_programs {
                program_map.push(pr.read_u8("Pgc.program_map_entry")?);
            }
        }

        let mut cell_playback = Vec::with_capacity(usize::from(nr_of_cells));
        if cell_playback_offset != 0 && nr_of_cells > 0 {
            let mut cpr = r.sub_reader(cell_playback_offset, "Pgc.cell_playback")?;
            for _ in 0..nr_of_cells {
                cell_playback.push(CellPlayback::parse(&mut cpr)?);
            }
        }

        let mut cell_position = Vec::with_capacity(usize::from(nr_of_cells));
        if cell_position_offset != 0 && nr_of_cells > 0 {
            let mut cposr = r.sub_reader(cell_position_offset, "Pgc.cell_position")?;
            for _ in 0..nr_of_cells {
                cell_position.push(CellPosition::parse(&mut cposr)?);
            }
        }

        Ok(Self {
            playback_time,
            prohibited_ops,
            audio_control,
            subp_control,
            next_pgc_nr,
            prev_pgc_nr,
            goup_pgc_nr,
            still_time,
            pg_playback_mode,
            palette,
            commands,
            program_map,
            cell_playback,
            cell_position,
        })
    }

    pub fn serialize(&self) -> SpecResult<Vec<u8>> {
        if self.program_map.len() > 255 {
            return Err(SpecError::InvalidField {
                context: "Pgc.program_map",
                message: "program count exceeds 255".to_string(),
            });
        }
        if self.cell_playback.len() != self.cell_position.len() {
            return Err(SpecError::InvalidField {
                context: "Pgc.cells",
                message: "cell_playback and cell_position lengths must match".to_string(),
            });
        }
        if self.cell_playback.len() > 255 {
            return Err(SpecError::InvalidField {
                context: "Pgc.cells",
                message: "cell count exceeds 255".to_string(),
            });
        }

        let mut w = Writer::with_capacity(PGC_HEADER_SIZE + 128);
        w.write_u16(0);
        w.write_u8(self.program_map.len() as u8);
        w.write_u8(self.cell_playback.len() as u8);
        self.playback_time.write(&mut w);
        w.write_u32(self.prohibited_ops.0);
        for ac in self.audio_control {
            w.write_u16(ac);
        }
        for sc in self.subp_control {
            w.write_u32(sc);
        }
        w.write_u16(self.next_pgc_nr);
        w.write_u16(self.prev_pgc_nr);
        w.write_u16(self.goup_pgc_nr);
        w.write_u8(self.still_time);
        w.write_u8(self.pg_playback_mode);
        for color in self.palette {
            color.write(&mut w);
        }

        let offsets_pos = w.len();
        w.write_u16(0); // command_tbl_offset
        w.write_u16(0); // program_map_offset
        w.write_u16(0); // cell_playback_offset
        w.write_u16(0); // cell_position_offset
        debug_assert_eq!(w.len(), PGC_HEADER_SIZE);

        if !self.commands.is_empty() {
            let off = w.len() as u16;
            w.patch_u16(offsets_pos, off);
            self.commands.write(&mut w)?;
        }

        if !self.program_map.is_empty() {
            let off = w.len() as u16;
            w.patch_u16(offsets_pos + 2, off);
            w.write_bytes(&self.program_map);
            // Align to even byte boundary for subsequent tables.
            if !w.len().is_multiple_of(2) {
                w.write_u8(0);
            }
        }

        if !self.cell_playback.is_empty() {
            let off = w.len() as u16;
            w.patch_u16(offsets_pos + 4, off);
            for cell in &self.cell_playback {
                cell.write(&mut w);
            }
        }

        if !self.cell_position.is_empty() {
            let off = w.len() as u16;
            w.patch_u16(offsets_pos + 6, off);
            for pos in &self.cell_position {
                pos.write(&mut w);
            }
        }

        Ok(w.into_vec())
    }
}

/// Pre, Post, and Cell VM command tables attached to a PGC.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PgcCommandTable {
    pub pre_commands: Vec<VmCommand>,
    pub post_commands: Vec<VmCommand>,
    pub cell_commands: Vec<VmCommand>,
}

impl PgcCommandTable {
    pub fn total_commands(&self) -> usize {
        self.pre_commands.len() + self.post_commands.len() + self.cell_commands.len()
    }

    pub fn is_empty(&self) -> bool {
        self.total_commands() == 0
    }

    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let nr_pre = usize::from(r.read_u16("PgcCommandTable.nr_pre")?);
        let nr_post = usize::from(r.read_u16("PgcCommandTable.nr_post")?);
        let nr_cell = usize::from(r.read_u16("PgcCommandTable.nr_cell")?);
        let _end_addr = r.read_u16("PgcCommandTable.end_addr")?;

        let total = nr_pre.saturating_add(nr_post).saturating_add(nr_cell);
        // DVD-Video allows at most 128 commands per PGC; reject absurd counts before allocating.
        if total > 2048 || total * 8 > r.remaining() {
            return Err(SpecError::InvalidField {
                context: "PgcCommandTable",
                message: format!(
                    "unreasonable command count {total} (pre={nr_pre}, post={nr_post}, cell={nr_cell})"
                ),
            });
        }

        let mut pre_commands = Vec::with_capacity(nr_pre);
        for _ in 0..nr_pre {
            pre_commands.push(VmCommand::parse(r)?);
        }
        let mut post_commands = Vec::with_capacity(nr_post);
        for _ in 0..nr_post {
            post_commands.push(VmCommand::parse(r)?);
        }
        let mut cell_commands = Vec::with_capacity(nr_cell);
        for _ in 0..nr_cell {
            cell_commands.push(VmCommand::parse(r)?);
        }
        Ok(Self {
            pre_commands,
            post_commands,
            cell_commands,
        })
    }

    pub fn write(&self, w: &mut Writer) -> SpecResult<()> {
        let total = self.total_commands();
        let end_byte_offset = (8 + total * 8).saturating_sub(1);
        if end_byte_offset > usize::from(u16::MAX) {
            return Err(SpecError::InvalidField {
                context: "PgcCommandTable",
                message: "command table exceeds 64 KiB".to_string(),
            });
        }
        w.write_u16(self.pre_commands.len() as u16);
        w.write_u16(self.post_commands.len() as u16);
        w.write_u16(self.cell_commands.len() as u16);
        w.write_u16(end_byte_offset as u16);
        for cmd in &self.pre_commands {
            cmd.write(w);
        }
        for cmd in &self.post_commands {
            cmd.write(w);
        }
        for cmd in &self.cell_commands {
            cmd.write(w);
        }
        Ok(())
    }
}

/// 24-byte Cell Playback Information (`C_PBI`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellPlayback {
    /// 0 = normal, 1 = first in block, 2 = middle in block, 3 = last in block.
    pub block_mode: u8,
    /// 0 = normal, 1 = angle block.
    pub block_type: u8,
    pub seamless_play: bool,
    pub interleaved: bool,
    pub stc_discontinuity: bool,
    pub seamless_angle: bool,
    pub playback_mode: bool,
    pub restricted: bool,
    pub cell_still_time: u8,
    pub cell_cmd_nr: u8,
    pub playback_time: DvdTime,
    pub first_sector: u32,
    pub first_ilvu_end_sector: u32,
    pub last_vobu_start_sector: u32,
    pub last_sector: u32,
}

impl CellPlayback {
    pub fn simple(first_sector: u32, last_sector: u32, playback_time: DvdTime) -> Self {
        Self {
            block_mode: 0,
            block_type: 0,
            seamless_play: false,
            interleaved: false,
            stc_discontinuity: true,
            seamless_angle: false,
            playback_mode: false,
            restricted: false,
            cell_still_time: 0,
            cell_cmd_nr: 0,
            playback_time,
            first_sector,
            first_ilvu_end_sector: 0,
            last_vobu_start_sector: first_sector,
            last_sector,
        }
    }

    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let cat0 = r.read_u8("CellPlayback.cat0")?;
        let cat1 = r.read_u8("CellPlayback.cat1")?;
        let cell_still_time = r.read_u8("CellPlayback.still_time")?;
        let cell_cmd_nr = r.read_u8("CellPlayback.cmd_nr")?;
        let playback_time = DvdTime::parse(r)?;
        let first_sector = r.read_u32("CellPlayback.first_sector")?;
        let first_ilvu_end_sector = r.read_u32("CellPlayback.first_ilvu_end_sector")?;
        let last_vobu_start_sector = r.read_u32("CellPlayback.last_vobu_start_sector")?;
        let last_sector = r.read_u32("CellPlayback.last_sector")?;

        Ok(Self {
            block_mode: (cat0 >> 6) & 0x03,
            block_type: (cat0 >> 4) & 0x03,
            seamless_play: ((cat0 >> 3) & 1) != 0,
            interleaved: ((cat0 >> 2) & 1) != 0,
            stc_discontinuity: ((cat0 >> 1) & 1) != 0,
            seamless_angle: (cat0 & 1) != 0,
            playback_mode: ((cat1 >> 7) & 1) != 0,
            restricted: ((cat1 >> 6) & 1) != 0,
            cell_still_time,
            cell_cmd_nr,
            playback_time,
            first_sector,
            first_ilvu_end_sector,
            last_vobu_start_sector,
            last_sector,
        })
    }

    pub fn write(&self, w: &mut Writer) {
        let cat0 = ((self.block_mode & 0x03) << 6)
            | ((self.block_type & 0x03) << 4)
            | (u8::from(self.seamless_play) << 3)
            | (u8::from(self.interleaved) << 2)
            | (u8::from(self.stc_discontinuity) << 1)
            | u8::from(self.seamless_angle);
        let cat1 = (u8::from(self.playback_mode) << 7) | (u8::from(self.restricted) << 6);
        w.write_u8(cat0);
        w.write_u8(cat1);
        w.write_u8(self.cell_still_time);
        w.write_u8(self.cell_cmd_nr);
        self.playback_time.write(w);
        w.write_u32(self.first_sector);
        w.write_u32(self.first_ilvu_end_sector);
        w.write_u32(self.last_vobu_start_sector);
        w.write_u32(self.last_sector);
    }
}

/// 4-byte Cell Position Information (`C_POSI`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellPosition {
    pub vob_id: u16,
    pub cell_id: u8,
}

impl CellPosition {
    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let vob_id = r.read_u16("CellPosition.vob_id")?;
        let _reserved = r.read_u8("CellPosition.reserved")?;
        let cell_id = r.read_u8("CellPosition.cell_id")?;
        Ok(Self { vob_id, cell_id })
    }

    pub fn write(self, w: &mut Writer) {
        w.write_u16(self.vob_id);
        w.write_u8(0);
        w.write_u8(self.cell_id);
    }
}

/// Sensible default 16-entry YCbCr palette for newly initialized PGCs.
pub fn default_clut() -> [YCbCrColor; 16] {
    let mut lut = [YCbCrColor::BLACK; 16];
    lut[1] = YCbCrColor::WHITE;
    lut[2] = YCbCrColor::YELLOW;
    lut[3] = YCbCrColor::CYAN;
    lut
}
