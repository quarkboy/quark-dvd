//! Complete 64-bit DVD-Video Virtual Machine Instruction Set Architecture (ISA) codec.
//!
//! Implements the 64-bit DVD-Video Virtual Machine Instruction Set (DVD-Video Book Part 3 §4.6).

use std::fmt;

use quark_spec::vm::VmCommand;

use crate::{VmError, VmResult};

/// A VM register operand: `GPRM 0..=15` (`0x00..=0x0F`) or `SPRM 0..=23` (`0x80..=0x97`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reg {
    Gprm(u8),
    Sprm(u8),
}

impl Reg {
    pub fn from_byte(b: u8) -> VmResult<Self> {
        match b {
            0x00..=0x0F => Ok(Self::Gprm(b)),
            0x80..=0x97 => Ok(Self::Sprm(b - 0x80)),
            other => Err(VmError::InvalidInstruction(format!(
                "invalid register code 0x{other:02X}"
            ))),
        }
    }

    pub fn to_byte(self) -> u8 {
        match self {
            Self::Gprm(n) => n & 0x0F,
            Self::Sprm(n) => 0x80 | (n & 0x1F),
        }
    }
}

impl fmt::Display for Reg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Gprm(n) => write!(f, "g{n}"),
            Self::Sprm(n) => write!(f, "s{n}"),
        }
    }
}

/// Either a register (`Reg`) or a 16-bit immediate constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operand {
    Reg(Reg),
    Imm(u16),
}

impl fmt::Display for Operand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reg(r) => write!(f, "{r}"),
            Self::Imm(v) => write!(f, "{v}"),
        }
    }
}

/// Comparison operator (`CMP` 3-bit code `1..=7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareOp {
    /// `1`: Bitwise AND non-zero (`(a & b) != 0`)
    BitwiseAnd = 1,
    /// `2`: Equal (`==`)
    Eq = 2,
    /// `3`: Not equal (`!=`)
    Ne = 3,
    /// `4`: Greater or equal (`>=`)
    Ge = 4,
    /// `5`: Greater than (`>`)
    Gt = 5,
    /// `6`: Less or equal (`<=`)
    Le = 6,
    /// `7`: Less than (`<`)
    Lt = 7,
}

impl CompareOp {
    pub fn from_code(code: u8) -> Option<Self> {
        match code & 0x07 {
            1 => Some(Self::BitwiseAnd),
            2 => Some(Self::Eq),
            3 => Some(Self::Ne),
            4 => Some(Self::Ge),
            5 => Some(Self::Gt),
            6 => Some(Self::Le),
            7 => Some(Self::Lt),
            _ => None,
        }
    }

    pub fn eval(self, lhs: u16, rhs: u16) -> bool {
        match self {
            Self::BitwiseAnd => (lhs & rhs) != 0,
            Self::Eq => lhs == rhs,
            Self::Ne => lhs != rhs,
            Self::Ge => lhs >= rhs,
            Self::Gt => lhs > rhs,
            Self::Le => lhs <= rhs,
            Self::Lt => lhs < rhs,
        }
    }

    /// Returns the logical negation of this comparison operator (for structured `if` lowering).
    pub fn invert(self) -> Option<Self> {
        match self {
            Self::Eq => Some(Self::Ne),
            Self::Ne => Some(Self::Eq),
            Self::Ge => Some(Self::Lt),
            Self::Gt => Some(Self::Le),
            Self::Le => Some(Self::Gt),
            Self::Lt => Some(Self::Ge),
            Self::BitwiseAnd => None,
        }
    }
}

impl fmt::Display for CompareOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::BitwiseAnd => "&",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Ge => ">=",
            Self::Gt => ">",
            Self::Le => "<=",
            Self::Lt => "<",
        };
        f.write_str(s)
    }
}

/// Optional conditional guard attached to a VM instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Condition {
    pub lhs: Reg,
    pub op: CompareOp,
    pub rhs: Operand,
}

/// GPRM Set / Arithmetic / Bitwise operator (`SET` 4-bit code `1..=0xB`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetOp {
    Mov = 1,
    Swp = 2,
    Add = 3,
    Sub = 4,
    Mul = 5,
    Div = 6,
    Mod = 7,
    Rnd = 8,
    And = 9,
    Or = 10,
    Xor = 11,
}

impl SetOp {
    pub fn from_code(code: u8) -> Option<Self> {
        match code & 0x0F {
            1 => Some(Self::Mov),
            2 => Some(Self::Swp),
            3 => Some(Self::Add),
            4 => Some(Self::Sub),
            5 => Some(Self::Mul),
            6 => Some(Self::Div),
            7 => Some(Self::Mod),
            8 => Some(Self::Rnd),
            9 => Some(Self::And),
            10 => Some(Self::Or),
            11 => Some(Self::Xor),
            _ => None,
        }
    }
}

/// Link Subset sub-operations (byte 7 bits `4..0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkSubOp {
    Nop = 0x00,
    LinkTopCell = 0x01,
    LinkNextCell = 0x02,
    LinkPrevCell = 0x03,
    LinkTopPg = 0x05,
    LinkNextPg = 0x06,
    LinkPrevPg = 0x07,
    LinkTopPgc = 0x09,
    LinkNextPgc = 0x0A,
    LinkPrevPgc = 0x0B,
    LinkGoUpPgc = 0x0C,
    LinkTailPgc = 0x0D,
    Rsm = 0x10,
}

impl LinkSubOp {
    pub fn from_code(code: u8) -> VmResult<Self> {
        match code & 0x1F {
            0x00 => Ok(Self::Nop),
            0x01 => Ok(Self::LinkTopCell),
            0x02 => Ok(Self::LinkNextCell),
            0x03 => Ok(Self::LinkPrevCell),
            0x05 => Ok(Self::LinkTopPg),
            0x06 => Ok(Self::LinkNextPg),
            0x07 => Ok(Self::LinkPrevPg),
            0x09 => Ok(Self::LinkTopPgc),
            0x0A => Ok(Self::LinkNextPgc),
            0x0B => Ok(Self::LinkPrevPgc),
            0x0C => Ok(Self::LinkGoUpPgc),
            0x0D => Ok(Self::LinkTailPgc),
            0x10 => Ok(Self::Rsm),
            other => Err(VmError::InvalidInstruction(format!(
                "invalid LinkSubOp 0x{other:02X}"
            ))),
        }
    }
}

/// Same-domain Link target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkOp {
    Sub { op: LinkSubOp, button: u8 },
    Pgcn(u16),
    Pttn { pttn: u16, button: u8 },
    Pgn { pgn: u8, button: u8 },
    Cn { cn: u8, button: u8 },
}

/// Cross-domain Jump / Call target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumpCallOp {
    Exit,
    JumpTt(u8),
    JumpVtsTt(u8),
    JumpVtsPtt { ttn: u8, pttn: u16 },
    JumpSsFp,
    JumpSsVmgmMenu(u8),
    JumpSsVmgmPgc(u16),
    JumpSsVtsm { vts: u8, ttn: u8, menu_id: u8 },
    CallSsFp { rsm_cell: u8 },
    CallSsVmgmMenu { menu_id: u8, rsm_cell: u8 },
    CallSsVmgmPgc { pgcn: u16, rsm_cell: u8 },
    CallSsVtsmMenu { menu_id: u8, rsm_cell: u8 },
}

/// SetSystem (`Type 2`) operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetSystemOp {
    SetStn {
        audio: Option<Operand>,
        subp: Option<Operand>,
        angle: Option<Operand>,
    },
    SetNvtTimer {
        seconds: Operand,
        pgcn: u16,
    },
    SetGprmMode {
        dst_gprm: u8,
        src: Operand,
        counter_mode: bool,
    },
    SetAmxmd(Operand),
    SetHlBtn(Operand),
}

/// Fully decoded DVD-Video Virtual Machine instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instruction {
    Nop,
    Goto {
        line: u8,
        cond: Option<Condition>,
    },
    Break {
        cond: Option<Condition>,
    },
    SetTmpPml {
        level: u8,
        line: u8,
        cond: Option<Condition>,
    },
    Link {
        link: LinkOp,
        cond: Option<Condition>,
    },
    JumpCall {
        op: JumpCallOp,
        cond: Option<Condition>,
    },
    SetSystem {
        op: SetSystemOp,
        cond: Option<Condition>,
        link: Option<LinkOp>,
    },
    Set {
        dst_gprm: u8,
        op: SetOp,
        src: Operand,
        cond: Option<Condition>,
        link: Option<LinkOp>,
    },
}

impl fmt::Display for SetOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Mov => "=",
            Self::Swp => "<->",
            Self::Add => "+=",
            Self::Sub => "-=",
            Self::Mul => "*=",
            Self::Div => "/=",
            Self::Mod => "%=",
            Self::Rnd => "rnd",
            Self::And => "&=",
            Self::Or => "|=",
            Self::Xor => "^=",
        };
        f.write_str(s)
    }
}

impl fmt::Display for Condition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "if ({} {} {}) ", self.lhs, self.op, self.rhs)
    }
}

impl fmt::Display for LinkOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sub { op, button } => {
                if *button > 0 {
                    write!(f, "{op:?} (btn={button})")
                } else {
                    write!(f, "{op:?}")
                }
            }
            Self::Pgcn(p) => write!(f, "LinkPGCN {p}"),
            Self::Pttn { pttn, button } => write!(f, "LinkPTTN {pttn} (btn={button})"),
            Self::Pgn { pgn, button } => write!(f, "LinkPGN {pgn} (btn={button})"),
            Self::Cn { cn, button } => write!(f, "LinkCN {cn} (btn={button})"),
        }
    }
}

impl fmt::Display for JumpCallOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Exit => f.write_str("Exit"),
            Self::JumpTt(n) => write!(f, "JumpTT {n}"),
            Self::JumpVtsTt(n) => write!(f, "JumpVTS_TT {n}"),
            Self::JumpVtsPtt { ttn, pttn } => write!(f, "JumpVTS_PTT tt={ttn}, ptt={pttn}"),
            Self::JumpSsFp => f.write_str("JumpSS FP"),
            Self::JumpSsVmgmMenu(m) => write!(f, "JumpSS VMGM menu={m}"),
            Self::JumpSsVmgmPgc(p) => write!(f, "JumpSS VMGM pgc={p}"),
            Self::JumpSsVtsm { vts, ttn, menu_id } => {
                write!(f, "JumpSS VTSM vts={vts}, tt={ttn}, menu={menu_id}")
            }
            Self::CallSsFp { rsm_cell } => write!(f, "CallSS FP (rsm={rsm_cell})"),
            Self::CallSsVmgmMenu { menu_id, rsm_cell } => {
                write!(f, "CallSS VMGM menu={menu_id} (rsm={rsm_cell})")
            }
            Self::CallSsVmgmPgc { pgcn, rsm_cell } => {
                write!(f, "CallSS VMGM pgc={pgcn} (rsm={rsm_cell})")
            }
            Self::CallSsVtsmMenu { menu_id, rsm_cell } => {
                write!(f, "CallSS VTSM menu={menu_id} (rsm={rsm_cell})")
            }
        }
    }
}

impl fmt::Display for SetSystemOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SetStn { audio, subp, angle } => {
                f.write_str("SetSTN")?;
                if let Some(a) = audio {
                    write!(f, " audio={a}")?;
                }
                if let Some(s) = subp {
                    write!(f, " subp={s}")?;
                }
                if let Some(n) = angle {
                    write!(f, " angle={n}")?;
                }
                Ok(())
            }
            Self::SetNvtTimer { seconds, pgcn } => write!(f, "SetNVTMR {seconds}s, pgc={pgcn}"),
            Self::SetGprmMode {
                dst_gprm,
                src,
                counter_mode,
            } => {
                let mode = if *counter_mode { "counter" } else { "register" };
                write!(f, "SetGPRMMD g{dst_gprm} = {src} ({mode})")
            }
            Self::SetAmxmd(val) => write!(f, "SetAMXMD {val}"),
            Self::SetHlBtn(Operand::Imm(v)) => write!(f, "SetHL_BTN {} ({v})", v >> 10),
            Self::SetHlBtn(val) => write!(f, "SetHL_BTN {val}"),
        }
    }
}

impl fmt::Display for Instruction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Nop => f.write_str("NOP"),
            Self::Goto { line, cond } => {
                if let Some(c) = cond {
                    write!(f, "{c}")?;
                }
                write!(f, "Goto {line}")
            }
            Self::Break { cond } => {
                if let Some(c) = cond {
                    write!(f, "{c}")?;
                }
                f.write_str("Break")
            }
            Self::SetTmpPml { level, line, cond } => {
                if let Some(c) = cond {
                    write!(f, "{c}")?;
                }
                write!(f, "SetTmpPML level={level}, Goto {line}")
            }
            Self::Link { link, cond } => {
                if let Some(c) = cond {
                    write!(f, "{c}")?;
                }
                write!(f, "{link}")
            }
            Self::JumpCall { op, cond } => {
                if let Some(c) = cond {
                    write!(f, "{c}")?;
                }
                write!(f, "{op}")
            }
            Self::SetSystem { op, cond, link } => {
                if let Some(c) = cond {
                    write!(f, "{c}")?;
                }
                write!(f, "{op}")?;
                if let Some(l) = link {
                    write!(f, "; {l}")?;
                }
                Ok(())
            }
            Self::Set {
                dst_gprm,
                op,
                src,
                cond,
                link,
            } => {
                if let Some(c) = cond {
                    write!(f, "{c}")?;
                }
                write!(f, "g{dst_gprm} {op} {src}")?;
                if let Some(l) = link {
                    write!(f, "; {l}")?;
                }
                Ok(())
            }
        }
    }
}

/// Encodes a high-level `Instruction` into its exact 8-byte DVD-VM bytecode (`VmCommand`).
pub fn encode(inst: Instruction) -> VmResult<VmCommand> {
    let mut b = [0u8; 8];
    match inst {
        Instruction::Nop => {}
        Instruction::Goto { line, cond } => {
            b[0] = 0x00;
            b[1] = 0x01;
            b[7] = line;
            encode_type01_cond(&mut b, cond);
        }
        Instruction::Break { cond } => {
            b[0] = 0x00;
            b[1] = 0x02;
            encode_type01_cond(&mut b, cond);
        }
        Instruction::SetTmpPml { level, line, cond } => {
            b[0] = 0x00;
            b[1] = 0x03;
            b[6] = level & 0x0F;
            b[7] = line;
            encode_type01_cond(&mut b, cond);
        }
        Instruction::Link { link, cond } => {
            b[0] = 0x20;
            encode_link_op(&mut b, link);
            encode_type01_cond(&mut b, cond);
        }
        Instruction::JumpCall { op, cond } => {
            b[0] = 0x30;
            match op {
                JumpCallOp::Exit => b[1] = 0x01,
                JumpCallOp::JumpTt(ttn) => {
                    b[1] = 0x02;
                    b[5] = ttn;
                }
                JumpCallOp::JumpVtsTt(ttn) => {
                    b[1] = 0x03;
                    b[5] = ttn;
                }
                JumpCallOp::JumpVtsPtt { ttn, pttn } => {
                    b[1] = 0x05;
                    let [hi, lo] = (pttn & 0x03FF).to_be_bytes();
                    b[2] = hi;
                    b[3] = lo;
                    b[5] = ttn;
                }
                JumpCallOp::JumpSsFp => {
                    b[1] = 0x06;
                    b[5] = 0x00;
                }
                JumpCallOp::JumpSsVmgmMenu(menu) => {
                    b[1] = 0x06;
                    b[5] = 0x40 | (menu & 0x0F);
                }
                JumpCallOp::JumpSsVtsm { vts, ttn, menu_id } => {
                    b[1] = 0x06;
                    b[3] = ttn;
                    b[4] = vts;
                    b[5] = 0x80 | (menu_id & 0x0F);
                }
                JumpCallOp::JumpSsVmgmPgc(pgcn) => {
                    b[1] = 0x06;
                    let [hi, lo] = pgcn.to_be_bytes();
                    b[2] = hi;
                    b[3] = lo;
                    b[5] = 0xC0;
                }
                JumpCallOp::CallSsFp { rsm_cell } => {
                    b[1] = 0x08;
                    b[4] = rsm_cell;
                    b[5] = 0x00;
                }
                JumpCallOp::CallSsVmgmMenu { menu_id, rsm_cell } => {
                    b[1] = 0x08;
                    b[4] = rsm_cell;
                    b[5] = 0x40 | (menu_id & 0x0F);
                }
                JumpCallOp::CallSsVtsmMenu { menu_id, rsm_cell } => {
                    b[1] = 0x08;
                    b[4] = rsm_cell;
                    b[5] = 0x80 | (menu_id & 0x0F);
                }
                JumpCallOp::CallSsVmgmPgc { pgcn, rsm_cell } => {
                    b[1] = 0x08;
                    let [hi, lo] = pgcn.to_be_bytes();
                    b[2] = hi;
                    b[3] = lo;
                    b[4] = rsm_cell;
                    b[5] = 0xC0;
                }
            }
            if let Some(c) = cond {
                let Operand::Reg(r2) = c.rhs else {
                    return Err(VmError::InvalidInstruction(
                        "conditional Jump/Call only supports register-to-register comparison"
                            .to_string(),
                    ));
                };
                b[1] |= (c.op as u8) << 4;
                b[6] = c.lhs.to_byte();
                b[7] = r2.to_byte();
            }
        }
        Instruction::SetSystem { op, cond, link } => {
            if cond.is_some() && link.is_some() {
                return Err(VmError::InvalidInstruction(
                    "SetSystem cannot combine both Condition and Link".to_string(),
                ));
            }
            match op {
                SetSystemOp::SetStn { audio, subp, angle } => {
                    let is_imm = matches!(audio, Some(Operand::Imm(_)))
                        || matches!(subp, Some(Operand::Imm(_)))
                        || matches!(angle, Some(Operand::Imm(_)));
                    b[0] = if is_imm { 0x51 } else { 0x41 };
                    if let Some(a) = audio {
                        b[3] = 0x80 | operand_u7(a);
                    }
                    if let Some(s) = subp {
                        b[4] = 0x80 | operand_u7(s);
                    }
                    if let Some(n) = angle {
                        b[5] = 0x80 | operand_u7(n);
                    }
                }
                SetSystemOp::SetNvtTimer { seconds, pgcn } => {
                    match seconds {
                        Operand::Reg(r) => {
                            b[0] = 0x42;
                            b[3] = r.to_byte();
                        }
                        Operand::Imm(v) => {
                            b[0] = 0x52;
                            let [hi, lo] = v.to_be_bytes();
                            b[2] = hi;
                            b[3] = lo;
                        }
                    }
                    let [hi, lo] = pgcn.to_be_bytes();
                    b[4] = hi;
                    b[5] = lo;
                }
                SetSystemOp::SetGprmMode {
                    dst_gprm,
                    src,
                    counter_mode,
                } => {
                    match src {
                        Operand::Reg(r) => {
                            b[0] = 0x43;
                            b[3] = r.to_byte();
                        }
                        Operand::Imm(v) => {
                            b[0] = 0x53;
                            let [hi, lo] = v.to_be_bytes();
                            b[2] = hi;
                            b[3] = lo;
                        }
                    }
                    b[5] = (u8::from(counter_mode) << 7) | (dst_gprm & 0x0F);
                }
                SetSystemOp::SetAmxmd(val) => match val {
                    Operand::Reg(r) => {
                        b[0] = 0x44;
                        b[5] = r.to_byte() & 0x0F;
                    }
                    Operand::Imm(v) => {
                        b[0] = 0x54;
                        let [hi, lo] = v.to_be_bytes();
                        b[4] = hi;
                        b[5] = lo;
                    }
                },
                SetSystemOp::SetHlBtn(val) => match val {
                    Operand::Reg(r) => {
                        b[0] = 0x46;
                        b[5] = r.to_byte() & 0x0F;
                    }
                    Operand::Imm(v) => {
                        b[0] = 0x56;
                        let [hi, lo] = v.to_be_bytes();
                        b[4] = hi;
                        b[5] = lo;
                    }
                },
            }
            if let Some(c) = cond {
                let Operand::Reg(r2) = c.rhs else {
                    return Err(VmError::InvalidInstruction(
                        "conditional SetSystem only supports register-to-register comparison"
                            .to_string(),
                    ));
                };
                b[1] = (c.op as u8) << 4;
                b[6] = c.lhs.to_byte();
                b[7] = r2.to_byte();
            } else if let Some(l) = link {
                encode_link_op(&mut b, l);
            }
        }
        Instruction::Set {
            dst_gprm,
            op,
            src,
            cond,
            link,
        } => {
            if cond.is_some() && link.is_some() {
                return Err(VmError::InvalidInstruction(
                    "Type 3 Set cannot combine both Condition and Link".to_string(),
                ));
            }
            let direct = matches!(src, Operand::Imm(_));
            b[0] = 0x60 | (u8::from(direct) << 4) | (op as u8);
            b[3] = dst_gprm & 0x0F;
            match src {
                Operand::Reg(r) => b[5] = r.to_byte(),
                Operand::Imm(v) => {
                    let [hi, lo] = v.to_be_bytes();
                    b[4] = hi;
                    b[5] = lo;
                }
            }
            if let Some(c) = cond {
                b[2] = c.lhs.to_byte();
                match c.rhs {
                    Operand::Reg(r2) => {
                        b[1] = (c.op as u8) << 4;
                        b[7] = r2.to_byte();
                    }
                    Operand::Imm(v) => {
                        b[1] = 0x80 | ((c.op as u8) << 4);
                        let [hi, lo] = v.to_be_bytes();
                        b[6] = hi;
                        b[7] = lo;
                    }
                }
            } else if let Some(l) = link {
                encode_link_op(&mut b, l);
            }
        }
    }
    Ok(VmCommand(b))
}

/// Decodes an 8-byte DVD-VM `VmCommand` into a structured `Instruction`.
pub fn decode(cmd: VmCommand) -> VmResult<Instruction> {
    let b = cmd.0;
    let ty = (b[0] >> 5) & 0x07;
    let direct = ((b[0] >> 4) & 1) != 0;
    let set_code = b[0] & 0x0F;
    let dir_cmp = (b[1] & 0x80) != 0;
    let cmp_code = (b[1] >> 4) & 0x07;
    let cmd_code = b[1] & 0x0F;

    match ty {
        0 => {
            let cond = decode_type01_cond(b, dir_cmp, cmp_code)?;
            match cmd_code {
                0 => Ok(Instruction::Nop),
                1 => Ok(Instruction::Goto { line: b[7], cond }),
                2 => Ok(Instruction::Break { cond }),
                3 => Ok(Instruction::SetTmpPml {
                    level: b[6] & 0x0F,
                    line: b[7],
                    cond,
                }),
                other => Err(VmError::InvalidInstruction(format!(
                    "invalid Type 0 command 0x{other:X}"
                ))),
            }
        }
        1 if !direct => {
            let cond = decode_type01_cond(b, dir_cmp, cmp_code)?;
            if cmd_code == 0 {
                return Ok(Instruction::Nop);
            }
            let link = decode_link_op(b, cmd_code)?;
            Ok(Instruction::Link { link, cond })
        }
        1 => {
            let cond = if let Some(op) = CompareOp::from_code(cmp_code) {
                Some(Condition {
                    lhs: Reg::from_byte(b[6])?,
                    op,
                    rhs: Operand::Reg(Reg::from_byte(b[7])?),
                })
            } else {
                None
            };
            let op = match cmd_code {
                0 => return Ok(Instruction::Nop),
                1 => JumpCallOp::Exit,
                2 => JumpCallOp::JumpTt(b[5] & 0x7F),
                3 => JumpCallOp::JumpVtsTt(b[5] & 0x7F),
                5 => JumpCallOp::JumpVtsPtt {
                    ttn: b[5] & 0x7F,
                    pttn: u16::from_be_bytes([b[2] & 0x03, b[3]]),
                },
                6 => match (b[5] >> 6) & 0x03 {
                    0 => JumpCallOp::JumpSsFp,
                    1 => JumpCallOp::JumpSsVmgmMenu(b[5] & 0x0F),
                    2 => JumpCallOp::JumpSsVtsm {
                        vts: b[4],
                        ttn: b[3],
                        menu_id: b[5] & 0x0F,
                    },
                    _ => JumpCallOp::JumpSsVmgmPgc(u16::from_be_bytes([b[2], b[3]])),
                },
                8 => {
                    let rsm_cell = b[4];
                    match (b[5] >> 6) & 0x03 {
                        0 => JumpCallOp::CallSsFp { rsm_cell },
                        1 => JumpCallOp::CallSsVmgmMenu {
                            menu_id: b[5] & 0x0F,
                            rsm_cell,
                        },
                        2 => JumpCallOp::CallSsVtsmMenu {
                            menu_id: b[5] & 0x0F,
                            rsm_cell,
                        },
                        _ => JumpCallOp::CallSsVmgmPgc {
                            pgcn: u16::from_be_bytes([b[2], b[3]]),
                            rsm_cell,
                        },
                    }
                }
                other => {
                    return Err(VmError::InvalidInstruction(format!(
                        "invalid Type 1 Jump/Call cmd 0x{other:X}"
                    )));
                }
            };
            Ok(Instruction::JumpCall { op, cond })
        }
        2 => {
            if set_code == 0 {
                return Ok(Instruction::Nop);
            }
            let op = match set_code {
                1 => {
                    let parse_stn = |byte: u8| -> VmResult<Option<Operand>> {
                        if (byte & 0x80) == 0 {
                            return Ok(None);
                        }
                        if direct {
                            Ok(Some(Operand::Imm(u16::from(byte & 0x7F))))
                        } else {
                            Ok(Some(Operand::Reg(Reg::Gprm(byte & 0x0F))))
                        }
                    };
                    SetSystemOp::SetStn {
                        audio: parse_stn(b[3])?,
                        subp: parse_stn(b[4])?,
                        angle: parse_stn(b[5])?,
                    }
                }
                2 => SetSystemOp::SetNvtTimer {
                    seconds: if direct {
                        Operand::Imm(u16::from_be_bytes([b[2], b[3]]))
                    } else {
                        Operand::Reg(Reg::from_byte(b[3])?)
                    },
                    pgcn: u16::from_be_bytes([b[4], b[5]]),
                },
                3 => SetSystemOp::SetGprmMode {
                    dst_gprm: b[5] & 0x0F,
                    src: if direct {
                        Operand::Imm(u16::from_be_bytes([b[2], b[3]]))
                    } else {
                        Operand::Reg(Reg::from_byte(b[3])?)
                    },
                    counter_mode: (b[5] & 0x80) != 0,
                },
                4 => SetSystemOp::SetAmxmd(if direct {
                    Operand::Imm(u16::from_be_bytes([b[4], b[5]]))
                } else {
                    Operand::Reg(Reg::Gprm(b[5] & 0x0F))
                }),
                6 => SetSystemOp::SetHlBtn(if direct {
                    Operand::Imm(u16::from_be_bytes([b[4], b[5]]))
                } else {
                    Operand::Reg(Reg::Gprm(b[5] & 0x0F))
                }),
                other => {
                    return Err(VmError::InvalidInstruction(format!(
                        "invalid Type 2 SetSystem op 0x{other:X}"
                    )));
                }
            };
            let cond = if let Some(cmp) = CompareOp::from_code(cmp_code) {
                Some(Condition {
                    lhs: Reg::from_byte(b[6])?,
                    op: cmp,
                    rhs: Operand::Reg(Reg::from_byte(b[7])?),
                })
            } else {
                None
            };
            let link = if cmd_code != 0 {
                Some(decode_link_op(b, cmd_code)?)
            } else {
                None
            };
            Ok(Instruction::SetSystem { op, cond, link })
        }
        3 => {
            if set_code == 0 {
                return Ok(Instruction::Nop);
            }
            let Some(op) = SetOp::from_code(set_code) else {
                return Err(VmError::InvalidInstruction(format!(
                    "invalid Type 3 Set op 0x{set_code:X}"
                )));
            };
            let dst_gprm = b[3] & 0x0F;
            let src = if direct {
                Operand::Imm(u16::from_be_bytes([b[4], b[5]]))
            } else {
                Operand::Reg(Reg::from_byte(b[5])?)
            };
            let cond = if let Some(cmp) = CompareOp::from_code(cmp_code) {
                Some(Condition {
                    lhs: Reg::from_byte(b[2])?,
                    op: cmp,
                    rhs: if dir_cmp {
                        Operand::Imm(u16::from_be_bytes([b[6], b[7]]))
                    } else {
                        Operand::Reg(Reg::from_byte(b[7])?)
                    },
                })
            } else {
                None
            };
            let link = if cmd_code != 0 {
                Some(decode_link_op(b, cmd_code)?)
            } else {
                None
            };
            Ok(Instruction::Set {
                dst_gprm,
                op,
                src,
                cond,
                link,
            })
        }
        other => Err(VmError::InvalidInstruction(format!(
            "unsupported VM instruction type {other}"
        ))),
    }
}

fn operand_u7(op: Operand) -> u8 {
    match op {
        Operand::Imm(v) => (v as u8) & 0x7F,
        Operand::Reg(Reg::Gprm(n)) => n & 0x0F,
        Operand::Reg(Reg::Sprm(n)) => n & 0x1F,
    }
}

fn encode_type01_cond(b: &mut [u8; 8], cond: Option<Condition>) {
    if let Some(c) = cond {
        b[3] = c.lhs.to_byte();
        match c.rhs {
            Operand::Reg(r2) => {
                b[1] |= (c.op as u8) << 4;
                b[5] = r2.to_byte();
            }
            Operand::Imm(v) => {
                b[1] |= 0x80 | ((c.op as u8) << 4);
                let [hi, lo] = v.to_be_bytes();
                b[4] = hi;
                b[5] = lo;
            }
        }
    }
}

fn decode_type01_cond(b: [u8; 8], dir_cmp: bool, cmp_code: u8) -> VmResult<Option<Condition>> {
    let Some(op) = CompareOp::from_code(cmp_code) else {
        return Ok(None);
    };
    let lhs = Reg::from_byte(b[3])?;
    let rhs = if dir_cmp {
        Operand::Imm(u16::from_be_bytes([b[4], b[5]]))
    } else {
        Operand::Reg(Reg::from_byte(b[5])?)
    };
    Ok(Some(Condition { lhs, op, rhs }))
}

fn encode_link_op(b: &mut [u8; 8], link: LinkOp) {
    match link {
        LinkOp::Sub { op, button } => {
            b[1] |= 0x01;
            b[6] = (button & 0x3F) << 2;
            b[7] = op as u8;
        }
        LinkOp::Pgcn(pgcn) => {
            b[1] |= 0x04;
            let [hi, lo] = (pgcn & 0x7FFF).to_be_bytes();
            b[6] = hi;
            b[7] = lo;
        }
        LinkOp::Pttn { pttn, button } => {
            b[1] |= 0x05;
            b[6] = ((button & 0x3F) << 2) | (((pttn >> 8) as u8) & 0x03);
            b[7] = (pttn & 0xFF) as u8;
        }
        LinkOp::Pgn { pgn, button } => {
            b[1] |= 0x06;
            b[6] = (button & 0x3F) << 2;
            b[7] = pgn & 0x7F;
        }
        LinkOp::Cn { cn, button } => {
            b[1] |= 0x07;
            b[6] = (button & 0x3F) << 2;
            b[7] = cn;
        }
    }
}

fn decode_link_op(b: [u8; 8], cmd_code: u8) -> VmResult<LinkOp> {
    let button = (b[6] >> 2) & 0x3F;
    match cmd_code {
        1 => Ok(LinkOp::Sub {
            op: LinkSubOp::from_code(b[7])?,
            button,
        }),
        4 => Ok(LinkOp::Pgcn(u16::from_be_bytes([b[6] & 0x7F, b[7]]))),
        5 => Ok(LinkOp::Pttn {
            pttn: u16::from_be_bytes([b[6] & 0x03, b[7]]),
            button,
        }),
        6 => Ok(LinkOp::Pgn {
            pgn: b[7] & 0x7F,
            button,
        }),
        7 => Ok(LinkOp::Cn { cn: b[7], button }),
        other => Err(VmError::InvalidInstruction(format!(
            "invalid Link cmd 0x{other:X}"
        ))),
    }
}
