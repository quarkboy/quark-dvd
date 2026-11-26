//! DVD-Script compiler and interactive VM debugger session for Quark Studio.

use std::collections::BTreeMap;
use std::path::Path;

use quark_spec::ifo::{PgciUt, VobuAddrMap};
use quark_spec::vob::{Hli, NavPack};

use quark_fs::DiscSource;
use quark_json::JsonWriter;
use quark_vm::VmDomain;
use quark_vm::script::compile_script;
use quark_vm::sim::{DiscImage, PlayerStatus, RemoteDir, VmSimulator};

use crate::util::disasm_cmd;

/// Compiles DVD-Script source for `domain` (`"fp"`, `"vmgm"`, `"vtsm"`, `"vtst"`) into JSON bytecode.
pub fn compile_script_json(source: &str, domain: &str) -> Result<String, String> {
    let dom = match domain.to_ascii_lowercase().as_str() {
        "fp" | "firstplay" => VmDomain::FirstPlay,
        "vmgm" => VmDomain::Vmgm,
        "vtsm" => VmDomain::Vtsm,
        "vtst" | "title" => VmDomain::VtsTitle,
        other => return Err(format!("unknown VM domain `{other}`")),
    };
    let cmds = compile_script(source, dom).map_err(|e| e.to_string())?;
    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field_array("commands", |a| {
            for (i, &cmd) in cmds.iter().enumerate() {
                let hex = format!(
                    "{:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X} {:02X}",
                    cmd.0[0], cmd.0[1], cmd.0[2], cmd.0[3], cmd.0[4], cmd.0[5], cmd.0[6], cmd.0[7]
                );
                let disasm = disasm_cmd(cmd);
                a.elem_object(|co| {
                    co.field("line", i + 1);
                    co.field("hex", hex.as_str());
                    co.field("disasm", disasm.as_str());
                });
            }
        });
    });
    Ok(w.finish())
}

/// Stateful interactive VM debugger session held by the Tauri backend.
#[derive(Debug)]
pub struct StudioVmSession {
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

impl StudioVmSession {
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
            sim: VmSimulator::with_menu_highlights(disc, pages),
        })
    }

    pub fn load_and_boot(path: &Path) -> Result<Self, String> {
        let mut session = Self::load(path)?;
        session.sim.boot().map_err(|e| e.to_string())?;
        Ok(session)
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
        self.sim.press_direction(d).map_err(|e| e.to_string())?;
        Ok(self.snapshot_json())
    }

    pub fn activate(&mut self) -> Result<String, String> {
        self.sim.activate_button().map_err(|e| e.to_string())?;
        Ok(self.snapshot_json())
    }

    pub fn finish_title(&mut self) -> Result<String, String> {
        self.sim
            .finish_title_playback()
            .map_err(|e| e.to_string())?;
        Ok(self.snapshot_json())
    }

    pub fn snapshot_json(&self) -> String {
        let domain_s = format!("{:?}", self.sim.domain);
        let mut w = JsonWriter::new();
        w.object(|o| {
            o.field("domain", domain_s.as_str());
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
            o.field("highlightedButton", self.sim.highlighted_button());
            o.field("gprm", &self.sim.gprm[..]);
            o.field("sprm", &self.sim.sprm[..]);
            o.field("trace", &self.sim.trace);
        });
        w.finish()
    }
}
