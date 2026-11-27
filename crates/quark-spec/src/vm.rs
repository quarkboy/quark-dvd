//! 64-bit DVD Virtual Machine instruction representation, constructors, and disassembler.

use std::fmt;

use crate::SpecResult;
use crate::io::{Reader, Writer};

/// A single 8-byte (64-bit) DVD-Video Virtual Machine command.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VmCommand(pub [u8; 8]);

/// Primary DVD-VM instruction group (top 3 bits of byte 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmOpGroup {
    /// Group 0: `Nop`, `Goto`, `Break`, `SetTmpPML`
    Control = 0,
    /// Group 1: `Link`, `Jump`, `Call`
    Branch = 1,
    /// Group 2: `SetSystem` (`SetSTN`, `SetNVTMR`, `SetGPRMMD`, `SetHL_BTN`)
    SetSystem = 2,
    /// Group 3: `Set` (GPRM arithmetic/bitwise/move)
    SetGprm = 3,
    /// Group 4: `Set` + `Link`
    SetAndLink = 4,
    /// Group 5: `Compare` + `Set` + `Link`
    CompareSetLink = 5,
    /// Group 6: `Compare` + `Set` + `Link` (immediate)
    CompareSetLinkImm = 6,
    /// Group 7: Reserved/illegal
    Reserved = 7,
}

/// High-level decoded branch target for static analysis & disassembly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchTarget {
    /// `JumpTT <title>` (1..=99) — legal in FP_PGC and VMGM.
    JumpTitle(u8),
    /// `JumpVTS_TT <vts_title>` — legal in VTSM.
    JumpVtsTitle(u8),
    /// `JumpVTS_PTT <vts_title>, <ptt>` — legal in VTSM.
    JumpVtsPtt { title: u8, ptt: u16 },
    /// `JumpSS FP` — legal in VMGM/VTSM.
    JumpSsFirstPlay,
    /// `JumpSS VMGM menu <menu_id>`
    JumpSsVmgmMenu(u8),
    /// `JumpSS VMGM pgc <pgcn>`
    JumpSsVmgmPgc(u16),
    /// `JumpSS VTSM vts=<vts> title=<tt> menu=<menu_id>`
    JumpSsVtsm { vts: u8, title: u8, menu_id: u8 },
    /// `CallSS FP` (from VTS Title domain)
    CallSsFirstPlay { resume_cell: u8 },
    /// `CallSS VMGM menu`
    CallSsVmgmMenu { menu_id: u8, resume_cell: u8 },
    /// `CallSS VMGM pgc`
    CallSsVmgmPgc { pgcn: u16, resume_cell: u8 },
    /// `CallSS VTSM menu`
    CallSsVtsmMenu { menu_id: u8, resume_cell: u8 },
    /// `LinkPGCN <pgcn>` (within same domain/VTS)
    LinkPgcn(u16),
    /// `LinkPTT <ptt>`
    LinkPtt { ptt: u16, button: u8 },
    /// `LinkPGN <pgn>`
    LinkPgn { pgn: u8, button: u8 },
    /// `LinkCN <cn>`
    LinkCn { cn: u8, button: u8 },
    /// `LinkSIns` (`LinkNoLink`, `LinkTopC`, `LinkNextC`, `LinkPrevC`, `LinkTopPG`, `LinkNextPG`, `LinkPrevPG`, `LinkTopPGC`, `LinkNextPGC`, `LinkPrevPGC`, `LinkGoUpPGC`, `LinkTailPGC`, `RSM`)
    LinkSub { sub_op: u8, button: u8 },
    /// `Exit`
    Exit,
}

impl VmCommand {
    pub const NOP: Self = Self([0; 8]);

    pub fn parse(r: &mut Reader<'_>) -> SpecResult<Self> {
        Ok(Self(r.read_array::<8>("VmCommand")?))
    }

    pub fn write(self, w: &mut Writer) {
        w.write_bytes(&self.0);
    }

    pub fn op_group(self) -> VmOpGroup {
        match (self.0[0] >> 5) & 0x07 {
            0 => VmOpGroup::Control,
            1 => VmOpGroup::Branch,
            2 => VmOpGroup::SetSystem,
            3 => VmOpGroup::SetGprm,
            4 => VmOpGroup::SetAndLink,
            5 => VmOpGroup::CompareSetLink,
            6 => VmOpGroup::CompareSetLinkImm,
            _ => VmOpGroup::Reserved,
        }
    }

    /// `Exit` (stops playback).
    pub fn exit() -> Self {
        Self([0x30, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00])
    }

    /// `JumpTT <title>` (1..=99). Legal in First-Play PGC and VMGM.
    pub fn jump_tt(title: u8) -> Self {
        Self([0x30, 0x02, 0x00, 0x00, 0x00, title, 0x00, 0x00])
    }

    /// `JumpVTS_TT <vts_title>` (1..=99). Legal in VTSM.
    pub fn jump_vts_tt(vts_title: u8) -> Self {
        Self([0x30, 0x03, 0x00, 0x00, 0x00, vts_title, 0x00, 0x00])
    }

    /// `JumpSS VTSM (vts, vts_title, menu_id)`. Legal in `FP_PGC` and `VMGM`.
    /// `menu_id`: 2=Title, 3=Root, 4=Subpicture, 5=Audio, 6=Angle, 7=PTT.
    /// 64-bit DVD-Video VM instruction layout (DVD-Video Book Part 3 §4.6):
    /// byte 3 = `ttn` (vts_title), byte 4 = `vts`, byte 5 = `0x80 | menu_id`.
    pub fn jump_ss_vtsm(vts: u8, vts_title: u8, menu_id: u8) -> Self {
        Self([
            0x30,
            0x06,
            0x00,
            vts_title,
            vts,
            0x80 | (menu_id & 0x0F),
            0x00,
            0x00,
        ])
    }

    /// `JumpSS VMGM menu <menu_id>` (`menu_id = 2` for Title Menu).
    pub fn jump_ss_vmgm_menu(menu_id: u8) -> Self {
        Self([
            0x30,
            0x06,
            0x00,
            0x00,
            0x00,
            0x40 | (menu_id & 0x0F),
            0x00,
            0x00,
        ])
    }

    /// `CallSS VTSM menu <menu_id>, resume_cell=<resume_cell>`. Legal in VTS Title domain.
    pub fn call_ss_vtsm(menu_id: u8, resume_cell: u8) -> Self {
        Self([
            0x30,
            0x08,
            0x00,
            0x00,
            resume_cell,
            0x80 | (menu_id & 0x0F),
            0x00,
            0x00,
        ])
    }

    /// `CallSS VMGM menu <menu_id>, resume_cell=<resume_cell>`. Legal in VTS Title domain.
    pub fn call_ss_vmgm(menu_id: u8, resume_cell: u8) -> Self {
        Self([
            0x30,
            0x08,
            0x00,
            0x00,
            resume_cell,
            0x40 | (menu_id & 0x0F),
            0x00,
            0x00,
        ])
    }

    /// `LinkPGCN <pgcn>` (1..=32767).
    pub fn link_pgcn(pgcn: u16) -> Self {
        let [hi, lo] = (pgcn & 0x7FFF).to_be_bytes();
        Self([0x20, 0x04, 0x00, 0x00, 0x00, 0x00, hi, lo])
    }

    /// `LinkCN <cn>, button=<button>` (`button` is 0 for unchanged or 1..=36).
    pub fn link_cn(cn: u8, button: u8) -> Self {
        Self([0x20, 0x07, 0x00, 0x00, 0x00, 0x00, (button & 0x3F) << 2, cn])
    }

    /// `SetHL_BTN <button>` (`button` 1..=36; encodes `button * 1024` into SPRM 8).
    pub fn set_hl_btn(button: u8) -> Self {
        let val = u16::from(button) << 10;
        let [hi, lo] = val.to_be_bytes();
        Self([0x56, 0x00, 0x00, 0x00, hi, lo, 0x00, 0x00])
    }

    /// `RSM` (Resume from menu back to title).
    pub fn resume() -> Self {
        Self([0x20, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10])
    }

    /// Decodes a branch target if this command is a Group 1 `Link`/`Jump`/`Call` instruction.
    pub fn decode_branch(self) -> Option<BranchTarget> {
        if self.op_group() != VmOpGroup::Branch {
            return None;
        }
        let branch_kind = (self.0[0] >> 4) & 0x01; // 0 = Link (0x2_), 1 = Jump/Call (0x3_)
        let sub = self.0[1] & 0x0F;
        if branch_kind == 0 {
            let button = (self.0[6] >> 2) & 0x3F;
            match sub {
                1 => Some(BranchTarget::LinkSub {
                    sub_op: self.0[7] & 0x1F,
                    button,
                }),
                4 => Some(BranchTarget::LinkPgcn(u16::from_be_bytes([
                    self.0[6] & 0x7F,
                    self.0[7],
                ]))),
                5 => Some(BranchTarget::LinkPtt {
                    ptt: u16::from_be_bytes([self.0[6] & 0x03, self.0[7]]),
                    button,
                }),
                6 => Some(BranchTarget::LinkPgn {
                    pgn: self.0[7] & 0x7F,
                    button,
                }),
                7 => Some(BranchTarget::LinkCn {
                    cn: self.0[7],
                    button,
                }),
                _ => None,
            }
        } else {
            match sub {
                1 => Some(BranchTarget::Exit),
                2 => Some(BranchTarget::JumpTitle(self.0[5] & 0x7F)),
                3 => Some(BranchTarget::JumpVtsTitle(self.0[5] & 0x7F)),
                5 => Some(BranchTarget::JumpVtsPtt {
                    title: self.0[5] & 0x7F,
                    ptt: u16::from_be_bytes([self.0[2] & 0x03, self.0[3]]),
                }),
                6 => {
                    let domain = (self.0[5] >> 6) & 0x03;
                    match domain {
                        0 => Some(BranchTarget::JumpSsFirstPlay),
                        1 => Some(BranchTarget::JumpSsVmgmMenu(self.0[5] & 0x0F)),
                        2 => Some(BranchTarget::JumpSsVtsm {
                            vts: self.0[4],
                            title: self.0[3],
                            menu_id: self.0[5] & 0x0F,
                        }),
                        3 => Some(BranchTarget::JumpSsVmgmPgc(u16::from_be_bytes([
                            self.0[2] & 0x7F,
                            self.0[3],
                        ]))),
                        _ => None,
                    }
                }
                8 => {
                    let domain = (self.0[5] >> 6) & 0x03;
                    let resume_cell = self.0[4];
                    match domain {
                        0 => Some(BranchTarget::CallSsFirstPlay { resume_cell }),
                        1 => Some(BranchTarget::CallSsVmgmMenu {
                            menu_id: self.0[5] & 0x0F,
                            resume_cell,
                        }),
                        2 => Some(BranchTarget::CallSsVtsmMenu {
                            menu_id: self.0[5] & 0x0F,
                            resume_cell,
                        }),
                        3 => Some(BranchTarget::CallSsVmgmPgc {
                            pgcn: u16::from_be_bytes([self.0[2] & 0x7F, self.0[3]]),
                            resume_cell,
                        }),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
    }

    /// Disassembles the 64-bit VM command into a human-readable string.
    pub fn disassemble(self) -> String {
        if self == Self::NOP {
            return "NOP".to_string();
        }
        if let Some(target) = self.decode_branch() {
            return match target {
                BranchTarget::Exit => "Exit".to_string(),
                BranchTarget::JumpTitle(tt) => format!("JumpTT {tt}"),
                BranchTarget::JumpVtsTitle(tt) => format!("JumpVTS_TT {tt}"),
                BranchTarget::JumpVtsPtt { title, ptt } => {
                    format!("JumpVTS_PTT tt={title}, ptt={ptt}")
                }
                BranchTarget::JumpSsFirstPlay => "JumpSS FP".to_string(),
                BranchTarget::JumpSsVmgmMenu(m) => format!("JumpSS VMGM menu={m}"),
                BranchTarget::JumpSsVmgmPgc(p) => format!("JumpSS VMGM pgc={p}"),
                BranchTarget::JumpSsVtsm {
                    vts,
                    title,
                    menu_id,
                } => format!("JumpSS VTSM vts={vts}, tt={title}, menu={menu_id}"),
                BranchTarget::CallSsFirstPlay { resume_cell } => {
                    format!("CallSS FP (rsm={resume_cell})")
                }
                BranchTarget::CallSsVmgmMenu {
                    menu_id,
                    resume_cell,
                } => format!("CallSS VMGM menu={menu_id} (rsm={resume_cell})"),
                BranchTarget::CallSsVmgmPgc { pgcn, resume_cell } => {
                    format!("CallSS VMGM pgc={pgcn} (rsm={resume_cell})")
                }
                BranchTarget::CallSsVtsmMenu {
                    menu_id,
                    resume_cell,
                } => format!("CallSS VTSM menu={menu_id} (rsm={resume_cell})"),
                BranchTarget::LinkPgcn(pgcn) => format!("LinkPGCN {pgcn}"),
                BranchTarget::LinkPtt { ptt, button } => {
                    format!("LinkPTT {ptt} (btn={button})")
                }
                BranchTarget::LinkPgn { pgn, button } => {
                    format!("LinkPGN {pgn} (btn={button})")
                }
                BranchTarget::LinkCn { cn, button } => format!("LinkCN {cn} (btn={button})"),
                BranchTarget::LinkSub { sub_op: 0x10, .. } => "RSM".to_string(),
                BranchTarget::LinkSub { sub_op, button } => {
                    format!("LinkSub 0x{sub_op:02X} (btn={button})")
                }
            };
        }
        if self.0[0] == 0x56 && self.0[1] == 0x00 {
            let val = u16::from_be_bytes([self.0[4], self.0[5]]);
            return format!("SetHL_BTN {}", val >> 10);
        }
        format!(
            "RAW({:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X})",
            self.0[0], self.0[1], self.0[2], self.0[3], self.0[4], self.0[5], self.0[6], self.0[7]
        )
    }
}

impl fmt::Display for VmCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.disassemble())
    }
}
