//! PGC navigation graph extraction (all domains, VM commands, decompiled QVM, and HLI button edges).

use std::collections::BTreeSet;
use std::path::Path;

use quark_fs::DiscSource;
use quark_json::{ArrayWriter, JsonWriter};
use quark_spec::ifo::{PgciUt, VmgIfo, VtsIfo};
use quark_spec::pgc::Pgc;
use quark_spec::vm::VmCommand;
use quark_vm::isa::{Instruction, JumpCallOp, LinkOp};

use crate::util::disasm_cmd;

struct PgcNode<'a> {
    id: String,
    domain: &'static str,
    vts: u8,
    pgcn: u16,
    label: String,
    subtitle: String,
    cells: usize,
    duration: String,
    pgc: &'a Pgc,
}

fn menu_id_name(id: u8) -> &'static str {
    match id {
        2 => "Title Menu",
        3 => "Root Menu",
        4 => "Subp Menu",
        5 => "Audio Menu",
        6 => "Angle Menu",
        7 => "PTT Menu",
        _ => "Menu",
    }
}

fn find_menu_pgcn_in_ut(ut: Option<&PgciUt>, menu_id: u8) -> Option<u16> {
    let lu = ut?.units.first()?;
    for (idx, e) in lu.pgcit.entries.iter().enumerate() {
        if e.is_entry_pgc() && e.menu_id() == menu_id {
            return u16::try_from(idx + 1).ok();
        }
    }
    None
}

fn resolve_vts_title_pgcn(vts: &VtsIfo, vts_ttn: u8) -> u16 {
    vts.ptt_srpt
        .titles
        .get(usize::from(vts_ttn.saturating_sub(1)))
        .and_then(|ptts| ptts.first())
        .map_or(1, |ptt| ptt.pgcn)
}

fn collect_edges_from_cmds(
    from_id: &str,
    cur_domain: &str,
    cur_vts: u8,
    cmds: &[VmCommand],
    vmg: &VmgIfo,
    vts_list: &[VtsIfo],
    edges: &mut BTreeSet<(String, String, String)>,
) {
    for &raw in cmds {
        let Ok(inst) = quark_vm::isa::decode(raw) else {
            continue;
        };
        let label = inst.to_string();
        let target: Option<String> = match inst {
            Instruction::JumpCall { op, .. } => match op {
                JumpCallOp::JumpTt(ttn) => {
                    vmg.titles.get(usize::from(ttn.saturating_sub(1))).map(|t| {
                        let pgcn = vts_list
                            .get(usize::from(t.vts_nr.saturating_sub(1)))
                            .map_or(1, |v| resolve_vts_title_pgcn(v, t.vts_title_nr));
                        format!("VTST:{}:{pgcn}", t.vts_nr)
                    })
                }
                JumpCallOp::JumpVtsTt(vts_ttn) | JumpCallOp::JumpVtsPtt { ttn: vts_ttn, .. } => {
                    let pgcn = vts_list
                        .get(usize::from(cur_vts.saturating_sub(1)))
                        .map_or(1, |v| resolve_vts_title_pgcn(v, vts_ttn));
                    Some(format!("VTST:{cur_vts}:{pgcn}"))
                }
                JumpCallOp::JumpSsFp | JumpCallOp::CallSsFp { .. } => Some("FP".to_string()),
                JumpCallOp::JumpSsVmgmMenu(m) | JumpCallOp::CallSsVmgmMenu { menu_id: m, .. } => {
                    find_menu_pgcn_in_ut(vmg.vmgm_pgci_ut.as_ref(), m).map(|p| format!("VMGM:{p}"))
                }
                JumpCallOp::JumpSsVmgmPgc(p) | JumpCallOp::CallSsVmgmPgc { pgcn: p, .. } => {
                    Some(format!("VMGM:{p}"))
                }
                JumpCallOp::JumpSsVtsm { vts, menu_id, .. } => vts_list
                    .get(usize::from(vts.saturating_sub(1)))
                    .and_then(|v| find_menu_pgcn_in_ut(v.vtsm_pgci_ut.as_ref(), menu_id))
                    .map(|p| format!("VTSM:{vts}:{p}")),
                JumpCallOp::CallSsVtsmMenu { menu_id, .. } => vts_list
                    .get(usize::from(cur_vts.saturating_sub(1)))
                    .and_then(|v| find_menu_pgcn_in_ut(v.vtsm_pgci_ut.as_ref(), menu_id))
                    .map(|p| format!("VTSM:{cur_vts}:{p}")),
                JumpCallOp::Exit => None,
            },
            Instruction::Link {
                link: LinkOp::Pgcn(p),
                ..
            }
            | Instruction::Set {
                link: Some(LinkOp::Pgcn(p)),
                ..
            }
            | Instruction::SetSystem {
                link: Some(LinkOp::Pgcn(p)),
                ..
            } => match cur_domain {
                "VMGM" => Some(format!("VMGM:{p}")),
                "VTSM" => Some(format!("VTSM:{cur_vts}:{p}")),
                "VTST" => Some(format!("VTST:{cur_vts}:{p}")),
                _ => None,
            },
            _ => None,
        };
        if let Some(to_id) = target {
            edges.insert((from_id.to_string(), to_id, label));
        }
    }
}

fn collect_pgc_edges(
    from_id: &str,
    cur_domain: &str,
    cur_vts: u8,
    pgc: &Pgc,
    vmg: &VmgIfo,
    vts_list: &[VtsIfo],
    edges: &mut BTreeSet<(String, String, String)>,
) {
    for slice in [
        &pgc.commands.pre_commands,
        &pgc.commands.post_commands,
        &pgc.commands.cell_commands,
    ] {
        collect_edges_from_cmds(from_id, cur_domain, cur_vts, slice, vmg, vts_list, edges);
    }
}

fn write_pgc_node(a: &mut ArrayWriter<'_>, node: &PgcNode<'_>) {
    let pre: Vec<String> = node
        .pgc
        .commands
        .pre_commands
        .iter()
        .copied()
        .map(disasm_cmd)
        .collect();
    let post: Vec<String> = node
        .pgc
        .commands
        .post_commands
        .iter()
        .copied()
        .map(disasm_cmd)
        .collect();
    let cell: Vec<String> = node
        .pgc
        .commands
        .cell_commands
        .iter()
        .copied()
        .map(disasm_cmd)
        .collect();
    let pre_qvm = quark_vm::decompile::decompile_to_qvm(
        &node.pgc.commands.pre_commands,
        Some(&format!("{} Pre", node.label)),
    );
    let post_qvm = quark_vm::decompile::decompile_to_qvm(
        &node.pgc.commands.post_commands,
        Some(&format!("{} Post", node.label)),
    );

    a.elem_object(|no| {
        no.field("id", node.id.as_str());
        no.field("domain", node.domain);
        no.field("vts", node.vts);
        no.field("pgcn", node.pgcn);
        no.field("label", node.label.as_str());
        no.field("subtitle", node.subtitle.as_str());
        no.field("cells", node.cells);
        if let Some(cell) = node.pgc.cell_playback.first() {
            no.field("firstSector", cell.first_sector);
            no.field("lastSector", cell.last_sector);
        }
        no.field("duration", node.duration.as_str());
        no.field("pre", &pre);
        no.field("post", &post);
        no.field("cell", &cell);
        no.field("preQvm", pre_qvm.as_str());
        no.field("postQvm", post_qvm.as_str());
    });
}

/// Extracts the complete real PGC navigation graph (all domains, PGCs, VM commands, and edges)
/// from either a `VIDEO_TS` directory or an `.iso`/`.img` disc image.
pub fn extract_nav_graph_json(path: &Path) -> Result<String, String> {
    let mut src = DiscSource::open(path).map_err(|e| e.to_string())?;
    let vmg = src.read_vmg_ifo()?;
    let mut vts_list = Vec::with_capacity(usize::from(vmg.nr_of_title_sets));
    for vts_nr in 1..=vmg.nr_of_title_sets {
        vts_list.push(src.read_vts_ifo(vts_nr)?);
    }

    let mut nodes: Vec<PgcNode<'_>> = Vec::new();
    let mut edges: BTreeSet<(String, String, String)> = BTreeSet::new();

    // 1. First-Play PGC (scan both pre and post commands)
    collect_pgc_edges(
        "FP",
        "FP",
        0,
        &vmg.first_play_pgc,
        &vmg,
        &vts_list,
        &mut edges,
    );
    nodes.push(PgcNode {
        id: "FP".to_string(),
        domain: "FP",
        vts: 0,
        pgcn: 0,
        label: "FP_PGC".to_string(),
        subtitle: "First-Play".to_string(),
        cells: 0,
        duration: String::new(),
        pgc: &vmg.first_play_pgc,
    });

    // 2. VMGM PGCs
    let vmgm_hli = src.first_hli("VIDEO_TS.VOB");
    if let Some(ut) = &vmg.vmgm_pgci_ut
        && let Some(lu) = ut.units.first()
    {
        for (idx, entry) in lu.pgcit.entries.iter().enumerate() {
            let Ok(pgcn) = u16::try_from(idx + 1) else {
                break;
            };
            let id = format!("VMGM:{pgcn}");
            collect_pgc_edges(&id, "VMGM", 0, &entry.pgc, &vmg, &vts_list, &mut edges);
            if idx == 0
                && let Some(hli) = &vmgm_hli
            {
                let btn_cmds: Vec<VmCommand> =
                    hli.button_group(0).iter().map(|b| b.command).collect();
                collect_edges_from_cmds(&id, "VMGM", 0, &btn_cmds, &vmg, &vts_list, &mut edges);
            }
            let label = if entry.is_entry_pgc() {
                format!("VMGM {} (PGC {pgcn})", menu_id_name(entry.menu_id()))
            } else {
                format!("VMGM PGC {pgcn}")
            };
            nodes.push(PgcNode {
                id,
                domain: "VMGM",
                vts: 0,
                pgcn,
                label,
                subtitle: format!(
                    "{} cell(s) · {}",
                    entry.pgc.cell_playback.len(),
                    entry.pgc.playback_time
                ),
                cells: entry.pgc.cell_playback.len(),
                duration: entry.pgc.playback_time.to_string(),
                pgc: &entry.pgc,
            });
        }
    }

    // 3. Each VTS: VTSM PGCs + Title PGCs
    for (v_idx, vts) in vts_list.iter().enumerate() {
        let Ok(vts_nr) = u8::try_from(v_idx + 1) else {
            break;
        };
        let vtsm_hli = src.first_hli(&format!("VTS_{vts_nr:02}_0.VOB"));
        if let Some(ut) = &vts.vtsm_pgci_ut
            && let Some(lu) = ut.units.first()
        {
            for (idx, entry) in lu.pgcit.entries.iter().enumerate() {
                let Ok(pgcn) = u16::try_from(idx + 1) else {
                    break;
                };
                let id = format!("VTSM:{vts_nr}:{pgcn}");
                collect_pgc_edges(&id, "VTSM", vts_nr, &entry.pgc, &vmg, &vts_list, &mut edges);
                if idx == 0
                    && let Some(hli) = &vtsm_hli
                {
                    let btn_cmds: Vec<VmCommand> =
                        hli.button_group(0).iter().map(|b| b.command).collect();
                    collect_edges_from_cmds(
                        &id, "VTSM", vts_nr, &btn_cmds, &vmg, &vts_list, &mut edges,
                    );
                }
                let label = if entry.is_entry_pgc() {
                    format!(
                        "VTS_{vts_nr:02} {} (PGC {pgcn})",
                        menu_id_name(entry.menu_id())
                    )
                } else {
                    format!("VTS_{vts_nr:02} VTSM PGC {pgcn}")
                };
                nodes.push(PgcNode {
                    id,
                    domain: "VTSM",
                    vts: vts_nr,
                    pgcn,
                    label,
                    subtitle: format!(
                        "{} cell(s) · {}",
                        entry.pgc.cell_playback.len(),
                        entry.pgc.playback_time
                    ),
                    cells: entry.pgc.cell_playback.len(),
                    duration: entry.pgc.playback_time.to_string(),
                    pgc: &entry.pgc,
                });
            }
        }

        for (idx, entry) in vts.pgcit.entries.iter().enumerate() {
            let Ok(pgcn) = u16::try_from(idx + 1) else {
                break;
            };
            let id = format!("VTST:{vts_nr}:{pgcn}");
            collect_pgc_edges(&id, "VTST", vts_nr, &entry.pgc, &vmg, &vts_list, &mut edges);
            nodes.push(PgcNode {
                id,
                domain: "VTST",
                vts: vts_nr,
                pgcn,
                label: format!("VTS_{vts_nr:02} Title PGC {pgcn}"),
                subtitle: format!(
                    "{} cell(s) · {}",
                    entry.pgc.cell_playback.len(),
                    entry.pgc.playback_time
                ),
                cells: entry.pgc.cell_playback.len(),
                duration: entry.pgc.playback_time.to_string(),
                pgc: &entry.pgc,
            });
        }
    }

    let mut w = JsonWriter::new();
    w.object(|o| {
        o.field("vtsCount", vmg.nr_of_title_sets);
        o.field_array("nodes", |a| {
            for node in &nodes {
                write_pgc_node(a, node);
            }
        });
        o.field_array("edges", |a| {
            for (from, to, label) in &edges {
                a.elem_object(|eo| {
                    eo.field("from", from.as_str());
                    eo.field("to", to.as_str());
                    eo.field("label", label.as_str());
                });
            }
        });
    });
    Ok(w.finish())
}
