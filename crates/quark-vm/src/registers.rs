//! Single-instruction DVD VM execution, shared by playback and the QVM source debugger.
use crate::isa::{
    Condition, Instruction, JumpCallOp, LinkOp, LinkSubOp, Operand, Reg, SetOp, SetSystemOp,
};

#[derive(Debug, Clone)]
pub struct Registers {
    pub gprm: [u16; 16],
    pub sprm: [u16; 24],
    counter_mode: [bool; 16],
    rng_state: u32,
}

impl Default for Registers {
    fn default() -> Self {
        let mut sprm = [0u16; 24];
        // Exact default values per DVD-Video Book Part 3 System Parameter Registers (SPRM 0..23)
        sprm[0] = u16::from_be_bytes(*b"en"); // preferred menu language
        sprm[1] = 15; // ASTN: none
        sprm[2] = 62; // SPSTN: none
        sprm[3] = 1; // AGLN: angle 1
        sprm[4] = 1; // TTN
        sprm[5] = 1; // VTS_TTN
        sprm[6] = 1; // TT_PGCN
        sprm[7] = 1; // PTTN
        sprm[8] = 1 << 10; // HL_BTNN: button 1 (1024)
        sprm[13] = 15; // PLT: none
        sprm[16] = 0xFFFF;
        sprm[18] = 0xFFFF;
        sprm[20] = 0x00FF; // Region-free player

        Self {
            gprm: [0; 16],
            sprm,
            counter_mode: [false; 16],
            rng_state: 0x1234_5678,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstructionFlow {
    Next,
    Goto(u8),
    Break,
    Link(LinkOp),
    Jump(JumpCallOp),
}

#[derive(Debug, Clone, Copy)]
pub struct Comparison {
    pub condition: Condition,
    pub left: u16,
    pub right: u16,
    pub passed: bool,
}

impl Registers {
    pub fn execute(&mut self, inst: Instruction) -> (InstructionFlow, Option<Comparison>) {
        use InstructionFlow as Flow;
        let condition = match inst {
            Instruction::Nop => None,
            Instruction::Goto { cond, .. }
            | Instruction::Break { cond }
            | Instruction::SetTmpPml { cond, .. }
            | Instruction::Set { cond, .. }
            | Instruction::SetSystem { cond, .. }
            | Instruction::Link { cond, .. }
            | Instruction::JumpCall { cond, .. } => cond,
        };
        let comparison = condition.map(|condition| {
            let left = self.read_reg(condition.lhs);
            let right = self.eval_operand(condition.rhs);
            Comparison {
                condition,
                left,
                right,
                passed: condition.op.eval(left, right),
            }
        });
        if comparison.is_some_and(|c| !c.passed) {
            return (Flow::Next, comparison);
        }
        let flow = match inst {
            Instruction::Nop => Flow::Next,
            Instruction::Goto { line, .. } => Flow::Goto(line),
            Instruction::Break { .. } => Flow::Break,
            Instruction::SetTmpPml { level, line, .. } => {
                self.sprm[13] = u16::from(level);
                Flow::Goto(line)
            }
            Instruction::Set {
                dst_gprm,
                op,
                src,
                link,
                ..
            } => {
                self.exec_set(dst_gprm, op, src);
                self.link_flow(link)
            }
            Instruction::SetSystem { op, link, .. } => {
                self.exec_set_system(op);
                self.link_flow(link)
            }
            Instruction::Link { link, .. } => self.link_flow(Some(link)),
            Instruction::JumpCall { op, .. } => Flow::Jump(op),
        };
        (flow, comparison)
    }

    fn link_flow(&mut self, link: Option<LinkOp>) -> InstructionFlow {
        let Some(link) = link else {
            return InstructionFlow::Next;
        };
        let button = match link {
            LinkOp::Sub { button, .. }
            | LinkOp::Pgn { button, .. }
            | LinkOp::Cn { button, .. }
            | LinkOp::Pttn { button, .. } => button,
            LinkOp::Pgcn(_) => 0,
        };
        if button > 0 {
            self.sprm[8] = u16::from(button) << 10;
        }
        if matches!(
            link,
            LinkOp::Sub {
                op: LinkSubOp::Nop,
                ..
            }
        ) {
            InstructionFlow::Next
        } else {
            InstructionFlow::Link(link)
        }
    }

    /// Advances the simulated clock for GPRMs operating as one-second counters.
    pub fn advance_time(&mut self, seconds: u16) {
        for (value, mode) in self.gprm.iter_mut().zip(self.counter_mode) {
            if mode {
                *value = value.wrapping_add(seconds);
            }
        }
    }

    fn read_reg(&self, reg: Reg) -> u16 {
        match reg {
            Reg::Gprm(n) => self.gprm[usize::from(n & 0x0F)],
            Reg::Sprm(n) => self.sprm[usize::from(n.min(23))],
        }
    }

    fn eval_operand(&self, op: Operand) -> u16 {
        match op {
            Operand::Reg(r) => self.read_reg(r),
            Operand::Imm(v) => v,
        }
    }

    fn exec_set(&mut self, dst: u8, op: SetOp, src: Operand) {
        let idx = usize::from(dst & 0x0F);
        let rhs = self.eval_operand(src);
        let lhs = self.gprm[idx];
        let res = match op {
            SetOp::Mov => rhs,
            SetOp::Swp => {
                if let Operand::Reg(Reg::Gprm(src_idx)) = src {
                    self.gprm[usize::from(src_idx & 0x0F)] = lhs;
                }
                rhs
            }
            SetOp::Add => lhs.saturating_add(rhs),
            SetOp::Sub => lhs.saturating_sub(rhs),
            SetOp::Mul => lhs.saturating_mul(rhs),
            SetOp::Div => lhs.checked_div(rhs).unwrap_or(u16::MAX),
            SetOp::Mod => lhs.checked_rem(rhs).unwrap_or(u16::MAX),
            SetOp::Rnd => {
                self.rng_state = self
                    .rng_state
                    .wrapping_mul(1_664_525)
                    .wrapping_add(1_013_904_223);
                if rhs == 0 {
                    0
                } else {
                    ((self.rng_state >> 16) as u16 % rhs) + 1
                }
            }
            SetOp::And => lhs & rhs,
            SetOp::Or => lhs | rhs,
            SetOp::Xor => lhs ^ rhs,
        };
        self.gprm[idx] = res;
    }

    fn exec_set_system(&mut self, op: SetSystemOp) {
        match op {
            SetSystemOp::SetStn { audio, subp, angle } => {
                if let Some(a) = audio {
                    self.sprm[1] = self.eval_operand(a) & 0x0F;
                }
                if let Some(s) = subp {
                    self.sprm[2] = self.eval_operand(s) & 0x7F;
                }
                if let Some(n) = angle {
                    self.sprm[3] = self.eval_operand(n).clamp(1, 9);
                }
            }
            SetSystemOp::SetNvtTimer { seconds, pgcn } => {
                self.sprm[9] = self.eval_operand(seconds);
                self.sprm[10] = pgcn;
            }
            SetSystemOp::SetGprmMode {
                dst_gprm,
                src,
                counter_mode,
            } => {
                self.counter_mode[usize::from(dst_gprm & 0x0f)] = counter_mode;
                self.gprm[usize::from(dst_gprm & 0x0F)] = self.eval_operand(src);
            }
            SetSystemOp::SetAmxmd(val) => {
                self.sprm[11] = self.eval_operand(val);
            }
            SetSystemOp::SetHlBtn(val) => {
                self.sprm[8] = self.eval_operand(val) & 0xFC00;
            }
        }
    }
}
