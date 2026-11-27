//! DVD-Script compiler and interactive VM debugger session for Quark Studio.

use std::collections::BTreeMap;
use std::path::Path;

use quark_spec::ifo::{PgciUt, VobuAddrMap};
use quark_spec::vob::{Hli, NavPack};

use quark_fs::DiscSource;
use quark_json::JsonWriter;
use quark_vm::VmDomain;
use quark_vm::isa::{Instruction, JumpCallOp, LinkOp, LinkSubOp, decode};
use quark_vm::script::compile_script_mapped;
use quark_vm::sim::{DiscImage, PlayerStatus, RemoteDir, VmSimulator};

use crate::util::disasm_cmd;

/// Compiles DVD-Script source for `domain` (`"fp"`, `"vmgm"`, `"vtsm"`, `"vtst"`) into JSON bytecode.
pub fn compile_script_json(source: &str, domain: &str) -> Result<String, String> {
    script_report(source, domain, false, false)
}

pub(crate) fn mapped_commands(
    source: &str,
    domain: &str,
    button: bool,
) -> quark_vm::VmResult<Vec<(usize, quark_spec::vm::VmCommand)>> {
    let dom = match domain.to_ascii_lowercase().as_str() {
        "fp" | "firstplay" => VmDomain::FirstPlay,
        "vmgm" => VmDomain::Vmgm,
        "vtsm" => VmDomain::Vtsm,
        "vtst" | "title" => VmDomain::VtsTitle,
        other => {
            return Err(quark_vm::VmError::InvalidInstruction(format!(
                "unknown VM domain `{other}`"
            )));
        }
    };
    let normalized;
    let source = if button {
        normalized = quark_project::button_qvm_source(source);
        normalized.as_str()
    } else {
        source
    };
    compile_script_mapped(source, dom).and_then(|mut cmds| {
        if button && cmds.len() > 1 {
            return Err(quark_vm::VmError::CompileError {
                line: cmds[1].0,
                message: "A menu button can contain only one DVD instruction.".into(),
            });
        }
        if button && cmds.is_empty() {
            cmds.push((1, quark_spec::vm::VmCommand::NOP));
        }
        Ok(cmds)
    })
}

pub(crate) fn script_report(
    source: &str,
    domain: &str,
    button: bool,
    diagnostics: bool,
) -> Result<String, String> {
    let compiled = mapped_commands(source, domain, button);
    let mut w = JsonWriter::new();
    let cmds = match compiled {
        Ok(cmds) => cmds,
        Err(quark_vm::VmError::CompileError { line, message }) if diagnostics => {
            w.object(|o| {
                o.field_array("commands", |_| {});
                o.field_object("diagnostic", |d| {
                    d.field("line", line);
                    d.field("message", message.as_str());
                });
            });
            return Ok(w.finish());
        }
        Err(e) => return Err(e.to_string()),
    };
    w.object(|o| {
        o.field_array("commands", |a| {
            for (i, &(source_line, cmd)) in cmds.iter().enumerate() {
                let hex = format!(
                    "{:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X}",
                    cmd.0[0], cmd.0[1], cmd.0[2], cmd.0[3], cmd.0[4], cmd.0[5], cmd.0[6], cmd.0[7]
                );
                let disasm = disasm_cmd(cmd);
                a.elem_object(|co| {
                    co.field("line", i + 1);
                    co.field("sourceLine", source_line);
                    if let Ok(inst) = decode(cmd)
                        && let Some((kind, number, part, vts)) = destination(inst)
                    {
                        co.field_object("target", |t| {
                            t.field("kind", kind);
                            t.field("number", number);
                            t.field("part", part);
                            t.field("vts", vts);
                        });
                    }
                    co.field("hex", hex.as_str());
                    co.field("disasm", disasm.as_str());
                });
            }
        });
    });
    Ok(w.finish())
}

// Decode the emitted word so losslessly imported and conditional commands use
// exactly the same address space as hand-written QVM.
fn destination(inst: Instruction) -> Option<(&'static str, u16, u16, u8)> {
    let address = match inst {
        Instruction::JumpCall { op, .. } => match op {
            JumpCallOp::JumpTt(n) => ("title", u16::from(n), 1, 0),
            JumpCallOp::JumpVtsTt(n) => ("vtsTitle", u16::from(n), 1, 0),
            JumpCallOp::JumpVtsPtt { ttn, pttn } => ("vtsTitle", u16::from(ttn), pttn, 0),
            JumpCallOp::JumpSsVmgmPgc(n) | JumpCallOp::CallSsVmgmPgc { pgcn: n, .. } => {
                ("vmgmPgc", n, 0, 0)
            }
            JumpCallOp::JumpSsVmgmMenu(n) | JumpCallOp::CallSsVmgmMenu { menu_id: n, .. } => {
                ("vmgmEntry", u16::from(n), 0, 0)
            }
            JumpCallOp::JumpSsVtsm { vts, menu_id, ttn } => {
                ("vtsEntry", u16::from(menu_id), u16::from(ttn), vts)
            }
            JumpCallOp::CallSsVtsmMenu { menu_id, .. } => ("vtsEntry", u16::from(menu_id), 0, 0),
            _ => return None,
        },
        Instruction::Link { link, .. }
        | Instruction::Set {
            link: Some(link), ..
        }
        | Instruction::SetSystem {
            link: Some(link), ..
        } => match link {
            LinkOp::Pgn { pgn, .. } => ("program", u16::from(pgn), 0, 0),
            LinkOp::Pttn { pttn, .. } => ("chapter", pttn, 0, 0),
            LinkOp::Pgcn(n) => ("pgc", n, 0, 0),
            LinkOp::Cn { cn, .. } => ("cell", u16::from(cn), 0, 0),
            LinkOp::Sub {
                op: LinkSubOp::LinkTopPg | LinkSubOp::LinkNextPg | LinkSubOp::LinkPrevPg,
                ..
            } => ("relativeProgram", 0, 0, 0),
            LinkOp::Sub { .. } => return None,
        },
        _ => return None,
    };
    Some(address)
}

/// Stateful interactive VM debugger session held by the Tauri backend.
#[derive(Debug)]
pub struct StudioVmSession {
    position: u64,
    sim: VmSimulator,
}

/// The editor exposes the first active bank. Locate it from the cell extents of
/// each physical menu PGC, including menus whose first VOBU has no buttons.
fn collect_highlights(
    src: &mut DiscSource,
    vts: u8,
    menus: Option<&PgciUt>,
    admap: Option<&VobuAddrMap>,
    pages: &mut BTreeMap<(u8, u16, u8), Hli>,
) -> Result<(), String> {
    let Some(unit) = menus.and_then(|ut| ut.units.first()) else {
        return Ok(());
    };
    let names = [if vts == 0 {
        "VIDEO_TS.VOB".into()
    } else {
        format!("VTS_{vts:02}_0.VOB")
    }];
    let mut cells: BTreeMap<(u32, u32), Option<Hli>> = BTreeMap::new();
    for (pg, entry) in unit.pgcit.entries.iter().enumerate() {
        for (idx, cell) in entry.pgc.cell_playback.iter().enumerate() {
            let first = cell.first_sector;
            let last = cell.last_sector;
            let slot = cells.entry((first, last));
            let hli = match slot {
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::btree_map::Entry::Vacant(e) => {
                    let map = admap.map_or(&[][..], |m| m.vobu_start_sectors.as_slice());
                    let start = map.partition_point(|s| *s <= first);
                    let mut found = None;
                    for sector in std::iter::once(first)
                        .chain(map[start..].iter().copied().take_while(|&s| s <= last))
                    {
                        let pack = src
                            .read_vob_sector(&names, sector)
                            .map_err(|e| format!("{} sector {sector}: {e}", names[0]))?;
                        if let Ok(nav) = NavPack::parse(&pack) {
                            let hli = nav.pci.hli;
                            if hli.gi.hli_ss != 0 && !hli.button_group(0).is_empty() {
                                found = Some(hli);
                                break;
                            }
                        }
                    }
                    e.insert(found)
                }
            };
            if let Some(hli) = hli {
                pages.insert((vts, (pg + 1) as u16, (idx + 1) as u8), hli.clone());
            }
        }
    }
    Ok(())
}

fn next_player_position() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

impl StudioVmSession {
    pub(crate) fn step_into_highlight(
        &self,
        project: quark_project::QuarkProject,
        position: u64,
    ) -> Result<crate::source_debug::SourceDebug, String> {
        if position != self.position {
            return Err("The player has moved. Select the current highlight again.".into());
        }
        crate::source_debug::SourceDebug::from_player(project, &self.sim)
    }

    pub fn advance_menu(&mut self) -> Result<String, String> {
        if !matches!(self.sim.status, PlayerStatus::MenuWaiting { .. })
            || self.sim.has_menu_buttons()
        {
            return Err("Advance menu playback requires a menu waiting without buttons.".into());
        }
        self.position = next_player_position();
        self.sim.advance_playback().map_err(|e| e.to_string())?;
        Ok(self.snapshot_json())
    }
    pub(crate) fn registers(&self) -> quark_vm::registers::Registers {
        self.sim.registers.clone()
    }

    fn load(path: &Path) -> Result<Self, String> {
        let mut src = DiscSource::open(path).map_err(|e| e.to_string())?;
        let vmg = src.read_vmg_ifo()?;
        let mut pages = BTreeMap::new();
        collect_highlights(
            &mut src,
            0,
            vmg.vmgm_pgci_ut.as_ref(),
            vmg.vmgm_vobu_admap.as_ref(),
            &mut pages,
        )?;
        let mut vts_list = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
        for n in 1..=vmg.nr_of_title_sets {
            let vts = src.read_vts_ifo(n)?;
            collect_highlights(
                &mut src,
                u8::try_from(n).map_err(|e| e.to_string())?,
                vts.vtsm_pgci_ut.as_ref(),
                vts.vtsm_vobu_admap.as_ref(),
                &mut pages,
            )?;
            vts_list.push(vts);
        }
        let disc = DiscImage {
            vmg,
            vts_list,
            vmgm_hli: None,
            vtsm_hlis: vec![],
        };
        Ok(Self {
            position: next_player_position(),
            sim: VmSimulator::with_menu_highlights(disc, pages),
        })
    }

    pub fn load_and_boot(path: &Path) -> Result<Self, String> {
        let mut session = Self::load(path)?;
        session.sim.boot().map_err(|e| e.to_string())?;
        Ok(session)
    }

    pub fn test_title_end(path: &Path, vts: u8, title: u8) -> Result<String, String> {
        let mut session = Self::load(path)?;
        session
            .sim
            .test_title_ending(vts, title)
            .map_err(|e| e.to_string())?;
        Ok(session.snapshot_json())
    }

    pub fn test_button(path: &Path, vts: u8, pgcn: u16, id: u8) -> Result<String, String> {
        let mut session = Self::load(path)?;
        let sim = &mut session.sim;
        sim.start_menu(vts, pgcn).map_err(|e| e.to_string())?;
        let domain = if vts == 0 {
            VmDomain::Vmgm
        } else {
            VmDomain::Vtsm
        };
        if sim.domain != domain
            || sim.current_pgcn != pgcn
            || (vts != 0 && sim.current_vts != vts)
            || !matches!(sim.status, PlayerStatus::MenuWaiting { .. })
        {
            return Err(
                "The entry script redirected playback before this menu accepted input.".into(),
            );
        }
        sim.activate_numbered_button(id)
            .map_err(|e| e.to_string())?;
        Ok(session.snapshot_json())
    }

    pub fn press_dir(&mut self, dir: &str) -> Result<String, String> {
        let d = match dir.to_ascii_lowercase().as_str() {
            "up" => RemoteDir::Up,
            "down" => RemoteDir::Down,
            "left" => RemoteDir::Left,
            "right" => RemoteDir::Right,
            other => return Err(format!("unknown direction `{other}`")),
        };
        self.position = next_player_position();
        self.sim.press_direction(d).map_err(|e| e.to_string())?;
        Ok(self.snapshot_json())
    }

    pub fn activate(&mut self) -> Result<String, String> {
        self.position = next_player_position();
        self.sim.activate_button().map_err(|e| e.to_string())?;
        Ok(self.snapshot_json())
    }

    pub fn finish_title(&mut self) -> Result<String, String> {
        self.position = next_player_position();
        self.sim
            .finish_title_playback()
            .map_err(|e| e.to_string())?;
        Ok(self.snapshot_json())
    }

    pub fn route_action(&mut self, action: &str) -> Result<String, String> {
        self.sim.trace.clear();
        match action {
            "finish" => {
                self.sim.advance_playback().map_err(|e| e.to_string())?;
                Ok(self.snapshot_json())
            }
            _ if !matches!(self.sim.status, PlayerStatus::MenuWaiting { .. }) => {
                Err("The remote action needs an interactive menu.".into())
            }
            "activate" => self.activate(),
            _ => self.press_dir(action),
        }
    }

    pub fn snapshot_json(&self) -> String {
        let domain_s = format!("{:?}", self.sim.domain);
        let mut w = JsonWriter::new();
        w.object(|o| {
            o.field("domain", domain_s.as_str());
            o.field("playerPosition", self.position);
            o.field_object("status", |so| match self.sim.status {
                PlayerStatus::Stopped => {
                    so.field("kind", "stopped");
                }
                PlayerStatus::MenuWaiting {
                    vts_nr,
                    pgcn,
                    button,
                } => {
                    so.field("kind", "menu");
                    so.field("cell", self.sim.current_cell);
                    so.field("vts", vts_nr);
                    so.field("pgcn", pgcn);
                    so.field("button", button);
                }
                PlayerStatus::PlayingTitle {
                    vts_nr,
                    title_nr,
                    pgcn,
                    cell,
                } => {
                    so.field("kind", "title");
                    so.field("vts", vts_nr);
                    so.field("title", title_nr);
                    so.field("pgcn", pgcn);
                    so.field("cell", cell);
                }
            });
            if let PlayerStatus::PlayingTitle { vts_nr, pgcn, .. } = self.sim.status
                && let Some(vts) = self.sim.disc.vts_list.get(usize::from(vts_nr) - 1)
                && let Some(entry) = vts.pgcit.entries.get(usize::from(pgcn) - 1)
            {
                let pgc = &entry.pgc;
                // SPRMs select logical tracks. A missing selection falls back to
                // the first enabled logical slot in this PGC.
                let enabled_audio =
                    |i: &usize| pgc.audio_control.get(*i).is_some_and(|c| c & 0x8000 != 0);
                let enabled_sub = |i: &usize| {
                    pgc.subp_control
                        .get(*i)
                        .is_some_and(|c| c & 0x8000_0000 != 0)
                };
                let audio = Some(usize::from(self.sim.sprm[1]))
                    .filter(enabled_audio)
                    .or_else(|| (0..8).find(enabled_audio));
                let sub = Some(usize::from(self.sim.sprm[2] & !0x40))
                    .filter(enabled_sub)
                    .or_else(|| (0..32).find(enabled_sub));
                o.field_object("streams", |s| {
                    if let Some(i) = audio {
                        s.field("audioSlot", i);
                        if let Some(a) = vts.vts_audio_attrs.get(i).filter(|a| {
                            a.language_present
                                && a.language_code.iter().all(u8::is_ascii_alphabetic)
                        }) {
                            s.field(
                                "audioLanguage",
                                String::from_utf8_lossy(&a.language_code).as_ref(),
                            );
                        }
                    }
                    if let Some(i) = sub {
                        s.field("subtitleSlot", i);
                        if let Some(a) = vts.vts_subp_attrs.get(i).filter(|a| {
                            a.language_present
                                && a.language_code.iter().all(u8::is_ascii_alphabetic)
                        }) {
                            s.field(
                                "subtitleLanguage",
                                String::from_utf8_lossy(&a.language_code).as_ref(),
                            );
                        }
                    }
                    s.field("subtitleOn", sub.is_some() && self.sim.sprm[2] & 0x40 != 0);
                });
            }
            o.field("hasButtons", self.sim.has_menu_buttons());
            o.field("highlightedButton", self.sim.highlighted_button());
            o.field("gprm", &self.sim.gprm[..]);
            o.field("sprm", &self.sim.sprm[..]);
            o.field("trace", &self.sim.trace);
        });
        w.finish()
    }
}

#[cfg(test)]
mod script_tests {
    use super::*;

    #[test]
    fn highlighted_alternate_bank_preserves_the_live_cell_registers_and_resume_point() {
        use quark_ifo::pgc_layout::PgcLayout;
        use quark_json::parse_json;
        use quark_mux::{MenuHighlight, VobuTiming};
        use quark_project::{QuarkProject, menu_navigation};
        use quark_spec::types::VideoStandard;
        use quark_vm::sim::ResumeState;

        let dir = std::env::temp_dir().join(format!("quark_highlight_test_{}", std::process::id()));
        quark_fixtures::write_synthetic_disc(&dir, VideoStandard::Ntsc).unwrap();
        let mut session = StudioVmSession::load_and_boot(&dir).unwrap();
        let mut project = QuarkProject::default();
        let primary = menu_navigation(&project.menus[0], VmDomain::Vtsm)
            .unwrap()
            .1
            .unwrap();
        let mut alternate = primary.clone();
        alternate.buttons[0].command = mapped_commands("rsm;", "vtsm", true).unwrap()[0].1;
        let mut pgc = session.sim.disc.vts_list[0]
            .vtsm_pgci_ut
            .as_ref()
            .unwrap()
            .units[0]
            .pgcit
            .entries[0]
            .pgc
            .clone();
        pgc.cell_playback.resize(2, pgc.cell_playback[0]);
        pgc.cell_position.resize(2, pgc.cell_position[0]);
        pgc.program_map = vec![1, 2];
        // The final NAV of the first still cell has the same GOP count as the
        // first NAV of the next cell, just as on Love Hina's setup menu.
        let layout = PgcLayout {
            pgc,
            cell_start_gops: vec![0, 1],
            timing: vec![(0, 1), (1, 1), (1, 2)]
                .into_iter()
                .map(|(gop, cell)| VobuTiming {
                    gop,
                    cell,
                    ticks: 3003,
                })
                .collect(),
            highlights: vec![
                (0, primary.clone()),
                (1, primary.clone()),
                (1, alternate.clone()),
            ]
            .into_iter()
            .map(|(gop, hli)| MenuHighlight {
                gop,
                source_ptm: 0,
                hli,
            })
            .collect(),
            audio_attrs: vec![],
            subp_attrs: vec![],
        };
        let path = dir.join("setup.qmn");
        std::fs::write(&path, layout.serialize().unwrap()).unwrap();
        project.menus[0].navigation_path = path.to_str().unwrap().into();
        let pages = BTreeMap::from([((1, 1, 1), primary), ((1, 1, 2), alternate)]);
        session.sim = VmSimulator::with_menu_highlights(session.sim.disc.clone(), pages);
        session.sim.start_menu(1, 1).unwrap();
        session.sim.current_cell = 2;
        session.sim.gprm[13] = 901;
        session.sim.sprm[8] = 1 << 10;
        session.sim.resume_state = Some(ResumeState {
            vts_nr: 1,
            pgcn: 1,
            cell: 1,
            sprm: [1, 1, 1, 1, 2048],
        });
        let before = parse_json(&session.snapshot_json()).unwrap();
        let mut mismatch = project.clone();
        mismatch.menus[0].navigation_path.clear();
        assert!(
            session
                .step_into_highlight(mismatch, session.position)
                .is_err()
        );
        let position = session.position;
        let mut run = session
            .step_into_highlight(project.clone(), position)
            .unwrap();
        let ready = parse_json(&run.ready()).unwrap();
        for field in ["gprm", "sprm"] {
            assert_eq!(ready.get(field), before.get(field));
        }
        let key = ready.get("listing").unwrap().get_str("key").unwrap();
        assert!(key.starts_with("bank:") && key.ends_with(":2:1"));
        let points = BTreeMap::from([(key.into(), vec![1])]);
        let paused = parse_json(&run.run(false, &[], &points, 0).unwrap()).unwrap();
        assert_eq!(paused.get_str("reason"), Some("Breakpoint at line 1"));
        assert_eq!(paused.get_u64("steps"), Some(0));
        let stepped = parse_json(&run.run(true, &[], &points, 0).unwrap()).unwrap();
        assert!(
            stepped
                .get_str("reason")
                .unwrap()
                .contains("title 1 · chapter 1")
        );
        assert_eq!(parse_json(&session.snapshot_json()).unwrap(), before);
        let playback = parse_json(&session.activate().unwrap()).unwrap();
        for field in ["gprm", "sprm"] {
            assert_eq!(stepped.get(field), playback.get(field));
        }
        assert!(
            session
                .step_into_highlight(project.clone(), position)
                .is_err()
        );
        assert!(
            session
                .step_into_highlight(project, session.position)
                .is_err()
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn compiled_lines_targets_and_button_errors_follow_emitted_instructions() {
        let report = |s, button| {
            quark_json::parse_json(&script_report(s, "vtsm", button, true).unwrap()).unwrap()
        };
        let result = report(
            "// Setup\nlet key = g0;\nstart:\ndvd_command(5106008180000003);\nlink_pgcn(7);",
            false,
        );
        let commands = result.get("commands").unwrap().as_array().unwrap();
        assert_eq!(commands[0].get_u64("sourceLine"), Some(4));
        assert_eq!(commands[0].get_str("hex"), Some("51 06 00 81 80 00 00 03"));
        let target = commands[0].get("target").unwrap();
        assert_eq!(target.get_str("kind"), Some("program"));
        assert_eq!(target.get_u64("number"), Some(3));
        assert_eq!(commands[1].get_u64("line"), Some(2));
        assert_eq!(commands[1].get_u64("sourceLine"), Some(5));
        let invalid = report("nop;\n// comment\nexit;", true);
        assert_eq!(invalid.get("diagnostic").unwrap().get_u64("line"), Some(3));
        assert_eq!(
            report("JumpVTS_TT 1", true)
                .get("commands")
                .unwrap()
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
}
