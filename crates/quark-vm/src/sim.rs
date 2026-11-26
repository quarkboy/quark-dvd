//! Deterministic DVD-Video Virtual Machine simulator & interactive debugger.

use std::fs;
use std::path::Path;

use quark_spec::SECTOR_SIZE;
use quark_spec::ifo::{PgciUt, VmgIfo, VtsIfo};
use quark_spec::pgc::Pgc;
use quark_spec::vm::VmCommand;
use quark_spec::vob::{Hli, NavPack};

use crate::isa::{
    Instruction, JumpCallOp, LinkOp, LinkSubOp, Operand, Reg, SetOp, SetSystemOp, decode,
};
use crate::{VmDomain, VmError, VmResult};

/// Maximum consecutive VM commands executed in a single transition before flagging an infinite loop.
const MAX_VM_STEPS: usize = 512;

/// Remote control direction keys for interactive menu navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteDir {
    Up,
    Down,
    Left,
    Right,
}

/// Saved playback point for `CallSS` / `RSM` resume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResumeState {
    pub vts_nr: u8,
    pub pgcn: u16,
    pub cell: u8,
}

/// Current execution status of the DVD player simulator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerStatus {
    /// Halted (`Exit` or end of disc).
    Stopped,
    /// Displaying an interactive menu and waiting for button/remote input.
    MenuWaiting { vts_nr: u8, pgcn: u16, button: u8 },
    /// Playing a Title PGC (call `finish_title_playback()` to trigger Post commands).
    PlayingTitle {
        vts_nr: u8,
        title_nr: u8,
        pgcn: u16,
        cell: u8,
    },
}

/// Loaded DVD-Video disc model for VM simulation.
#[derive(Debug, Clone)]
pub struct DiscImage {
    pub vmg: VmgIfo,
    pub vts_list: Vec<VtsIfo>,
    /// Optional first active `Hli` found in `VIDEO_TS.VOB`.
    pub vmgm_hli: Option<Hli>,
    /// Optional first active `Hli` found in each `VTS_xx_0.VOB`.
    pub vtsm_hlis: Vec<Option<Hli>>,
}

impl DiscImage {
    /// Loads a `VIDEO_TS` directory (or parent disc directory) into memory for VM simulation.
    pub fn load(path: &Path) -> VmResult<Self> {
        let dir = if path.join("VIDEO_TS.IFO").exists() {
            path.to_path_buf()
        } else {
            path.join("VIDEO_TS")
        };
        let vmg_bytes = fs::read(dir.join("VIDEO_TS.IFO"))
            .map_err(|e| VmError::Io(format!("VIDEO_TS.IFO: {e}")))?;
        let vmg = VmgIfo::parse(&vmg_bytes)
            .map_err(|e| VmError::Io(format!("parse VIDEO_TS.IFO: {e}")))?;

        let vmgm_hli = load_first_hli(&dir.join("VIDEO_TS.VOB"));

        let mut vts_list = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
        let mut vtsm_hlis = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
        for vts_nr in 1..=vmg.nr_of_title_sets {
            let p = dir.join(format!("VTS_{vts_nr:02}_0.IFO"));
            let bytes = fs::read(&p).map_err(|e| VmError::Io(format!("{}: {e}", p.display())))?;
            let vts = VtsIfo::parse(&bytes)
                .map_err(|e| VmError::Io(format!("parse {}: {e}", p.display())))?;
            vts_list.push(vts);
            vtsm_hlis.push(load_first_hli(&dir.join(format!("VTS_{vts_nr:02}_0.VOB"))));
        }

        Ok(Self {
            vmg,
            vts_list,
            vmgm_hli,
            vtsm_hlis,
        })
    }
}

fn load_first_hli(vob_path: &Path) -> Option<Hli> {
    let bytes = fs::read(vob_path).ok()?;
    for chunk in bytes.as_chunks::<SECTOR_SIZE>().0 {
        if NavPack::is_nav_pack(chunk)
            && let Ok(nav) = NavPack::parse(chunk)
            && nav.pci.hli.gi.hli_ss == 1
            && !nav.pci.hli.buttons.is_empty()
        {
            return Some(nav.pci.hli);
        }
    }
    None
}

/// Deterministic DVD-Video Virtual Machine simulator.
#[derive(Debug, Clone)]
pub struct VmSimulator {
    pub disc: DiscImage,
    pub gprm: [u16; 16],
    pub sprm: [u16; 24],
    pub domain: VmDomain,
    pub current_vts: u8,
    pub current_pgcn: u16,
    pub current_cell: u8,
    pub resume_state: Option<ResumeState>,
    pub status: PlayerStatus,
    pub trace: Vec<String>,
    rng_state: u32,
}

impl VmSimulator {
    pub fn new(disc: DiscImage) -> Self {
        let mut sprm = [0u16; 24];
        // Exact default values per docs/System Parameter Registers (SPRM).html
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
            disc,
            gprm: [0; 16],
            sprm,
            domain: VmDomain::FirstPlay,
            current_vts: 0,
            current_pgcn: 0,
            current_cell: 1,
            resume_state: None,
            status: PlayerStatus::Stopped,
            trace: Vec::new(),
            rng_state: 0x1234_5678,
        }
    }

    pub fn highlighted_button(&self) -> u8 {
        ((self.sprm[8] >> 10) & 0x3F).max(1) as u8
    }

    /// Boots the disc by entering `FP_PGC` and running until a menu waits or title plays.
    pub fn boot(&mut self) -> VmResult<PlayerStatus> {
        self.trace.push("BOOT -> FP_PGC".to_string());
        self.domain = VmDomain::FirstPlay;
        self.current_vts = 0;
        self.current_pgcn = 0;
        let fp_cmds = self.disc.vmg.first_play_pgc.commands.pre_commands.clone();
        self.run_command_list(&fp_cmds, 0)?;
        Ok(self.status)
    }

    /// Moves menu highlight using the active `HLI` directional routing table.
    pub fn press_direction(&mut self, dir: RemoteDir) -> VmResult<u8> {
        let cur = self.highlighted_button();
        let (next, auto_action) = {
            let Some(hli) = self.active_hli() else {
                return Err(VmError::RuntimeError("no active menu HLI".to_string()));
            };
            let Some(btn) = hli.buttons.get(usize::from(cur.saturating_sub(1))) else {
                return Err(VmError::RuntimeError(format!("invalid button {cur}")));
            };
            let next = match dir {
                RemoteDir::Up => btn.up,
                RemoteDir::Down => btn.down,
                RemoteDir::Left => btn.left,
                RemoteDir::Right => btn.right,
            };
            let valid = next >= 1 && usize::from(next) <= hli.buttons.len();
            if valid {
                (Some(next), hli.buttons[usize::from(next - 1)].auto_action)
            } else {
                (None, false)
            }
        };
        if let Some(next) = next {
            self.sprm[8] = u16::from(next) << 10;
            if let PlayerStatus::MenuWaiting { vts_nr, pgcn, .. } = self.status {
                self.status = PlayerStatus::MenuWaiting {
                    vts_nr,
                    pgcn,
                    button: next,
                };
            }
            self.trace.push(format!("REMOTE {dir:?} -> Btn {next}"));
            if auto_action {
                self.activate_button()?;
            }
        }
        Ok(self.highlighted_button())
    }

    /// Activates the currently highlighted menu button and executes its VM command.
    pub fn activate_button(&mut self) -> VmResult<PlayerStatus> {
        let cur = self.highlighted_button();
        let cmd = {
            let Some(hli) = self.active_hli() else {
                return Err(VmError::RuntimeError("no active menu HLI".to_string()));
            };
            let Some(btn) = hli.buttons.get(usize::from(cur.saturating_sub(1))) else {
                return Err(VmError::RuntimeError(format!("invalid button {cur}")));
            };
            btn.command
        };
        let disasm = decode(cmd).map_or_else(|_| cmd.to_string(), |i| i.to_string());
        self.trace.push(format!("ACTIVATE Btn {cur}: {disasm}"));
        self.run_command_list(&[cmd], 0)?;
        Ok(self.status)
    }

    /// Simulates finishing playback of the current Title PGC and running its Post commands.
    pub fn finish_title_playback(&mut self) -> VmResult<PlayerStatus> {
        let PlayerStatus::PlayingTitle { vts_nr, pgcn, .. } = self.status else {
            return Err(VmError::RuntimeError(
                "not currently playing a title".to_string(),
            ));
        };
        let post_cmds = vts_nr
            .checked_sub(1)
            .and_then(|vi| self.disc.vts_list.get(usize::from(vi)))
            .and_then(|v| {
                pgcn.checked_sub(1)
                    .and_then(|pi| v.pgcit.entries.get(usize::from(pi)))
            })
            .map_or_default(|e| e.pgc.commands.post_commands.clone());
        self.trace.push(format!(
            "TITLE END (VTS {vts_nr}, PGC {pgcn}) -> Post commands"
        ));
        self.run_command_list(&post_cmds, 0)?;
        Ok(self.status)
    }

    fn active_hli(&self) -> Option<&Hli> {
        match self.domain {
            VmDomain::Vmgm => self.disc.vmgm_hli.as_ref(),
            VmDomain::Vtsm => self
                .disc
                .vtsm_hlis
                .get(usize::from(self.current_vts.saturating_sub(1)))
                .and_then(Option::as_ref),
            _ => None,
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

    fn eval_cond(&self, cond: Option<crate::isa::Condition>) -> bool {
        let Some(c) = cond else {
            return true;
        };
        c.op.eval(self.read_reg(c.lhs), self.eval_operand(c.rhs))
    }

    fn run_command_list(&mut self, cmds: &[VmCommand], depth: usize) -> VmResult<()> {
        if depth > MAX_VM_STEPS {
            return Err(VmError::RuntimeError(
                "VM exceeded maximum transition depth (possible infinite loop)".to_string(),
            ));
        }
        let mut pc = 0usize;
        let mut steps = 0usize;
        while pc < cmds.len() {
            steps += 1;
            if steps > MAX_VM_STEPS {
                return Err(VmError::RuntimeError(
                    "VM exceeded maximum command steps (infinite Goto loop)".to_string(),
                ));
            }
            let raw = cmds[pc];
            let inst = decode(raw)?;
            self.trace.push(format!("  [{:02}] {inst}", pc + 1));

            match inst {
                Instruction::Nop => pc += 1,
                Instruction::Goto { line, cond } => {
                    if self.eval_cond(cond) {
                        pc = usize::from(line.saturating_sub(1));
                    } else {
                        pc += 1;
                    }
                }
                Instruction::Break { cond } => {
                    if self.eval_cond(cond) {
                        break;
                    }
                    pc += 1;
                }
                Instruction::SetTmpPml { level, line, cond } => {
                    if self.eval_cond(cond) {
                        self.sprm[13] = u16::from(level);
                        pc = usize::from(line.saturating_sub(1));
                    } else {
                        pc += 1;
                    }
                }
                Instruction::Set {
                    dst_gprm,
                    op,
                    src,
                    cond,
                    link,
                } => {
                    if self.eval_cond(cond) {
                        self.exec_set(dst_gprm, op, src);
                        if let Some(l) = link {
                            return self.exec_link(l, depth + 1);
                        }
                    }
                    pc += 1;
                }
                Instruction::SetSystem { op, cond, link } => {
                    if self.eval_cond(cond) {
                        self.exec_set_system(op);
                        if let Some(l) = link {
                            return self.exec_link(l, depth + 1);
                        }
                    }
                    pc += 1;
                }
                Instruction::Link { link, cond } => {
                    if self.eval_cond(cond) {
                        return self.exec_link(link, depth + 1);
                    }
                    pc += 1;
                }
                Instruction::JumpCall { op, cond } => {
                    if self.eval_cond(cond) {
                        return self.exec_jump_call(op, depth + 1);
                    }
                    pc += 1;
                }
            }
        }
        Ok(())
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
            SetOp::Div => lhs.checked_div(rhs).unwrap_or(0),
            SetOp::Mod => lhs.checked_rem(rhs).unwrap_or(0),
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
            SetSystemOp::SetGprmMode { dst_gprm, src, .. } => {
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

    fn exec_link(&mut self, link: LinkOp, depth: usize) -> VmResult<()> {
        match link {
            LinkOp::Pgcn(pgcn) => self.enter_pgc_in_current_domain(pgcn, 1, depth),
            LinkOp::Cn { cn, button } => {
                if button > 0 {
                    self.sprm[8] = u16::from(button) << 10;
                }
                self.current_cell = cn.max(1);
                Ok(())
            }
            LinkOp::Pgn { pgn, button } => {
                if button > 0 {
                    self.sprm[8] = u16::from(button) << 10;
                }
                self.sprm[7] = u16::from(pgn.max(1));
                Ok(())
            }
            LinkOp::Pttn { pttn, button } => {
                if button > 0 {
                    self.sprm[8] = u16::from(button) << 10;
                }
                self.sprm[7] = pttn.max(1);
                Ok(())
            }
            LinkOp::Sub {
                op: LinkSubOp::Rsm,
                button,
            } => {
                if button > 0 {
                    self.sprm[8] = u16::from(button) << 10;
                }
                let Some(rsm) = self.resume_state else {
                    return Err(VmError::RuntimeError(
                        "RSM executed with no resume state".to_string(),
                    ));
                };
                self.domain = VmDomain::VtsTitle;
                self.current_vts = rsm.vts_nr;
                self.current_pgcn = rsm.pgcn;
                self.current_cell = rsm.cell;
                self.status = PlayerStatus::PlayingTitle {
                    vts_nr: rsm.vts_nr,
                    title_nr: self.sprm[5] as u8,
                    pgcn: rsm.pgcn,
                    cell: rsm.cell,
                };
                Ok(())
            }
            LinkOp::Sub { button, .. } => {
                if button > 0 {
                    self.sprm[8] = u16::from(button) << 10;
                }
                Ok(())
            }
        }
    }

    fn exec_jump_call(&mut self, op: JumpCallOp, depth: usize) -> VmResult<()> {
        match op {
            JumpCallOp::Exit => {
                self.status = PlayerStatus::Stopped;
                Ok(())
            }
            JumpCallOp::JumpTt(ttn) => {
                let Some(title) = self.disc.vmg.titles.get(usize::from(ttn.saturating_sub(1)))
                else {
                    return Err(VmError::RuntimeError(format!(
                        "JumpTT {ttn}: invalid title"
                    )));
                };
                let (vts_nr, vts_ttn) = (title.vts_nr, title.vts_title_nr);
                self.sprm[4] = u16::from(ttn);
                self.enter_vts_title(vts_nr, vts_ttn, 1, depth)
            }
            JumpCallOp::JumpVtsTt(vts_ttn) => {
                self.enter_vts_title(self.current_vts, vts_ttn, 1, depth)
            }
            JumpCallOp::JumpVtsPtt { ttn, pttn } => {
                self.enter_vts_title(self.current_vts, ttn, pttn, depth)
            }
            JumpCallOp::JumpSsFp => {
                self.boot()?;
                Ok(())
            }
            JumpCallOp::JumpSsVmgmMenu(menu_id) => self.enter_vmgm_menu(menu_id, depth),
            JumpCallOp::JumpSsVmgmPgc(pgcn) => {
                self.domain = VmDomain::Vmgm;
                self.enter_pgc_in_current_domain(pgcn, 1, depth)
            }
            JumpCallOp::JumpSsVtsm { vts, ttn, menu_id } => {
                self.current_vts = vts;
                self.sprm[5] = u16::from(ttn);
                self.enter_vtsm_menu(vts, menu_id, depth)
            }
            JumpCallOp::CallSsFp { rsm_cell } => {
                self.save_resume(rsm_cell);
                self.boot()?;
                Ok(())
            }
            JumpCallOp::CallSsVmgmMenu { menu_id, rsm_cell } => {
                self.save_resume(rsm_cell);
                self.enter_vmgm_menu(menu_id, depth)
            }
            JumpCallOp::CallSsVmgmPgc { pgcn, rsm_cell } => {
                self.save_resume(rsm_cell);
                self.domain = VmDomain::Vmgm;
                self.enter_pgc_in_current_domain(pgcn, 1, depth)
            }
            JumpCallOp::CallSsVtsmMenu { menu_id, rsm_cell } => {
                self.save_resume(rsm_cell);
                self.enter_vtsm_menu(self.current_vts, menu_id, depth)
            }
        }
    }

    fn save_resume(&mut self, rsm_cell: u8) {
        self.resume_state = Some(ResumeState {
            vts_nr: self.current_vts,
            pgcn: self.current_pgcn,
            cell: if rsm_cell > 0 {
                rsm_cell
            } else {
                self.current_cell
            },
        });
    }

    fn enter_vmgm_menu(&mut self, menu_id: u8, depth: usize) -> VmResult<()> {
        self.domain = VmDomain::Vmgm;
        let pgcn = find_menu_pgcn(self.disc.vmg.vmgm_pgci_ut.as_ref(), menu_id)
            .ok_or_else(|| VmError::RuntimeError(format!("VMGM menu id {menu_id} not found")))?;
        self.enter_pgc_in_current_domain(pgcn, 1, depth)
    }

    fn enter_vtsm_menu(&mut self, vts_nr: u8, menu_id: u8, depth: usize) -> VmResult<()> {
        self.domain = VmDomain::Vtsm;
        self.current_vts = vts_nr;
        let vts = self
            .disc
            .vts_list
            .get(usize::from(vts_nr.saturating_sub(1)))
            .ok_or_else(|| VmError::RuntimeError(format!("VTS {vts_nr} not found")))?;
        let pgcn = find_menu_pgcn(vts.vtsm_pgci_ut.as_ref(), menu_id).ok_or_else(|| {
            VmError::RuntimeError(format!("VTS {vts_nr} menu id {menu_id} not found"))
        })?;
        self.enter_pgc_in_current_domain(pgcn, 1, depth)
    }

    fn enter_vts_title(
        &mut self,
        vts_nr: u8,
        vts_ttn: u8,
        pttn: u16,
        depth: usize,
    ) -> VmResult<()> {
        self.domain = VmDomain::VtsTitle;
        self.current_vts = vts_nr;
        self.sprm[5] = u16::from(vts_ttn);
        self.sprm[7] = pttn;
        let vts = self
            .disc
            .vts_list
            .get(usize::from(vts_nr.saturating_sub(1)))
            .ok_or_else(|| VmError::RuntimeError(format!("VTS {vts_nr} not found")))?;
        let ptt = vts
            .ptt_srpt
            .titles
            .get(usize::from(vts_ttn.saturating_sub(1)))
            .and_then(|ptts| ptts.get(usize::from(pttn.saturating_sub(1))))
            .ok_or_else(|| {
                VmError::RuntimeError(format!("VTS {vts_nr} title {vts_ttn} PTT {pttn} not found"))
            })?;
        self.enter_pgc_in_current_domain(ptt.pgcn, ptt.pgn as u8, depth)
    }

    fn enter_pgc_in_current_domain(&mut self, pgcn: u16, cell: u8, depth: usize) -> VmResult<()> {
        self.current_pgcn = pgcn;
        self.current_cell = cell.max(1);
        self.sprm[6] = pgcn;

        let pgc: Pgc = match self.domain {
            VmDomain::Vmgm => self
                .disc
                .vmg
                .vmgm_pgci_ut
                .as_ref()
                .and_then(|ut| ut.units.first())
                .and_then(|lu| lu.pgcit.entries.get(usize::from(pgcn.saturating_sub(1))))
                .map(|e| e.pgc.clone())
                .ok_or_else(|| VmError::RuntimeError(format!("VMGM PGC {pgcn} not found")))?,
            VmDomain::Vtsm => self
                .disc
                .vts_list
                .get(usize::from(self.current_vts.saturating_sub(1)))
                .and_then(|v| v.vtsm_pgci_ut.as_ref())
                .and_then(|ut| ut.units.first())
                .and_then(|lu| lu.pgcit.entries.get(usize::from(pgcn.saturating_sub(1))))
                .map(|e| e.pgc.clone())
                .ok_or_else(|| {
                    VmError::RuntimeError(format!(
                        "VTS {} VTSM PGC {pgcn} not found",
                        self.current_vts
                    ))
                })?,
            VmDomain::VtsTitle => self
                .disc
                .vts_list
                .get(usize::from(self.current_vts.saturating_sub(1)))
                .and_then(|v| v.pgcit.entries.get(usize::from(pgcn.saturating_sub(1))))
                .map(|e| e.pgc.clone())
                .ok_or_else(|| {
                    VmError::RuntimeError(format!(
                        "VTS {} Title PGC {pgcn} not found",
                        self.current_vts
                    ))
                })?,
            VmDomain::FirstPlay => self.disc.vmg.first_play_pgc.clone(),
        };

        let pgc_label = match self.domain {
            VmDomain::Vmgm => format!("VMGM PGC {pgcn}"),
            VmDomain::Vtsm => format!("VTS {} VTSM PGC {pgcn}", self.current_vts),
            VmDomain::VtsTitle => format!("VTS {} Title PGC {pgcn}", self.current_vts),
            VmDomain::FirstPlay => "FP_PGC".to_string(),
        };
        self.trace.push(format!("ENTER {pgc_label}"));

        let before_domain = self.domain;
        let before_pgcn = self.current_pgcn;
        self.run_command_list(&pgc.commands.pre_commands, depth + 1)?;
        // If a Pre command already jumped/linked somewhere else, stop here.
        if self.domain != before_domain || self.current_pgcn != before_pgcn {
            return Ok(());
        }

        if pgc.cell_playback.is_empty() {
            // Dummy PGC: execute Post commands immediately
            if !pgc.commands.post_commands.is_empty() {
                self.trace.push(format!("POST {pgc_label} (dummy)"));
            }
            self.run_command_list(&pgc.commands.post_commands, depth + 1)?;
        } else {
            match self.domain {
                VmDomain::Vmgm | VmDomain::Vtsm => {
                    self.status = PlayerStatus::MenuWaiting {
                        vts_nr: self.current_vts,
                        pgcn,
                        button: self.highlighted_button(),
                    };
                }
                VmDomain::VtsTitle => {
                    self.status = PlayerStatus::PlayingTitle {
                        vts_nr: self.current_vts,
                        title_nr: self.sprm[5] as u8,
                        pgcn,
                        cell: self.current_cell,
                    };
                }
                VmDomain::FirstPlay => self.status = PlayerStatus::Stopped,
            }
        }
        Ok(())
    }
}

fn find_menu_pgcn(ut: Option<&PgciUt>, menu_id: u8) -> Option<u16> {
    let lu = ut?.units.first()?;
    for (idx, entry) in lu.pgcit.entries.iter().enumerate() {
        if entry.is_entry_pgc() && entry.menu_id() == menu_id {
            return Some((idx + 1) as u16);
        }
    }
    None
}
