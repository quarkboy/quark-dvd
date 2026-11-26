//! DVD-Script compiler and interactive VM debugger session for Quark Studio.

use std::path::Path;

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

impl StudioVmSession {
    pub fn load_and_boot(path: &Path) -> Result<Self, String> {
        let mut src = DiscSource::open(path).map_err(|e| e.to_string())?;
        let vmg = src.read_vmg_ifo()?;
        let vmgm_hli = src.first_hli("VIDEO_TS.VOB");
        let mut vts_list = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
        let mut vtsm_hlis = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
        for vts_nr in 1..=vmg.nr_of_title_sets {
            let vts = src.read_vts_ifo(vts_nr)?;
            let hli = src.first_hli(&format!("VTS_{vts_nr:02}_0.VOB"));
            vts_list.push(vts);
            vtsm_hlis.push(hli);
        }
        let disc = DiscImage {
            vmg,
            vts_list,
            vmgm_hli,
            vtsm_hlis,
        };
        let mut sim = VmSimulator::new(disc);
        sim.boot().map_err(|e| e.to_string())?;
        Ok(Self { sim })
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
