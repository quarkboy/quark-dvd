//! MPEG-2 Program Stream Pack & Navigation Pack (`NV_PCK` = `PCI` + `DSI`) codecs.

use crate::io::{Reader, Writer};
use crate::types::{DvdTime, PuoMask};
use crate::vm::VmCommand;
use crate::{MAX_HLI_BUTTONS, SECTOR_SIZE, SpecError, SpecResult};

/// Standard DVD-Video program mux rate (`25200 * 50 bytes/s = 10.08 Mbps`).
pub const DVD_MUX_RATE: u32 = 25_200;

/// Sentinel value in `VOBU_SRI` indicating no VOBU exists at that time offset.
pub const VOBU_SRI_NONE: u32 = 0x3FFF_FFFF;

/// Sentinel value in `VOBU_SRI` (`next_video` / `prev_video`) indicating no video VOBU exists.
pub const VOBU_SRI_NO_VIDEO: u32 = 0xBFFF_FFFF;

/// `SYNCI` audio offset indicating the audio stream does not exist (`0x0000`).
pub const SYNCI_AUDIO_ABSENT: u16 = 0x0000;

/// `SYNCI` audio offset indicating no packet for this stream exists in this VOBU (`0x3FFF`).
pub const SYNCI_AUDIO_NONE: u16 = 0x3FFF;

/// MPEG-2 Program Stream Pack Header (14 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PackHeader {
    /// 33-bit System Clock Reference base (90 kHz).
    pub scr_base: u64,
    /// 9-bit System Clock Reference extension (27 MHz / 300).
    pub scr_ext: u16,
    /// Program mux rate in 50 bytes/second units (25200 = 10.08 Mbps).
    pub mux_rate: u32,
    pub stuffing_len: u8,
}

impl PackHeader {
    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let start = r.read_array::<4>("PackHeader.start_code")?;
        if start != [0x00, 0x00, 0x01, 0xBA] {
            return Err(SpecError::InvalidMagic {
                context: "PackHeader",
                expected: "00 00 01 BA",
                actual: start.to_vec(),
            });
        }
        let s = r.read_array::<6>("PackHeader.scr")?;
        if (s[0] & 0xC0) != 0x40 {
            return Err(SpecError::InvalidField {
                context: "PackHeader.scr",
                message: "not an MPEG-2 pack header (marker bits != 01)".to_string(),
            });
        }
        let scr_base = (u64::from((s[0] >> 3) & 0x07) << 30)
            | (u64::from(s[0] & 0x03) << 28)
            | (u64::from(s[1]) << 20)
            | (u64::from((s[2] >> 3) & 0x1F) << 15)
            | (u64::from(s[2] & 0x03) << 13)
            | (u64::from(s[3]) << 5)
            | u64::from((s[4] >> 3) & 0x1F);
        let scr_ext = (u16::from(s[4] & 0x03) << 7) | u16::from((s[5] >> 1) & 0x7F);

        let m = r.read_array::<3>("PackHeader.mux_rate")?;
        let mux_rate = (u32::from(m[0]) << 14) | (u32::from(m[1]) << 6) | u32::from(m[2] >> 2);
        let stuffing_len = r.read_u8("PackHeader.stuffing")? & 0x07;
        r.skip(usize::from(stuffing_len), "PackHeader.stuffing_bytes")?;

        Ok(Self {
            scr_base,
            scr_ext,
            mux_rate,
            stuffing_len,
        })
    }

    pub fn write(&self, w: &mut Writer) {
        w.write_bytes(&[0x00, 0x00, 0x01, 0xBA]);
        let b = self.scr_base;
        let e = self.scr_ext;
        let s0 = 0x44 | (((b >> 30) as u8 & 0x07) << 3) | ((b >> 28) as u8 & 0x03);
        let s1 = (b >> 20) as u8;
        let s2 = 0x04 | (((b >> 15) as u8 & 0x1F) << 3) | ((b >> 13) as u8 & 0x03);
        let s3 = (b >> 5) as u8;
        let s4 = 0x04 | ((b as u8 & 0x1F) << 3) | ((e >> 7) as u8 & 0x03);
        let s5 = ((e as u8 & 0x7F) << 1) | 0x01;
        w.write_bytes(&[s0, s1, s2, s3, s4, s5]);

        let mr = self.mux_rate;
        w.write_bytes(&[
            ((mr >> 14) & 0xFF) as u8,
            ((mr >> 6) & 0xFF) as u8,
            (((mr & 0x3F) << 2) | 0x03) as u8,
        ]);
        w.write_u8(0xF8 | (self.stuffing_len & 0x07));
        for _ in 0..usize::from(self.stuffing_len) {
            w.write_u8(0xFF);
        }
    }
}

/// Highlight General Information (`HLI_GI`, 22 bytes).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct HliGi {
    /// 0 = no highlight, 1 = new highlight, 2 = use previous, 3 = use previous except command.
    pub hli_ss: u16,
    pub hli_s_ptm: u32,
    pub hli_e_ptm: u32,
    pub btn_se_e_ptm: u32,
    /// Number of button groups (1..=3).
    pub btn_md_groups: u8,
    /// Display type per button group (`[btngr1_ty, btngr2_ty, btngr3_ty]`, 3 bits each: normal/LB/PS).
    pub btn_group_types: [u8; 3],
    pub btn_offset: u8,
    pub nr_of_buttons: u8,
    pub nr_of_numeric_buttons: u8,
    pub forced_selected_btn: u8,
    pub forced_activated_btn: u8,
}

impl HliGi {
    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let hli_ss = r.read_u16("HliGi.hli_ss")? & 0x03;
        let hli_s_ptm = r.read_u32("HliGi.hli_s_ptm")?;
        let hli_e_ptm = r.read_u32("HliGi.hli_e_ptm")?;
        let btn_se_e_ptm = r.read_u32("HliGi.btn_se_e_ptm")?;
        let btn_md = r.read_u16("HliGi.btn_md")?;
        let btn_md_groups = ((btn_md >> 12) & 0x03) as u8;
        let btn_group_types = [
            ((btn_md >> 8) & 0x07) as u8,
            ((btn_md >> 4) & 0x07) as u8,
            (btn_md & 0x07) as u8,
        ];
        let btn_offset = r.read_u8("HliGi.btn_offset")? & 0x3F;
        let nr_of_buttons = r.read_u8("HliGi.nr_of_buttons")? & 0x3F;
        let nr_of_numeric_buttons = r.read_u8("HliGi.nr_of_numeric_buttons")? & 0x3F;
        let _reserved = r.read_u8("HliGi.reserved")?;
        let forced_selected_btn = r.read_u8("HliGi.forced_selected_btn")? & 0x3F;
        let forced_activated_btn = r.read_u8("HliGi.forced_activated_btn")? & 0x3F;
        Ok(Self {
            hli_ss,
            hli_s_ptm,
            hli_e_ptm,
            btn_se_e_ptm,
            btn_md_groups,
            btn_group_types,
            btn_offset,
            nr_of_buttons,
            nr_of_numeric_buttons,
            forced_selected_btn,
            forced_activated_btn,
        })
    }

    pub fn write(&self, w: &mut Writer) {
        w.write_u16(self.hli_ss & 0x03);
        w.write_u32(self.hli_s_ptm);
        w.write_u32(self.hli_e_ptm);
        w.write_u32(self.btn_se_e_ptm);
        let btn_md = (u16::from(self.btn_md_groups & 0x03) << 12)
            | (u16::from(self.btn_group_types[0] & 0x07) << 8)
            | (u16::from(self.btn_group_types[1] & 0x07) << 4)
            | u16::from(self.btn_group_types[2] & 0x07);
        w.write_u16(btn_md);
        w.write_u8(self.btn_offset & 0x3F);
        w.write_u8(self.nr_of_buttons & 0x3F);
        w.write_u8(self.nr_of_numeric_buttons & 0x3F);
        w.write_u8(0);
        w.write_u8(self.forced_selected_btn & 0x3F);
        w.write_u8(self.forced_activated_btn & 0x3F);
    }
}

/// 18-byte Menu Button Information (`BTN_IT`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ButtonInfo {
    /// Color scheme index (`1..=3`, 0 = no highlight).
    pub color_scheme: u8,
    pub x_start: u16,
    pub x_end: u16,
    pub auto_action: bool,
    pub y_start: u16,
    pub y_end: u16,
    pub up: u8,
    pub down: u8,
    pub left: u8,
    pub right: u8,
    pub command: VmCommand,
}

impl ButtonInfo {
    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let b = r.read_array::<10>("ButtonInfo.header")?;
        let pos0 = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        let pos1 = u16::from_be_bytes([b[4], b[5]]);
        let color_scheme = ((pos0 >> 30) & 0x03) as u8;
        let x_start = ((pos0 >> 20) & 0x3FF) as u16;
        let x_end = ((pos0 >> 8) & 0x3FF) as u16;
        let auto_action = ((pos0 >> 6) & 0x03) != 0;
        let y_start = ((((pos0 & 0x3F) as u16) << 4) | ((pos1 >> 12) & 0x0F)) & 0x3FF;
        let y_end = pos1 & 0x3FF;
        let up = b[6] & 0x3F;
        let down = b[7] & 0x3F;
        let left = b[8] & 0x3F;
        let right = b[9] & 0x3F;
        let command = VmCommand::parse(r)?;

        Ok(Self {
            color_scheme,
            x_start,
            x_end,
            auto_action,
            y_start,
            y_end,
            up,
            down,
            left,
            right,
            command,
        })
    }

    pub fn write(&self, w: &mut Writer) {
        let pos0: u32 = (u32::from(self.color_scheme & 0x03) << 30)
            | (u32::from(self.x_start & 0x3FF) << 20)
            | (u32::from(self.x_end & 0x3FF) << 8)
            | (u32::from(self.auto_action) << 6)
            | u32::from((self.y_start >> 4) & 0x3F);
        let pos1: u16 = ((self.y_start & 0x0F) << 12) | (self.y_end & 0x3FF);
        w.write_u32(pos0);
        w.write_u16(pos1);
        w.write_u8(self.up & 0x3F);
        w.write_u8(self.down & 0x3F);
        w.write_u8(self.left & 0x3F);
        w.write_u8(self.right & 0x3F);
        self.command.write(w);
    }

    /// Returns `true` if this button's rectangle overlaps another button's rectangle.
    pub fn overlaps(&self, other: &Self) -> bool {
        self.x_start < other.x_end
            && other.x_start < self.x_end
            && self.y_start < other.y_end
            && other.y_start < self.y_end
    }
}

/// Highlight Information (`HLI`, 694 bytes inside `PCI`).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Hli {
    pub gi: HliGi,
    /// 3 Button Color Schemes: `(select_color_contrast, action_color_contrast)` (8 bytes each).
    pub color_schemes: [(u32, u32); 3],
    pub buttons: Vec<ButtonInfo>,
}

impl Hli {
    /// Active entries for one display mode; multi-mode tables have a fixed stride
    /// of 18 or 12, regardless of how many button numbers the menu uses.
    pub fn button_group(&self, group: usize) -> &[ButtonInfo] {
        let groups = usize::from(self.gi.btn_md_groups.clamp(1, 3));
        let stride = MAX_HLI_BUTTONS / groups;
        if group >= groups {
            return &[];
        }
        let start = group * stride;
        self.buttons.get(start..).map_or(&[], |slots| {
            &slots[..slots
                .len()
                .min(stride)
                .min(usize::from(self.gi.nr_of_buttons))]
        })
    }

    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let gi = HliGi::parse(r)?;
        let mut color_schemes = [(0u32, 0u32); 3];
        for scheme in &mut color_schemes {
            scheme.0 = r.read_u32("Hli.select_col")?;
            scheme.1 = r.read_u32("Hli.action_col")?;
        }
        let mut buttons = Vec::with_capacity(usize::from(gi.nr_of_buttons));
        for i in 0..MAX_HLI_BUTTONS {
            let btn = ButtonInfo::parse(r)?;
            if gi.btn_md_groups > 1 || i < usize::from(gi.nr_of_buttons) {
                buttons.push(btn);
            }
        }
        Ok(Self {
            gi,
            color_schemes,
            buttons,
        })
    }

    pub fn write(&self, w: &mut Writer) {
        self.gi.write(w);
        for &(sel, act) in &self.color_schemes {
            w.write_u32(sel);
            w.write_u32(act);
        }
        for i in 0..MAX_HLI_BUTTONS {
            if let Some(btn) = self.buttons.get(i) {
                btn.write(w);
            } else {
                ButtonInfo::default().write(w);
            }
        }
    }
}

/// Presentation Control Information (`PCI`, 979 bytes payload after substream ID `0x00`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PciPacket {
    pub nv_pck_lbn: u32,
    pub vobu_cat: u16,
    pub vobu_uop_ctl: PuoMask,
    pub vobu_s_ptm: u32,
    pub vobu_e_ptm: u32,
    pub vobu_se_e_ptm: u32,
    pub e_eltm: DvdTime,
    pub nsml_agli: [u32; 9],
    pub hli: Hli,
}

impl PciPacket {
    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let nv_pck_lbn = r.read_u32("Pci.nv_pck_lbn")?;
        let vobu_cat = r.read_u16("Pci.vobu_cat")?;
        let _reserved = r.read_u16("Pci.reserved")?;
        let vobu_uop_ctl = PuoMask(r.read_u32("Pci.vobu_uop_ctl")?);
        let vobu_s_ptm = r.read_u32("Pci.vobu_s_ptm")?;
        let vobu_e_ptm = r.read_u32("Pci.vobu_e_ptm")?;
        let vobu_se_e_ptm = r.read_u32("Pci.vobu_se_e_ptm")?;
        let e_eltm = DvdTime::parse(r)?;
        r.skip(32, "Pci.vobu_isrc")?; // 32-byte ISRC

        let mut nsml_agli = [0u32; 9];
        for slot in &mut nsml_agli {
            *slot = r.read_u32("Pci.nsml_agli")?;
        }
        let hli = Hli::parse(r)?;
        r.skip(189, "Pci.reci")?;

        Ok(Self {
            nv_pck_lbn,
            vobu_cat,
            vobu_uop_ctl,
            vobu_s_ptm,
            vobu_e_ptm,
            vobu_se_e_ptm,
            e_eltm,
            nsml_agli,
            hli,
        })
    }

    pub fn write(&self, w: &mut Writer) {
        w.write_u32(self.nv_pck_lbn);
        w.write_u16(self.vobu_cat);
        w.write_u16(0);
        w.write_u32(self.vobu_uop_ctl.0);
        w.write_u32(self.vobu_s_ptm);
        w.write_u32(self.vobu_e_ptm);
        w.write_u32(self.vobu_se_e_ptm);
        self.e_eltm.write(w);
        w.write_zeros(32); // ISRC
        for a in self.nsml_agli {
            w.write_u32(a);
        }
        self.hli.write(w);
        w.write_zeros(189); // RECI
    }
}

/// Seamless Playback Information (`SML_PBI`, 148 bytes inside `DSI`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SmlPbi {
    /// ILVU/PREU/UNIT_START/UNIT_END category flags (top 4 bits).
    pub category: u16,
    /// Relative end address of this ILVU in sectors.
    pub ilvu_ea: u32,
    /// Relative start address of the next ILVU of the same angle.
    pub nxt_ilvu_sa: u32,
    /// Size in sectors of the next ILVU.
    pub nxt_ilvu_sz: u16,
    /// Video start PTM of the VOB (`vob_v_s_ptm`).
    pub vob_v_s_ptm: u32,
    /// Video end PTM of the VOB (`vob_v_e_ptm`).
    pub vob_v_e_ptm: u32,
}

impl SmlPbi {
    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let category = r.read_u16("SmlPbi.category")?;
        let ilvu_ea = r.read_u32("SmlPbi.ilvu_ea")?;
        let nxt_ilvu_sa = r.read_u32("SmlPbi.nxt_ilvu_sa")?;
        let nxt_ilvu_sz = r.read_u16("SmlPbi.nxt_ilvu_sz")?;
        let vob_v_s_ptm = r.read_u32("SmlPbi.vob_v_s_ptm")?;
        let vob_v_e_ptm = r.read_u32("SmlPbi.vob_v_e_ptm")?;
        r.skip(128, "SmlPbi.audio_stop_and_gap")?;
        Ok(Self {
            category,
            ilvu_ea,
            nxt_ilvu_sa,
            nxt_ilvu_sz,
            vob_v_s_ptm,
            vob_v_e_ptm,
        })
    }

    pub fn write(&self, w: &mut Writer) {
        w.write_u16(self.category);
        w.write_u32(self.ilvu_ea);
        w.write_u32(self.nxt_ilvu_sa);
        w.write_u16(self.nxt_ilvu_sz);
        w.write_u32(self.vob_v_s_ptm);
        w.write_u32(self.vob_v_e_ptm);
        w.write_zeros(128);
    }
}

/// Seamless Angle Information entry (`SML_AGLI[n]`, 6 bytes inside `DSI`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SmlAgliEntry {
    /// Relative LBN of the destination angle's ILVU (`0` if unused).
    pub address: u32,
    /// Size in sectors of the destination angle's ILVU.
    pub size: u16,
}

/// Data Search Information (`DSI`, 1017 bytes payload after substream ID `0x01`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DsiPacket {
    pub nv_pck_scr: u32,
    pub nv_pck_lbn: u32,
    pub vobu_ea: u32,
    pub vobu_1stref_ea: u32,
    pub vobu_2ndref_ea: u32,
    pub vobu_3rdref_ea: u32,
    pub vobu_vob_idn: u16,
    pub vobu_c_idn: u8,
    pub c_eltm: DvdTime,
    pub sml_pbi: SmlPbi,
    pub sml_agli: [SmlAgliEntry; 9],
    pub next_video: u32,
    pub fwda: [u32; 19],
    pub next_vobu: u32,
    pub prev_vobu: u32,
    pub bwda: [u32; 19],
    pub prev_video: u32,
    pub audio_synci: [u16; 8],
    pub subp_synci: [u32; 32],
}

impl DsiPacket {
    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        let nv_pck_scr = r.read_u32("Dsi.nv_pck_scr")?;
        let nv_pck_lbn = r.read_u32("Dsi.nv_pck_lbn")?;
        let vobu_ea = r.read_u32("Dsi.vobu_ea")?;
        let vobu_1stref_ea = r.read_u32("Dsi.vobu_1stref_ea")?;
        let vobu_2ndref_ea = r.read_u32("Dsi.vobu_2ndref_ea")?;
        let vobu_3rdref_ea = r.read_u32("Dsi.vobu_3rdref_ea")?;
        let vobu_vob_idn = r.read_u16("Dsi.vobu_vob_idn")?;
        let _zero = r.read_u8("Dsi.zero")?;
        let vobu_c_idn = r.read_u8("Dsi.vobu_c_idn")?;
        let c_eltm = DvdTime::parse(r)?;

        let sml_pbi = SmlPbi::parse(r)?;
        let mut sml_agli = [SmlAgliEntry::default(); 9];
        for slot in &mut sml_agli {
            slot.address = r.read_u32("Dsi.sml_agli.address")?;
            slot.size = r.read_u16("Dsi.sml_agli.size")?;
        }

        let next_video = r.read_u32("Dsi.next_video")?;
        let mut fwda = [VOBU_SRI_NONE; 19];
        for slot in &mut fwda {
            *slot = r.read_u32("Dsi.fwda")?;
        }
        let next_vobu = r.read_u32("Dsi.next_vobu")?;
        let prev_vobu = r.read_u32("Dsi.prev_vobu")?;
        let mut bwda = [VOBU_SRI_NONE; 19];
        for slot in &mut bwda {
            *slot = r.read_u32("Dsi.bwda")?;
        }
        let prev_video = r.read_u32("Dsi.prev_video")?;

        let mut audio_synci = [SYNCI_AUDIO_ABSENT; 8];
        for slot in &mut audio_synci {
            *slot = r.read_u16("Dsi.audio_synci")?;
        }
        let mut subp_synci = [0u32; 32];
        for slot in &mut subp_synci {
            *slot = r.read_u32("Dsi.subp_synci")?;
        }
        r.skip(471, "Dsi.reserved")?;

        Ok(Self {
            nv_pck_scr,
            nv_pck_lbn,
            vobu_ea,
            vobu_1stref_ea,
            vobu_2ndref_ea,
            vobu_3rdref_ea,
            vobu_vob_idn,
            vobu_c_idn,
            c_eltm,
            sml_pbi,
            sml_agli,
            next_video,
            fwda,
            next_vobu,
            prev_vobu,
            bwda,
            prev_video,
            audio_synci,
            subp_synci,
        })
    }

    pub fn write(&self, w: &mut Writer) {
        w.write_u32(self.nv_pck_scr);
        w.write_u32(self.nv_pck_lbn);
        w.write_u32(self.vobu_ea);
        w.write_u32(self.vobu_1stref_ea);
        w.write_u32(self.vobu_2ndref_ea);
        w.write_u32(self.vobu_3rdref_ea);
        w.write_u16(self.vobu_vob_idn);
        w.write_u8(0);
        w.write_u8(self.vobu_c_idn);
        self.c_eltm.write(w);
        self.sml_pbi.write(w);
        for slot in self.sml_agli {
            w.write_u32(slot.address);
            w.write_u16(slot.size);
        }

        w.write_u32(self.next_video);
        for v in self.fwda {
            w.write_u32(v);
        }
        w.write_u32(self.next_vobu);
        w.write_u32(self.prev_vobu);
        for v in self.bwda {
            w.write_u32(v);
        }
        w.write_u32(self.prev_video);

        for a in self.audio_synci {
            w.write_u16(a);
        }
        for s in self.subp_synci {
            w.write_u32(s);
        }
        w.write_zeros(471);
    }
}

/// Complete 2048-byte Navigation Pack (`NV_PCK`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavPack {
    pub pack_header: PackHeader,
    pub pci: PciPacket,
    pub dsi: DsiPacket,
}

impl NavPack {
    /// Checks whether a 2048-byte VOB sector is an `NV_PCK` (Pack + System Header + PCI + DSI).
    pub fn is_nav_pack(sector: &[u8]) -> bool {
        sector.len() >= SECTOR_SIZE
            && sector[0..4] == [0x00, 0x00, 0x01, 0xBA]
            && sector[14..18] == [0x00, 0x00, 0x01, 0xBB]
            && sector[38..42] == [0x00, 0x00, 0x01, 0xBF]
            && sector[44] == 0x00
            && sector[1024..1028] == [0x00, 0x00, 0x01, 0xBF]
            && sector[1030] == 0x01
    }

    pub fn parse(sector: &[u8]) -> SpecResult<Self> {
        if sector.len() < SECTOR_SIZE {
            return Err(SpecError::UnexpectedEof {
                context: "NavPack",
                offset: 0,
                needed: SECTOR_SIZE,
                available: sector.len(),
            });
        }
        let mut r = Reader::new(sector);
        let pack_header = PackHeader::parse(&mut r)?;

        // System header (24 bytes)
        let sys_code = r.read_array::<4>("NavPack.system_header")?;
        if sys_code != [0x00, 0x00, 0x01, 0xBB] {
            return Err(SpecError::InvalidMagic {
                context: "NavPack.system_header",
                expected: "00 00 01 BB",
                actual: sys_code.to_vec(),
            });
        }
        let sys_len = usize::from(r.read_u16("NavPack.system_header_len")?);
        r.skip(sys_len, "NavPack.system_header_payload")?;

        // PCI Private Stream 2
        let pci_code = r.read_array::<4>("NavPack.pci_pes")?;
        if pci_code != [0x00, 0x00, 0x01, 0xBF] {
            return Err(SpecError::InvalidMagic {
                context: "NavPack.pci_pes",
                expected: "00 00 01 BF",
                actual: pci_code.to_vec(),
            });
        }
        let pci_len = r.read_u16("NavPack.pci_len")?;
        let pci_sub = r.read_u8("NavPack.pci_substream")?;
        if pci_len != 0x03D4 || pci_sub != 0x00 {
            return Err(SpecError::InvalidField {
                context: "NavPack.pci",
                message: format!(
                    "expected PCI len=0x03D4 substream=0x00, got len=0x{pci_len:04X} sub=0x{pci_sub:02X}"
                ),
            });
        }
        let pci = PciPacket::parse(&mut r)?;

        // DSI Private Stream 2
        let dsi_code = r.read_array::<4>("NavPack.dsi_pes")?;
        if dsi_code != [0x00, 0x00, 0x01, 0xBF] {
            return Err(SpecError::InvalidMagic {
                context: "NavPack.dsi_pes",
                expected: "00 00 01 BF",
                actual: dsi_code.to_vec(),
            });
        }
        let dsi_len = r.read_u16("NavPack.dsi_len")?;
        let dsi_sub = r.read_u8("NavPack.dsi_substream")?;
        if dsi_len != 0x03FA || dsi_sub != 0x01 {
            return Err(SpecError::InvalidField {
                context: "NavPack.dsi",
                message: format!(
                    "expected DSI len=0x03FA substream=0x01, got len=0x{dsi_len:04X} sub=0x{dsi_sub:02X}"
                ),
            });
        }
        let dsi = DsiPacket::parse(&mut r)?;

        Ok(Self {
            pack_header,
            pci,
            dsi,
        })
    }

    pub fn serialize(&self) -> [u8; SECTOR_SIZE] {
        let mut w = Writer::with_capacity(SECTOR_SIZE);
        self.pack_header.write(&mut w);

        // Standard DVD-Video 24-byte System Header
        w.write_bytes(&[
            0x00, 0x00, 0x01, 0xBB, 0x00, 0x12, // start code + length 18
            0x80, 0xC4, 0xE1, // rate bound = 25200 (10.08 Mbps)
            0x04, 0xE1, 0x7F, // audio bound=1, fixed=0, csps=0, video bound=1
            0xB9, 0xE0, 0xE8, // P-STD video buffer = 232 KB
            0xB8, 0xC0, 0x20, // P-STD audio buffer = 4 KB
            0xBD, 0xE0, 0x3A, // P-STD private stream 1 = 58 KB
            0xBF, 0xE0, 0x02, // P-STD private stream 2 = 2 KB
        ]);

        // PCI PES (980 bytes including substream ID 0x00)
        w.write_bytes(&[0x00, 0x00, 0x01, 0xBF, 0x03, 0xD4, 0x00]);
        self.pci.write(&mut w);
        debug_assert_eq!(w.len(), 1024);

        // DSI PES (1018 bytes including substream ID 0x01)
        w.write_bytes(&[0x00, 0x00, 0x01, 0xBF, 0x03, 0xFA, 0x01]);
        self.dsi.write(&mut w);
        debug_assert_eq!(w.len(), SECTOR_SIZE);

        let vec = w.into_vec();
        let mut out = [0u8; SECTOR_SIZE];
        let copy_len = vec.len().min(SECTOR_SIZE);
        out[..copy_len].copy_from_slice(&vec[..copy_len]);
        out
    }
}
