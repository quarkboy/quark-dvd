//! Deterministic DVD-Video Virtual Machine simulator & interactive debugger.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use quark_spec::SECTOR_SIZE;
use quark_spec::ifo::{PgciUt, VmgIfo, VtsIfo};
use quark_spec::pgc::Pgc;
use quark_spec::vm::VmCommand;
use quark_spec::vob::{Hli, NavPack};

use crate::isa::{JumpCallOp, LinkOp, LinkSubOp, decode};
use crate::registers::{InstructionFlow, Registers};
use crate::{VmDomain, VmError, VmResult};

/// Maximum consecutive VM commands executed in a single transition before flagging an infinite loop.
pub const MAX_VM_STEPS: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandFlow {
    FallThrough,
    Linked,
    Jumped,
}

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
    /// Title and highlight registers saved by CallSS (SPRM 4 through 8).
    pub sprm: [u16; 5],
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
            && !nav.pci.hli.button_group(0).is_empty()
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
    pub registers: Registers,
    pub domain: VmDomain,
    pub current_vts: u8,
    pub current_pgcn: u16,
    pub current_cell: u8,
    pub resume_state: Option<ResumeState>,
    pub status: PlayerStatus,
    pub trace: Vec<String>,
    // (0 for VMGM or VTS number, PGC, cell). None supports legacy domain-only images.
    menu_highlights: Option<BTreeMap<(u8, u16, u8), Hli>>,
}

// Preserve field access to the player's GPRMs and SPRMs.
impl std::ops::Deref for VmSimulator {
    type Target = Registers;
    fn deref(&self) -> &Registers {
        &self.registers
    }
}
impl std::ops::DerefMut for VmSimulator {
    fn deref_mut(&mut self) -> &mut Registers {
        &mut self.registers
    }
}

impl VmSimulator {
    pub fn new(disc: DiscImage) -> Self {
        Self {
            disc,
            registers: Registers::default(),
            domain: VmDomain::FirstPlay,
            current_vts: 0,
            current_pgcn: 0,
            current_cell: 1,
            resume_state: None,
            status: PlayerStatus::Stopped,
            trace: Vec::new(),
            menu_highlights: None,
        }
    }

    pub fn with_menu_highlights(disc: DiscImage, highlights: BTreeMap<(u8, u16, u8), Hli>) -> Self {
        Self {
            menu_highlights: Some(highlights),
            ..Self::new(disc)
        }
    }

    /// Enter one authored menu with default player registers for an isolated button test.
    pub fn start_menu(&mut self, vts: u8, pgcn: u16) -> VmResult<PlayerStatus> {
        self.domain = if vts == 0 {
            VmDomain::Vmgm
        } else {
            VmDomain::Vtsm
        };
        self.current_vts = vts;
        self.enter_pgc_in_current_domain(pgcn, 1, 0)?;
        Ok(self.status)
    }

    pub fn activate_numbered_button(&mut self, id: u8) -> VmResult<PlayerStatus> {
        if id == 0
            || self
                .active_hli()
                .is_none_or(|h| usize::from(id) > h.button_group(0).len())
        {
            return Err(VmError::RuntimeError(format!("Menu has no button {id}")));
        }
        self.sprm[8] = u16::from(id) << 10;
        if let PlayerStatus::MenuWaiting { button, .. } = &mut self.status {
            *button = id;
        }
        self.activate_button()
    }

    pub fn highlighted_button(&self) -> u8 {
        ((self.sprm[8] >> 10) & 0x3F).max(1) as u8
    }

    /// Boots the disc by entering `FP_PGC` and running until a menu waits or title plays.
    pub fn boot(&mut self) -> VmResult<PlayerStatus> {
        self.enter_first_play(0)?;
        Ok(self.status)
    }

    fn enter_first_play(&mut self, depth: usize) -> VmResult<()> {
        self.trace.push("BOOT -> FP_PGC".to_string());
        self.domain = VmDomain::FirstPlay;
        self.current_vts = 0;
        self.current_pgcn = 0;
        let fp_cmds = self.disc.vmg.first_play_pgc.commands.pre_commands.clone();
        self.run_command_list(&fp_cmds, depth).map(|_| ())
    }

    /// Moves menu highlight using the active `HLI` directional routing table.
    pub fn press_direction(&mut self, dir: RemoteDir) -> VmResult<u8> {
        let cur = self.highlighted_button();
        let (next, auto_action) = {
            let Some(hli) = self.active_hli() else {
                return Err(VmError::RuntimeError("no active menu HLI".to_string()));
            };
            let Some(btn) = hli.button_group(0).get(usize::from(cur.saturating_sub(1))) else {
                return Err(VmError::RuntimeError(format!("invalid button {cur}")));
            };
            let next = match dir {
                RemoteDir::Up => btn.up,
                RemoteDir::Down => btn.down,
                RemoteDir::Left => btn.left,
                RemoteDir::Right => btn.right,
            };
            let valid = next >= 1 && usize::from(next) <= hli.button_group(0).len();
            if valid {
                (
                    Some(next),
                    hli.button_group(0)[usize::from(next - 1)].auto_action,
                )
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

    /// The exact command that pressing OK would execute in the current cell.
    pub fn highlighted_command(&self) -> VmResult<VmCommand> {
        let cur = self.highlighted_button();
        self.active_hli()
            .ok_or_else(|| VmError::RuntimeError("no active menu HLI".into()))?
            .button_group(0)
            .get(usize::from(cur) - 1)
            .map(|b| b.command)
            .ok_or_else(|| VmError::RuntimeError(format!("invalid button {cur}")))
    }

    /// Activates the currently highlighted menu button and executes its VM command.
    pub fn activate_button(&mut self) -> VmResult<PlayerStatus> {
        let cur = self.highlighted_button();
        let cmd = self.highlighted_command()?;
        let disasm = decode(cmd).map_or_else(|_| cmd.to_string(), |i| i.to_string());
        self.trace.push(format!("ACTIVATE Btn {cur}: {disasm}"));
        self.run_command_list(&[cmd], 0)?;
        Ok(self.status)
    }

    /// Enter a built title with fresh player registers and seek to its last cell.
    /// The chapter table identifies the physical PGC; title numbers are VTS-local.
    pub fn test_title_ending(&mut self, vts: u8, title: u8) -> VmResult<PlayerStatus> {
        let parts = vts
            .checked_sub(1)
            .and_then(|i| self.disc.vts_list.get(usize::from(i)))
            .and_then(|v| {
                title
                    .checked_sub(1)
                    .and_then(|i| v.ptt_srpt.titles.get(usize::from(i)))
            })
            .filter(|parts| !parts.is_empty())
            .ok_or_else(|| VmError::RuntimeError(format!("VTS {vts} title {title} not found")))?;
        let pgcn = parts[0].pgcn;
        if parts.iter().any(|p| p.pgcn != pgcn) {
            return Err(VmError::RuntimeError(
                "This title spans multiple PGCs; follow its ending in a DVD player.".into(),
            ));
        }
        self.enter_vts_title(vts, title, 1, 0)?;
        if !matches!(self.status, PlayerStatus::PlayingTitle { vts_nr, title_nr, pgcn: pg, .. }
            if vts_nr == vts && title_nr == title && pg == pgcn)
        {
            return Err(VmError::RuntimeError(
                "The title entry script redirected playback before the ending could be tested."
                    .into(),
            ));
        }
        let pgc = self.pgc(pgcn)?;
        let last = pgc
            .cell_playback
            .last()
            .ok_or_else(|| VmError::RuntimeError("Title contains no cells".into()))?;
        if pgc.pg_playback_mode != 0 || last.block_type != 0 {
            return Err(VmError::RuntimeError("The final cell depends on playback mode or angle. Test this ending in a DVD player.".into()));
        }
        let cell = u8::try_from(pgc.cell_playback.len())
            .map_err(|_| VmError::RuntimeError("Invalid cell count".into()))?;
        self.trace.push(format!("SEEK to final cell {cell}"));
        self.finish_title_playback()
    }

    /// Advance from the current cell to the next navigation transfer. Unlike a
    /// seek to the last cell, recording a route must preserve intervening commands.
    pub fn advance_playback(&mut self) -> VmResult<PlayerStatus> {
        if self.status == PlayerStatus::Stopped {
            return Err(VmError::RuntimeError("Playback has stopped.".into()));
        }
        let pgc = self.pgc(self.current_pgcn)?.clone();
        if pgc.pg_playback_mode != 0 || pgc.cell_playback.iter().any(|c| c.block_type != 0) {
            return Err(VmError::RuntimeError(
                "This route needs angle or non-sequential playback.".into(),
            ));
        }
        for (i, cell) in pgc
            .cell_playback
            .iter()
            .enumerate()
            .skip(usize::from(self.current_cell.saturating_sub(1)))
        {
            self.link_cell((i + 1) as u8)?;
            if cell.cell_still_time == 255 {
                return Err(VmError::RuntimeError(
                    "This cell waits for remote input.".into(),
                ));
            }
            if let Some(index) = cell.cell_cmd_nr.checked_sub(1) {
                let cmd = pgc
                    .commands
                    .cell_commands
                    .get(usize::from(index))
                    .ok_or_else(|| VmError::RuntimeError("Missing cell command".into()))?;
                if self.run_command_list(&[*cmd], 0)? != CommandFlow::FallThrough {
                    return Ok(self.status);
                }
            }
        }
        if pgc.still_time == 255 {
            return Err(VmError::RuntimeError(
                "This menu or title waits for remote input.".into(),
            ));
        }
        if self.run_command_list(&pgc.commands.post_commands, 0)? == CommandFlow::FallThrough {
            if pgc.next_pgc_nr == 0 {
                self.status = PlayerStatus::Stopped;
            } else {
                self.enter_pgc_in_current_domain(pgc.next_pgc_nr, 1, 0)?;
            }
        }
        Ok(self.status)
    }

    /// Simulates finishing playback of the current Title PGC and running its Post commands.
    pub fn finish_title_playback(&mut self) -> VmResult<PlayerStatus> {
        let PlayerStatus::PlayingTitle { vts_nr, pgcn, .. } = self.status else {
            return Err(VmError::RuntimeError(
                "not currently playing a title".to_string(),
            ));
        };
        let pgc = self.pgc(pgcn)?;
        let final_cell = pgc
            .cell_playback
            .last()
            .ok_or_else(|| VmError::RuntimeError("Title contains no cells".into()))?;
        if final_cell.cell_still_time == 255 {
            return Err(VmError::RuntimeError(
                "The final cell waits indefinitely for player input.".into(),
            ));
        }
        let cell = pgc.cell_playback.len() as u8;
        let cell_nr = final_cell.cell_cmd_nr;
        let command = cell_nr
            .checked_sub(1)
            .map(|i| {
                pgc.commands
                    .cell_commands
                    .get(usize::from(i))
                    .copied()
                    .ok_or_else(|| {
                        VmError::RuntimeError(format!("Missing final cell command {cell_nr}"))
                    })
            })
            .transpose()?;
        let still = pgc.still_time;
        let post = pgc.commands.post_commands.clone();
        let next = pgc.next_pgc_nr;
        self.link_cell(cell)?;
        if let Some(cmd) = command {
            self.trace
                .push(format!("FINAL CELL {cell} -> cell command {cell_nr}"));
            if self.run_command_list(&[cmd], 0)? != CommandFlow::FallThrough {
                return Ok(self.status);
            }
        }
        if still == 255 {
            return Err(VmError::RuntimeError(
                "The title waits indefinitely before its end action.".into(),
            ));
        }
        self.trace.push(format!(
            "TITLE END (VTS {vts_nr}, PGC {pgcn}) -> Post commands"
        ));
        if self.run_command_list(&post, 0)? == CommandFlow::FallThrough {
            if next == 0 {
                self.status = PlayerStatus::Stopped;
            } else {
                self.enter_pgc_in_current_domain(next, 1, 0)?;
            }
        }
        Ok(self.status)
    }

    pub fn has_menu_buttons(&self) -> bool {
        self.active_hli()
            .is_some_and(|hli| !hli.button_group(0).is_empty())
    }

    fn active_hli(&self) -> Option<&Hli> {
        if let Some(pages) = &self.menu_highlights {
            let vts = match self.domain {
                VmDomain::Vmgm => 0,
                VmDomain::Vtsm => self.current_vts,
                _ => return None,
            };
            return pages.get(&(vts, self.current_pgcn, self.current_cell));
        }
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

    // A transfer can return to the same address. Track it independently of the registers.
    fn run_command_list(&mut self, cmds: &[VmCommand], depth: usize) -> VmResult<CommandFlow> {
        if depth > 64 {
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

            match self.registers.execute(inst).0 {
                InstructionFlow::Next => pc += 1,
                InstructionFlow::Goto(line) => pc = usize::from(line.saturating_sub(1)),
                InstructionFlow::Break => break,
                InstructionFlow::Link(link) => {
                    self.exec_link(link, depth + 1)?;
                    return Ok(CommandFlow::Linked);
                }
                InstructionFlow::Jump(op) => {
                    self.exec_jump_call(op, depth + 1)?;
                    return Ok(CommandFlow::Jumped);
                }
            }
        }
        Ok(CommandFlow::FallThrough)
    }

    fn exec_link(&mut self, link: LinkOp, depth: usize) -> VmResult<()> {
        match link {
            LinkOp::Pgcn(pgcn) => self.enter_pgc_in_current_domain(pgcn, 1, depth),
            LinkOp::Cn { cn, .. } => self.link_cell(cn),
            LinkOp::Pgn { pgn, .. } => {
                self.link_cell(self.program_cell(self.current_pgcn, u16::from(pgn))?)
            }
            LinkOp::Pttn { pttn, .. } => {
                if self.domain != VmDomain::VtsTitle {
                    return Err(VmError::RuntimeError(
                        "LinkPTTN outside title domain".into(),
                    ));
                }
                let title = self.sprm[5] as u8;
                let part = self.disc.vts_list[usize::from(self.current_vts - 1)]
                    .ptt_srpt
                    .titles
                    .get(usize::from(title.saturating_sub(1)))
                    .and_then(|parts| parts.get(usize::from(pttn.checked_sub(1)?)))
                    .ok_or_else(|| VmError::RuntimeError(format!("invalid part {pttn}")))?;
                let cell = self.program_cell(part.pgcn, part.pgn)?;
                self.current_pgcn = part.pgcn;
                self.sprm[6] = part.pgcn;
                self.link_cell(cell)?;
                self.sprm[7] = pttn;
                Ok(())
            }
            LinkOp::Sub {
                op: LinkSubOp::Rsm, ..
            } => {
                let Some(rsm) = self.resume_state else {
                    return Err(VmError::RuntimeError(
                        "RSM executed with no resume state".to_string(),
                    ));
                };
                self.sprm[4..9].copy_from_slice(&rsm.sprm);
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
            LinkOp::Sub { op, .. } => {
                if op == LinkSubOp::Nop {
                    return Ok(());
                }
                let pgc = self.pgc(self.current_pgcn)?;
                let program = pgc.program_map.partition_point(|&c| c <= self.current_cell) as u16;
                match op {
                    LinkSubOp::LinkTopCell => self.link_cell(self.current_cell),
                    LinkSubOp::LinkNextCell => {
                        self.link_cell(self.current_cell.checked_add(1).unwrap_or(0))
                    }
                    LinkSubOp::LinkPrevCell => self.link_cell(self.current_cell.saturating_sub(1)),
                    LinkSubOp::LinkTopPg | LinkSubOp::LinkNextPg | LinkSubOp::LinkPrevPg => {
                        let target = match op {
                            LinkSubOp::LinkNextPg => program + 1,
                            LinkSubOp::LinkPrevPg => program.saturating_sub(1),
                            _ => program,
                        };
                        self.link_cell(self.program_cell(self.current_pgcn, target)?)
                    }
                    LinkSubOp::LinkTopPgc => {
                        self.enter_pgc_in_current_domain(self.current_pgcn, 1, depth)
                    }
                    LinkSubOp::LinkNextPgc => {
                        self.enter_pgc_in_current_domain(pgc.next_pgc_nr, 1, depth)
                    }
                    LinkSubOp::LinkPrevPgc => {
                        self.enter_pgc_in_current_domain(pgc.prev_pgc_nr, 1, depth)
                    }
                    LinkSubOp::LinkGoUpPgc => {
                        self.enter_pgc_in_current_domain(pgc.goup_pgc_nr, 1, depth)
                    }
                    LinkSubOp::LinkTailPgc => self
                        .run_command_list(&pgc.commands.post_commands.clone(), depth + 1)
                        .map(|_| ()),
                    LinkSubOp::Rsm | LinkSubOp::Nop => unreachable!(),
                }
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
            JumpCallOp::JumpSsFp => self.enter_first_play(depth),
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
                self.enter_first_play(depth)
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
            sprm: self.sprm[4..9].try_into().unwrap(),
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
        if let Some(number) = self
            .disc
            .vmg
            .titles
            .iter()
            .position(|t| t.vts_nr == vts_nr && t.vts_title_nr == vts_ttn)
        {
            self.sprm[4] = (number + 1) as u16;
        }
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
        let cell = self.program_cell(ptt.pgcn, ptt.pgn)?;
        self.enter_pgc_in_current_domain(ptt.pgcn, cell, depth)
    }

    fn pgc(&self, pgcn: u16) -> VmResult<&Pgc> {
        if pgcn == 0 {
            return Err(VmError::RuntimeError("invalid PGC 0".into()));
        }
        Ok(match self.domain {
            VmDomain::Vmgm => self
                .disc
                .vmg
                .vmgm_pgci_ut
                .as_ref()
                .and_then(|ut| ut.units.first())
                .and_then(|lu| lu.pgcit.entries.get(usize::from(pgcn.saturating_sub(1))))
                .map(|e| &e.pgc)
                .ok_or_else(|| VmError::RuntimeError(format!("VMGM PGC {pgcn} not found")))?,
            VmDomain::Vtsm => self
                .disc
                .vts_list
                .get(usize::from(self.current_vts.saturating_sub(1)))
                .and_then(|v| v.vtsm_pgci_ut.as_ref())
                .and_then(|ut| ut.units.first())
                .and_then(|lu| lu.pgcit.entries.get(usize::from(pgcn.saturating_sub(1))))
                .map(|e| &e.pgc)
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
                .map(|e| &e.pgc)
                .ok_or_else(|| {
                    VmError::RuntimeError(format!(
                        "VTS {} Title PGC {pgcn} not found",
                        self.current_vts
                    ))
                })?,
            VmDomain::FirstPlay => &self.disc.vmg.first_play_pgc,
        })
    }

    fn program_cell(&self, pgcn: u16, program: u16) -> VmResult<u8> {
        program
            .checked_sub(1)
            .and_then(|i| {
                self.pgc(pgcn)
                    .ok()?
                    .program_map
                    .get(usize::from(i))
                    .copied()
            })
            .ok_or_else(|| VmError::RuntimeError(format!("PGC {pgcn} has no program {program}")))
    }

    fn link_cell(&mut self, cell: u8) -> VmResult<()> {
        let pgc = self.pgc(self.current_pgcn)?;
        if cell == 0 || usize::from(cell) > pgc.cell_playback.len() {
            return Err(VmError::RuntimeError(format!("invalid cell {cell}")));
        }
        let program = pgc.program_map.partition_point(|&start| start <= cell);
        if self.domain == VmDomain::VtsTitle {
            if let Some(chapters) = self.disc.vts_list[usize::from(self.current_vts - 1)]
                .ptt_srpt
                .titles
                .get(usize::from(self.sprm[5].saturating_sub(1)))
                && let Some(part) = chapters
                    .iter()
                    .rposition(|p| p.pgcn == self.current_pgcn && usize::from(p.pgn) <= program)
            {
                self.sprm[7] = (part + 1) as u16;
            }
            self.status = PlayerStatus::PlayingTitle {
                vts_nr: self.current_vts,
                title_nr: self.sprm[5] as u8,
                pgcn: self.current_pgcn,
                cell,
            };
        }
        self.current_cell = cell;
        Ok(())
    }

    fn enter_pgc_in_current_domain(&mut self, pgcn: u16, cell: u8, depth: usize) -> VmResult<()> {
        self.current_pgcn = pgcn;
        self.current_cell = cell.max(1);
        self.sprm[6] = pgcn;

        let pgc = self.pgc(pgcn)?.clone();

        let pgc_label = match self.domain {
            VmDomain::Vmgm => format!("VMGM PGC {pgcn}"),
            VmDomain::Vtsm => format!("VTS {} VTSM PGC {pgcn}", self.current_vts),
            VmDomain::VtsTitle => format!("VTS {} Title PGC {pgcn}", self.current_vts),
            VmDomain::FirstPlay => "FP_PGC".to_string(),
        };
        self.trace.push(format!("ENTER {pgc_label}"));

        let before_domain = self.domain;
        let before_pgcn = self.current_pgcn;
        let before_vts = self.current_vts;
        let flow = self.run_command_list(&pgc.commands.pre_commands, depth + 1)?;
        // If a Pre command already jumped/linked somewhere else, stop here.
        if flow == CommandFlow::Jumped
            || self.domain != before_domain
            || self.current_pgcn != before_pgcn
            || self.current_vts != before_vts
        {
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
                    let vts = if self.domain == VmDomain::Vmgm {
                        0
                    } else {
                        self.current_vts
                    };
                    if let Some(pages) = &self.menu_highlights
                        && let Some((&(_, _, active_cell), hli)) = pages
                            .range((vts, pgcn, self.current_cell)..=(vts, pgcn, u8::MAX))
                            .next()
                    {
                        self.current_cell = active_cell;
                        let forced = hli.gi.forced_selected_btn;
                        if forced > 0 && usize::from(forced) <= hli.button_group(0).len() {
                            self.sprm[8] = u16::from(forced) << 10;
                        } else if usize::from(self.highlighted_button()) > hli.button_group(0).len()
                        {
                            self.sprm[8] = 1 << 10;
                        }
                    }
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
