//! DVD-VM 64-bit bytecode → DVD-Script (`.qvm`) decompiler.
//!
//! Decompiles raw `VmCommand` lists extracted from external `VIDEO_TS` folders or `.iso`
//! images into readable, label-annotated, re-compilable `.qvm` source code.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use quark_spec::vm::VmCommand;

use crate::isa::{Instruction, JumpCallOp, LinkOp, LinkSubOp, Operand, SetOp, SetSystemOp, decode};

/// Decompiles a slice of 64-bit `VmCommand`s into clean, re-compilable DVD-Script (`.qvm`).
pub fn decompile_to_qvm(cmds: &[VmCommand], header_comment: Option<&str>) -> String {
    let mut out = String::new();
    if let Some(hdr) = header_comment {
        let _ = writeln!(out, "// {hdr}");
    }
    if cmds.is_empty() {
        out.push_str("// (no commands)\n");
        return out;
    }

    // Pass 1: collect all 1-based Goto/SetTmpPml target lines so we can emit clean labels
    let mut goto_targets: BTreeSet<u8> = BTreeSet::new();
    for &raw in cmds {
        if let Ok(Instruction::Goto { line, .. } | Instruction::SetTmpPml { line, .. }) =
            decode(raw)
            && line >= 1
            && usize::from(line) <= cmds.len()
        {
            goto_targets.insert(line);
        }
    }

    // Pass 2: emit labels and `.qvm` statements
    for (idx, &raw) in cmds.iter().enumerate() {
        let line_no = (idx + 1) as u8;
        if goto_targets.contains(&line_no) {
            let _ = writeln!(out, "line_{line_no:02}:");
        }
        let instruction = decode(raw).ok();
        let statement = instruction.map(|inst| format_instruction_qvm(inst, cmds.len()));
        if let (Some(inst), Some(stmt)) = (instruction, &statement)
            && roundtrips(stmt, inst, raw, cmds.len())
        {
            let _ = writeln!(out, "{stmt}");
        } else {
            let note = statement
                .as_deref()
                .unwrap_or("unrecognized instruction")
                .trim_start_matches("// ");
            let _ = writeln!(
                out,
                "dvd_command({:016X}); // {note}",
                u64::from_be_bytes(raw.0)
            );
        }
    }
    out
}

// Formatting can be lossy for compound instructions and reserved operand bits. Emit
// the readable form only when compiling it yields exactly this one instruction.
fn roundtrips(stmt: &str, inst: Instruction, raw: VmCommand, lines: usize) -> bool {
    use crate::VmDomain::{FirstPlay, Vmgm, VtsTitle, Vtsm};
    if let Instruction::Goto { line, .. } | Instruction::SetTmpPml { line, .. } = inst {
        // Labels resolve in the enclosing command table.
        return line != 0 && usize::from(line) <= lines && crate::isa::encode(inst) == Ok(raw);
    }
    [FirstPlay, Vmgm, Vtsm, VtsTitle]
        .into_iter()
        .any(|domain| crate::script::compile_script(stmt, domain).is_ok_and(|cmds| cmds == [raw]))
}

fn format_cond_prefix(cond: Option<crate::isa::Condition>) -> String {
    match cond {
        Some(c) => format!("if ({} {} {}) ", c.lhs, c.op, c.rhs),
        None => String::new(),
    }
}

fn format_link_qvm(link: LinkOp) -> String {
    match link {
        LinkOp::Pgcn(p) => format!("link_pgcn({p})"),
        LinkOp::Cn { cn, button } => {
            if button > 0 {
                format!("link_cn({cn}, {button})")
            } else {
                format!("link_cn({cn})")
            }
        }
        LinkOp::Pgn { pgn, button } => {
            if button > 0 {
                format!("link_pgn({pgn}, {button})")
            } else {
                format!("link_pgn({pgn})")
            }
        }
        LinkOp::Pttn { pttn, button } => {
            if button > 0 {
                format!("link_ptt({pttn}, {button})")
            } else {
                format!("link_ptt({pttn})")
            }
        }
        LinkOp::Sub { op, button } => {
            let name = match op {
                LinkSubOp::Nop => "link_nolink",
                LinkSubOp::LinkTopCell => "link_top_c",
                LinkSubOp::LinkNextCell => "link_next_c",
                LinkSubOp::LinkPrevCell => "link_prev_c",
                LinkSubOp::LinkTopPg => "link_top_pg",
                LinkSubOp::LinkNextPg => "link_next_pg",
                LinkSubOp::LinkPrevPg => "link_prev_pg",
                LinkSubOp::LinkTopPgc => "link_top_pgc",
                LinkSubOp::LinkNextPgc => "link_next_pgc",
                LinkSubOp::LinkPrevPgc => "link_prev_pgc",
                LinkSubOp::LinkGoUpPgc => "link_goup_pgc",
                LinkSubOp::LinkTailPgc => "link_tail_pgc",
                LinkSubOp::Rsm => "rsm",
            };
            if button > 0 {
                format!("{name}({button})")
            } else {
                name.to_string()
            }
        }
    }
}

fn format_stn_qvm(audio: Option<Operand>, subp: Option<Operand>, angle: Option<Operand>) -> String {
    match (audio, subp, angle) {
        (Some(a), None, None) => format!("set_audio({a})"),
        (None, Some(Operand::Imm(s)), None) => {
            let on = if (s & 0x40) != 0 { "on" } else { "off" };
            format!("set_subp({}, {on})", s & 0x3F)
        }
        (None, Some(Operand::Reg(r)), None) => format!("set_subp({r})"),
        (None, None, Some(n)) => format!("set_angle({n})"),
        _ => {
            let mut parts = Vec::new();
            if let Some(a) = audio {
                parts.push(format!("audio={a}"));
            }
            if let Some(s) = subp {
                match s {
                    Operand::Imm(v) => {
                        let on = if (v & 0x40) != 0 { "on" } else { "off" };
                        parts.push(format!("subp={}:{on}", v & 0x3F));
                    }
                    Operand::Reg(r) => parts.push(format!("subp={r}")),
                }
            }
            if let Some(n) = angle {
                parts.push(format!("angle={n}"));
            }
            format!("set_stn({})", parts.join(", "))
        }
    }
}

fn format_instruction_qvm(inst: Instruction, total_lines: usize) -> String {
    match inst {
        Instruction::Nop => "nop;".to_string(),
        Instruction::Goto { line, cond } => {
            let pfx = format_cond_prefix(cond);
            if line >= 1 && usize::from(line) <= total_lines {
                format!("{pfx}goto line_{line:02};")
            } else {
                format!("{pfx}goto line_{line:02}; // out-of-range target")
            }
        }
        Instruction::Break { cond } => format!("{}break;", format_cond_prefix(cond)),
        Instruction::SetTmpPml { level, line, cond } => {
            let pfx = format_cond_prefix(cond);
            if line >= 1 && usize::from(line) <= total_lines {
                format!("{pfx}set_tmp_pml({level}, line_{line:02});")
            } else {
                format!("{pfx}set_tmp_pml({level}, line_{line:02}); // out-of-range target")
            }
        }
        Instruction::Link { link, cond } => {
            format!("{}{};", format_cond_prefix(cond), format_link_qvm(link))
        }
        Instruction::JumpCall { op, cond } => {
            let pfx = format_cond_prefix(cond);
            match op {
                JumpCallOp::Exit => format!("{pfx}exit;"),
                JumpCallOp::JumpTt(tt) => format!("{pfx}jump_tt({tt});"),
                JumpCallOp::JumpVtsTt(tt) => format!("{pfx}jump_vts_tt({tt});"),
                JumpCallOp::JumpVtsPtt { ttn, pttn } => {
                    format!("{pfx}jump_vts_ptt({ttn}, {pttn});")
                }
                JumpCallOp::JumpSsFp => format!("{pfx}jump_ss_fp;"),
                JumpCallOp::JumpSsVmgmMenu(m) => format!("{pfx}jump_ss_vmgm({m});"),
                JumpCallOp::JumpSsVmgmPgc(p) => format!("{pfx}jump_ss_vmgm_pgc({p});"),
                JumpCallOp::JumpSsVtsm { vts, ttn, menu_id } => {
                    format!("{pfx}jump_ss_vtsm({vts}, {ttn}, {menu_id});")
                }
                JumpCallOp::CallSsFp { rsm_cell } => {
                    if rsm_cell == 0 {
                        format!("{pfx}call_ss_fp;")
                    } else {
                        format!("{pfx}call_ss_fp({rsm_cell});")
                    }
                }
                JumpCallOp::CallSsVmgmMenu { menu_id, rsm_cell } => {
                    format!("{pfx}call_ss_vmgm({menu_id}, {rsm_cell});")
                }
                JumpCallOp::CallSsVmgmPgc { pgcn, rsm_cell } => {
                    format!("{pfx}call_ss_vmgm_pgc({pgcn}, {rsm_cell});")
                }
                JumpCallOp::CallSsVtsmMenu { menu_id, rsm_cell } => {
                    format!("{pfx}call_ss_vtsm({menu_id}, {rsm_cell});")
                }
            }
        }
        Instruction::SetSystem { op, cond, link } => {
            let pfx = format_cond_prefix(cond);
            let link_sfx = link.map_or_else(String::new, |l| format!(" -> {}", format_link_qvm(l)));
            let body = match op {
                SetSystemOp::SetHlBtn(Operand::Imm(v)) => format!("set_hl_btn({})", v >> 10),
                SetSystemOp::SetHlBtn(Operand::Reg(r)) => format!("set_hl_btn({r})"),
                SetSystemOp::SetStn { audio, subp, angle } => format_stn_qvm(audio, subp, angle),
                SetSystemOp::SetNvtTimer { seconds, pgcn } => {
                    format!("set_nvt_timer({seconds}, {pgcn})")
                }
                SetSystemOp::SetGprmMode {
                    dst_gprm,
                    src,
                    counter_mode,
                } => {
                    let mode = if counter_mode { "counter" } else { "register" };
                    format!("set_gprm_mode(g{dst_gprm}, {src}, {mode})")
                }
                SetSystemOp::SetAmxmd(val) => format!("set_amxmd({val})"),
            };
            format!("{pfx}{body}{link_sfx};")
        }
        Instruction::Set {
            dst_gprm,
            op,
            src,
            cond,
            link,
        } => {
            let pfx = format_cond_prefix(cond);
            let link_sfx = link.map_or_else(String::new, |l| format!(" -> {}", format_link_qvm(l)));
            let body = match op {
                SetOp::Mov => format!("g{dst_gprm} = {src}"),
                SetOp::Swp => format!("g{dst_gprm} <-> {src}"),
                SetOp::Add => format!("g{dst_gprm} += {src}"),
                SetOp::Sub => format!("g{dst_gprm} -= {src}"),
                SetOp::Mul => format!("g{dst_gprm} *= {src}"),
                SetOp::Div => format!("g{dst_gprm} /= {src}"),
                SetOp::Mod => format!("g{dst_gprm} %= {src}"),
                SetOp::Rnd => format!("g{dst_gprm} = rnd({src})"),
                SetOp::And => format!("g{dst_gprm} &= {src}"),
                SetOp::Or => format!("g{dst_gprm} |= {src}"),
                SetOp::Xor => format!("g{dst_gprm} ^= {src}"),
            };
            format!("{pfx}{body}{link_sfx};")
        }
    }
}
