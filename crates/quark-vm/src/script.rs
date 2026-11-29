//! DVD-Script (`.qvm`) compiler: compiles human-readable navigation scripts into
//! 64-bit DVD-VM bytecode (`Vec<VmCommand>`) with label resolution and domain legality checks.

use std::collections::HashMap;

use quark_spec::MAX_PGC_COMMANDS;
use quark_spec::vm::VmCommand;

use crate::isa::{
    CompareOp, Condition, Instruction, JumpCallOp, LinkOp, LinkSubOp, Operand, Reg, SetOp,
    SetSystemOp, encode,
};
use crate::{VmDomain, VmError, VmResult};

#[derive(Debug)]
enum PendingInst {
    Ready(Instruction),
    Encoded(VmCommand),
    GotoLabel {
        label: String,
        cond: Option<Condition>,
        line_no: usize,
    },
    SetTmpPmlLabel {
        level: u8,
        label: String,
        cond: Option<Condition>,
        line_no: usize,
    },
}

/// Compiles a DVD-Script source string for a specific `VmDomain` into 64-bit `VmCommand`s.
pub fn compile_script(source: &str, domain: VmDomain) -> VmResult<Vec<VmCommand>> {
    Ok(compile_script_mapped(source, domain)?
        .into_iter()
        .map(|(_, cmd)| cmd)
        .collect())
}

/// Emits the one-based source line together with each on-disc instruction.
pub fn compile_script_mapped(source: &str, domain: VmDomain) -> VmResult<Vec<(usize, VmCommand)>> {
    let mut aliases: HashMap<String, Reg> = HashMap::new();
    let mut labels: HashMap<String, u8> = HashMap::new();
    let mut pending = Vec::new();

    for (idx, raw_line) in source.lines().enumerate() {
        let line_no = idx + 1;
        // Strip comments (`//` or `#`)
        let stripped = raw_line
            .split("//")
            .next()
            .unwrap_or("")
            .split('#')
            .next()
            .unwrap_or("")
            .trim();
        if stripped.is_empty() {
            continue;
        }
        let stmt = stripped.trim_end_matches(';').trim();
        if stmt.is_empty() {
            continue;
        }

        // One on-disc instruction, including compound operations without a script spelling.
        if let Some(hex) = stmt
            .strip_prefix("dvd_command(")
            .and_then(|s| s.strip_suffix(')'))
        {
            let value = (hex.len() == 16 && hex.bytes().all(|c| c.is_ascii_hexdigit()))
                .then(|| u64::from_str_radix(hex, 16).ok())
                .flatten()
                .ok_or_else(|| VmError::CompileError {
                    line: line_no,
                    message: "dvd_command requires exactly 16 hexadecimal digits".into(),
                })?;
            pending.push((
                line_no,
                PendingInst::Encoded(VmCommand(value.to_be_bytes())),
            ));
            continue;
        }

        // Label definition: `my_label:`
        if let Some(label) = stmt.strip_suffix(':') {
            let name = label.trim();
            if name.is_empty() {
                return Err(VmError::CompileError {
                    line: line_no,
                    message: "empty label name".to_string(),
                });
            }
            // DVD-VM Goto line numbers are 1-based!
            labels.insert(name.to_string(), (pending.len() + 1) as u8);
            continue;
        }

        // Register alias: `let visited = g0`
        if let Some(rest) = stmt.strip_prefix("let ") {
            let (name, rhs) = rest.split_once('=').ok_or_else(|| VmError::CompileError {
                line: line_no,
                message: "expected `let <name> = g0..g15`".to_string(),
            })?;
            let reg = parse_reg(rhs.trim(), &aliases, line_no)?;
            aliases.insert(name.trim().to_string(), reg);
            continue;
        }

        // Optional conditional guard: `if (lhs op rhs) <action>`
        let (cond, action) = if let Some(rest) = stmt.strip_prefix("if") {
            let rest = rest.trim_start();
            let rest = rest
                .strip_prefix('(')
                .ok_or_else(|| VmError::CompileError {
                    line: line_no,
                    message: "expected `(` after `if`".to_string(),
                })?;
            let (cond_str, body) = rest.split_once(')').ok_or_else(|| VmError::CompileError {
                line: line_no,
                message: "missing `)` in `if` condition".to_string(),
            })?;
            let cond = parse_condition(cond_str.trim(), &aliases, line_no)?;
            (Some(cond), body.trim())
        } else {
            (None, stmt)
        };

        // Handle `goto <label>` (resolved in pass 2)
        if let Some(target) = action.strip_prefix("goto ") {
            pending.push((
                line_no,
                PendingInst::GotoLabel {
                    label: target.trim().to_string(),
                    cond,
                    line_no,
                },
            ));
            continue;
        }

        // Handle `set_tmp_pml(level, label)` (label resolved in pass 2)
        if let Some(rest) = action.strip_prefix("set_tmp_pml(") {
            let args_str = rest
                .strip_suffix(')')
                .ok_or_else(|| VmError::CompileError {
                    line: line_no,
                    message: format!("missing closing `)` in `{action}`"),
                })?;
            let args: Vec<&str> = args_str.split(',').map(str::trim).collect();
            let level = parse_u8(args.first().copied(), line_no)?;
            if level > 15 {
                return Err(VmError::CompileError {
                    line: line_no,
                    message: format!("set_tmp_pml level {level} out of range (0..=15)"),
                });
            }
            let label = args
                .get(1)
                .copied()
                .filter(|s| !s.is_empty())
                .ok_or_else(|| VmError::CompileError {
                    line: line_no,
                    message: "set_tmp_pml requires (level, label)".to_string(),
                })?;
            pending.push((
                line_no,
                PendingInst::SetTmpPmlLabel {
                    level,
                    label: label.to_string(),
                    cond,
                    line_no,
                },
            ));
            continue;
        }

        let inst = parse_action(action, cond, domain, &aliases, line_no)?;
        pending.push((line_no, PendingInst::Ready(inst)));
    }

    if pending.len() > MAX_PGC_COMMANDS {
        return Err(VmError::CompileError {
            line: 0,
            message: format!(
                "compiled script has {} commands (DVD-Video PGC max is {MAX_PGC_COMMANDS})",
                pending.len()
            ),
        });
    }

    let mut out = Vec::with_capacity(pending.len());
    for (source_line, item) in pending {
        let inst = match item {
            PendingInst::Ready(i) => i,
            PendingInst::Encoded(command) => {
                out.push((source_line, command));
                continue;
            }
            PendingInst::GotoLabel {
                label,
                cond,
                line_no,
            } => {
                let &target_line = labels.get(&label).ok_or_else(|| VmError::CompileError {
                    line: line_no,
                    message: format!("undefined label `{label}`"),
                })?;
                Instruction::Goto {
                    line: target_line,
                    cond,
                }
            }
            PendingInst::SetTmpPmlLabel {
                level,
                label,
                cond,
                line_no,
            } => {
                let &target_line = labels.get(&label).ok_or_else(|| VmError::CompileError {
                    line: line_no,
                    message: format!("undefined label `{label}`"),
                })?;
                Instruction::SetTmpPml {
                    level,
                    line: target_line,
                    cond,
                }
            }
        };
        out.push((
            source_line,
            encode(inst).map_err(|e| VmError::CompileError {
                line: source_line,
                message: e.to_string(),
            })?,
        ));
    }
    Ok(out)
}

fn split_compound_link(action: &str) -> (&str, Option<&str>) {
    let bytes = action.as_bytes();
    for i in 0..bytes.len().saturating_sub(1) {
        if bytes[i] == b'-' && bytes[i + 1] == b'>' && (i == 0 || bytes[i - 1] != b'<') {
            return (action[..i].trim(), Some(action[i + 2..].trim()));
        }
    }
    (action, None)
}

fn parse_link_op(expr: &str, line: usize) -> VmResult<Option<LinkOp>> {
    let (name, args) = if let Some((n, rest)) = expr.split_once('(') {
        let args_str = rest
            .strip_suffix(')')
            .ok_or_else(|| VmError::CompileError {
                line,
                message: format!("missing closing `)` in `{expr}`"),
            })?;
        let args: Vec<&str> = if args_str.trim().is_empty() {
            Vec::new()
        } else {
            args_str.split(',').map(str::trim).collect()
        };
        (n.trim(), Some(args))
    } else {
        (expr.trim(), None)
    };

    let opt_btn = |a: &Option<Vec<&str>>, idx: usize| -> VmResult<u8> {
        a.as_ref()
            .and_then(|v| v.get(idx).copied())
            .map_or(Ok(0), |s| parse_u8(Some(s), line))
    };

    let sub = match name {
        "link_nolink" => Some(LinkSubOp::Nop),
        "link_top_c" => Some(LinkSubOp::LinkTopCell),
        "link_next_c" => Some(LinkSubOp::LinkNextCell),
        "link_prev_c" => Some(LinkSubOp::LinkPrevCell),
        "link_top_pg" => Some(LinkSubOp::LinkTopPg),
        "link_next_pg" => Some(LinkSubOp::LinkNextPg),
        "link_prev_pg" => Some(LinkSubOp::LinkPrevPg),
        "link_top_pgc" => Some(LinkSubOp::LinkTopPgc),
        "link_next_pgc" => Some(LinkSubOp::LinkNextPgc),
        "link_prev_pgc" => Some(LinkSubOp::LinkPrevPgc),
        "link_goup_pgc" => Some(LinkSubOp::LinkGoUpPgc),
        "link_tail_pgc" => Some(LinkSubOp::LinkTailPgc),
        "rsm" => Some(LinkSubOp::Rsm),
        _ => None,
    };
    if let Some(op) = sub {
        let button = opt_btn(&args, 0)?;
        return Ok(Some(LinkOp::Sub { op, button }));
    }

    let Some(args) = args else {
        return Ok(None);
    };
    match name {
        "link_pgcn" => {
            let pgcn = parse_u16(args.first().copied(), line)?;
            Ok(Some(LinkOp::Pgcn(pgcn)))
        }
        "link_cn" => {
            let cn = parse_u8(args.first().copied(), line)?;
            let button = args
                .get(1)
                .copied()
                .map_or(Ok(0), |s| parse_u8(Some(s), line))?;
            Ok(Some(LinkOp::Cn { cn, button }))
        }
        "link_pgn" => {
            let pgn = parse_u8(args.first().copied(), line)?;
            let button = args
                .get(1)
                .copied()
                .map_or(Ok(0), |s| parse_u8(Some(s), line))?;
            Ok(Some(LinkOp::Pgn { pgn, button }))
        }
        "link_ptt" => {
            let pttn = parse_u16(args.first().copied(), line)?;
            let button = args
                .get(1)
                .copied()
                .map_or(Ok(0), |s| parse_u8(Some(s), line))?;
            Ok(Some(LinkOp::Pttn { pttn, button }))
        }
        _ => Ok(None),
    }
}

fn parse_gprm_only_or_imm(
    tok: &str,
    aliases: &HashMap<String, Reg>,
    line: usize,
) -> VmResult<Operand> {
    if let Ok(reg) = parse_reg(tok, aliases, line) {
        return match reg {
            Reg::Gprm(_) => Ok(Operand::Reg(reg)),
            Reg::Sprm(_) => Err(VmError::CompileError {
                line,
                message: format!("operand `{tok}` must be a GPRM (g0..g15) or integer literal"),
            }),
        };
    }
    Ok(Operand::Imm(parse_u16(Some(tok), line)?))
}

fn parse_stn_args(
    args: &[&str],
    aliases: &HashMap<String, Reg>,
    line: usize,
) -> VmResult<SetSystemOp> {
    if args.is_empty() {
        return Err(VmError::CompileError {
            line,
            message: "set_stn requires at least one of audio=..., subp=..., angle=...".to_string(),
        });
    }
    let mut audio: Option<Operand> = None;
    let mut subp: Option<Operand> = None;
    let mut angle: Option<Operand> = None;
    for arg in args {
        let (k, v) = arg.split_once('=').ok_or_else(|| VmError::CompileError {
            line,
            message: format!("invalid set_stn argument `{arg}` (expected key=value)"),
        })?;
        let key = k.trim();
        let val = v.trim();
        match key {
            "audio" => audio = Some(parse_gprm_only_or_imm(val, aliases, line)?),
            "angle" => angle = Some(parse_gprm_only_or_imm(val, aliases, line)?),
            "subp" => {
                if let Some((num_str, flag)) = val.split_once(':') {
                    let stream = parse_u16(Some(num_str.trim()), line)?;
                    let on = match flag.trim() {
                        "on" | "1" => true,
                        "off" | "0" => false,
                        other => {
                            return Err(VmError::CompileError {
                                line,
                                message: format!(
                                    "invalid subp flag `{other}` (expected on, off, 1, or 0)"
                                ),
                            });
                        }
                    };
                    subp = Some(Operand::Imm((stream & 0x3F) | if on { 0x40 } else { 0 }));
                } else {
                    subp = Some(parse_gprm_only_or_imm(val, aliases, line)?);
                }
            }
            other => {
                return Err(VmError::CompileError {
                    line,
                    message: format!(
                        "unknown set_stn field `{other}` (expected audio, subp, or angle)"
                    ),
                });
            }
        }
    }
    let has_imm = matches!(audio, Some(Operand::Imm(_)))
        || matches!(subp, Some(Operand::Imm(_)))
        || matches!(angle, Some(Operand::Imm(_)));
    let has_reg = matches!(audio, Some(Operand::Reg(_)))
        || matches!(subp, Some(Operand::Reg(_)))
        || matches!(angle, Some(Operand::Reg(_)));
    if has_imm && has_reg {
        return Err(VmError::CompileError {
            line,
            message: "set_stn cannot mix immediate values and GPRM registers in one instruction"
                .to_string(),
        });
    }
    Ok(SetSystemOp::SetStn { audio, subp, angle })
}

fn parse_action(
    action: &str,
    cond: Option<Condition>,
    domain: VmDomain,
    aliases: &HashMap<String, Reg>,
    line: usize,
) -> VmResult<Instruction> {
    let (action, link_str) = split_compound_link(action);
    let link = match link_str {
        Some(ls) => Some(
            parse_link_op(ls, line)?.ok_or_else(|| VmError::CompileError {
                line,
                message: format!("invalid link target `{ls}` after `->`"),
            })?,
        ),
        None => None,
    };

    if link.is_none() {
        if action == "nop" {
            return Ok(Instruction::Nop);
        }
        if action == "break" {
            return Ok(Instruction::Break { cond });
        }
        if action == "exit" {
            return Ok(Instruction::JumpCall {
                op: JumpCallOp::Exit,
                cond,
            });
        }
        if action == "jump_ss_fp" {
            check_domain_jump_ss_fp_vmgm(domain, line)?;
            return Ok(Instruction::JumpCall {
                op: JumpCallOp::JumpSsFp,
                cond,
            });
        }
        if action == "call_ss_fp" {
            if domain != VmDomain::VtsTitle {
                return Err(VmError::CompileError {
                    line,
                    message: format!("call_ss_fp is only legal in VtsTitle (not {domain:?})"),
                });
            }
            return Ok(Instruction::JumpCall {
                op: JumpCallOp::CallSsFp { rsm_cell: 0 },
                cond,
            });
        }
        if let Some(standalone_link) = parse_link_op(action, line)? {
            return Ok(Instruction::Link {
                link: standalone_link,
                cond,
            });
        }
    }

    // Function-call style instructions: `name(arg1, arg2, ...)`
    if let Some((name, rest)) = action.split_once('(')
        && !name.contains('=')
    {
        let args_str = rest
            .strip_suffix(')')
            .ok_or_else(|| VmError::CompileError {
                line,
                message: format!("missing closing `)` in `{action}`"),
            })?;
        let args: Vec<&str> = if args_str.trim().is_empty() {
            Vec::new()
        } else {
            args_str.split(',').map(str::trim).collect()
        };

        let reject_link = |op_name: &str| -> VmResult<()> {
            if link.is_some() {
                return Err(VmError::CompileError {
                    line,
                    message: format!("`{op_name}` cannot be combined with `->` link"),
                });
            }
            Ok(())
        };

        return match name.trim() {
            "jump_tt" => {
                reject_link("jump_tt")?;
                if !matches!(domain, VmDomain::FirstPlay | VmDomain::Vmgm) {
                    return Err(VmError::CompileError {
                        line,
                        message: format!(
                            "jump_tt is only legal in FirstPlay or VMGM (not {domain:?})"
                        ),
                    });
                }
                let tt = parse_u8(args.first().copied(), line)?;
                Ok(Instruction::JumpCall {
                    op: JumpCallOp::JumpTt(tt),
                    cond,
                })
            }
            "jump_vts_tt" => {
                reject_link("jump_vts_tt")?;
                if !matches!(domain, VmDomain::Vtsm | VmDomain::VtsTitle) {
                    return Err(VmError::CompileError {
                        line,
                        message: format!(
                            "jump_vts_tt is only legal in VTSM or VtsTitle (not {domain:?})"
                        ),
                    });
                }
                let tt = parse_u8(args.first().copied(), line)?;
                Ok(Instruction::JumpCall {
                    op: JumpCallOp::JumpVtsTt(tt),
                    cond,
                })
            }
            "jump_vts_ptt" => {
                reject_link("jump_vts_ptt")?;
                if !matches!(domain, VmDomain::Vtsm | VmDomain::VtsTitle) {
                    return Err(VmError::CompileError {
                        line,
                        message: format!(
                            "jump_vts_ptt is only legal in VTSM or VtsTitle (not {domain:?})"
                        ),
                    });
                }
                let ttn = parse_u8(args.first().copied(), line)?;
                let pttn = parse_u16(args.get(1).copied(), line)?;
                Ok(Instruction::JumpCall {
                    op: JumpCallOp::JumpVtsPtt { ttn, pttn },
                    cond,
                })
            }
            "jump_ss_vmgm" => {
                reject_link("jump_ss_vmgm")?;
                check_domain_jump_ss_fp_vmgm(domain, line)?;
                let menu_id = parse_u8(args.first().copied(), line)?;
                Ok(Instruction::JumpCall {
                    op: JumpCallOp::JumpSsVmgmMenu(menu_id),
                    cond,
                })
            }
            "jump_ss_vmgm_pgc" => {
                reject_link("jump_ss_vmgm_pgc")?;
                check_domain_jump_ss_fp_vmgm(domain, line)?;
                let pgcn = parse_u16(args.first().copied(), line)?;
                Ok(Instruction::JumpCall {
                    op: JumpCallOp::JumpSsVmgmPgc(pgcn),
                    cond,
                })
            }
            "jump_ss_vtsm" => {
                reject_link("jump_ss_vtsm")?;
                if !matches!(domain, VmDomain::FirstPlay | VmDomain::Vmgm) {
                    return Err(VmError::CompileError {
                        line,
                        message: format!(
                            "jump_ss_vtsm is only legal in FirstPlay or VMGM (not {domain:?})"
                        ),
                    });
                }
                let vts = parse_u8(args.first().copied(), line)?;
                let ttn = parse_u8(args.get(1).copied(), line)?;
                let menu_id = parse_u8(args.get(2).copied(), line)?;
                Ok(Instruction::JumpCall {
                    op: JumpCallOp::JumpSsVtsm { vts, ttn, menu_id },
                    cond,
                })
            }
            "call_ss_fp" => {
                reject_link("call_ss_fp")?;
                if domain != VmDomain::VtsTitle {
                    return Err(VmError::CompileError {
                        line,
                        message: format!("call_ss_fp is only legal in VtsTitle (not {domain:?})"),
                    });
                }
                let rsm_cell = args
                    .first()
                    .copied()
                    .map_or(Ok(0), |s| parse_u8(Some(s), line))?;
                Ok(Instruction::JumpCall {
                    op: JumpCallOp::CallSsFp { rsm_cell },
                    cond,
                })
            }
            "call_ss_vtsm" => {
                reject_link("call_ss_vtsm")?;
                if domain != VmDomain::VtsTitle {
                    return Err(VmError::CompileError {
                        line,
                        message: format!("call_ss_vtsm is only legal in VtsTitle (not {domain:?})"),
                    });
                }
                let menu_id = parse_u8(args.first().copied(), line)?;
                let rsm_cell = args
                    .get(1)
                    .copied()
                    .map_or(Ok(0), |s| parse_u8(Some(s), line))?;
                Ok(Instruction::JumpCall {
                    op: JumpCallOp::CallSsVtsmMenu { menu_id, rsm_cell },
                    cond,
                })
            }
            "call_ss_vmgm" => {
                reject_link("call_ss_vmgm")?;
                if domain != VmDomain::VtsTitle {
                    return Err(VmError::CompileError {
                        line,
                        message: format!("call_ss_vmgm is only legal in VtsTitle (not {domain:?})"),
                    });
                }
                let menu_id = parse_u8(args.first().copied(), line)?;
                let rsm_cell = args
                    .get(1)
                    .copied()
                    .map_or(Ok(0), |s| parse_u8(Some(s), line))?;
                Ok(Instruction::JumpCall {
                    op: JumpCallOp::CallSsVmgmMenu { menu_id, rsm_cell },
                    cond,
                })
            }
            "call_ss_vmgm_pgc" => {
                reject_link("call_ss_vmgm_pgc")?;
                if domain != VmDomain::VtsTitle {
                    return Err(VmError::CompileError {
                        line,
                        message: format!(
                            "call_ss_vmgm_pgc is only legal in VtsTitle (not {domain:?})"
                        ),
                    });
                }
                let pgcn = parse_u16(args.first().copied(), line)?;
                let rsm_cell = args
                    .get(1)
                    .copied()
                    .map_or(Ok(0), |s| parse_u8(Some(s), line))?;
                Ok(Instruction::JumpCall {
                    op: JumpCallOp::CallSsVmgmPgc { pgcn, rsm_cell },
                    cond,
                })
            }
            "set_hl_btn" => {
                let tok = args.first().copied().ok_or_else(|| VmError::CompileError {
                    line,
                    message: "set_hl_btn requires a button number or GPRM".to_string(),
                })?;
                let op = match parse_gprm_only_or_imm(tok, aliases, line)? {
                    Operand::Imm(btn) => SetSystemOp::SetHlBtn(Operand::Imm(btn << 10)),
                    Operand::Reg(r) => SetSystemOp::SetHlBtn(Operand::Reg(r)),
                };
                Ok(Instruction::SetSystem { op, cond, link })
            }
            "set_audio" => {
                let tok = args.first().copied().ok_or_else(|| VmError::CompileError {
                    line,
                    message: "set_audio requires a stream number or GPRM".to_string(),
                })?;
                let audio = parse_gprm_only_or_imm(tok, aliases, line)?;
                Ok(Instruction::SetSystem {
                    op: SetSystemOp::SetStn {
                        audio: Some(audio),
                        subp: None,
                        angle: None,
                    },
                    cond,
                    link,
                })
            }
            "set_subp" => {
                let tok = args.first().copied().ok_or_else(|| VmError::CompileError {
                    line,
                    message: "set_subp requires a stream number or GPRM".to_string(),
                })?;
                let subp = match parse_gprm_only_or_imm(tok, aliases, line)? {
                    Operand::Imm(stream) => {
                        let on = args.get(1).is_some_and(|s| *s == "on" || *s == "1");
                        Operand::Imm((stream & 0x3F) | if on { 0x40 } else { 0 })
                    }
                    Operand::Reg(r) => {
                        if args.len() > 1 {
                            return Err(VmError::CompileError {
                                line,
                                message: "indirect set_subp(gN) does not take an on/off flag (bit 6 of gN controls display)".to_string(),
                            });
                        }
                        Operand::Reg(r)
                    }
                };
                Ok(Instruction::SetSystem {
                    op: SetSystemOp::SetStn {
                        audio: None,
                        subp: Some(subp),
                        angle: None,
                    },
                    cond,
                    link,
                })
            }
            "set_angle" => {
                let tok = args.first().copied().ok_or_else(|| VmError::CompileError {
                    line,
                    message: "set_angle requires an angle number or GPRM".to_string(),
                })?;
                let angle = parse_gprm_only_or_imm(tok, aliases, line)?;
                Ok(Instruction::SetSystem {
                    op: SetSystemOp::SetStn {
                        audio: None,
                        subp: None,
                        angle: Some(angle),
                    },
                    cond,
                    link,
                })
            }
            "set_stn" => Ok(Instruction::SetSystem {
                op: parse_stn_args(&args, aliases, line)?,
                cond,
                link,
            }),
            "set_nvt_timer" => {
                let sec_tok = args.first().copied().ok_or_else(|| VmError::CompileError {
                    line,
                    message: "set_nvt_timer requires (seconds, pgcn)".to_string(),
                })?;
                let seconds = parse_operand(sec_tok, aliases, line)?;
                let pgcn = parse_u16(args.get(1).copied(), line)?;
                Ok(Instruction::SetSystem {
                    op: SetSystemOp::SetNvtTimer { seconds, pgcn },
                    cond,
                    link,
                })
            }
            "set_gprm_mode" => {
                let dst_tok = args.first().copied().ok_or_else(|| VmError::CompileError {
                    line,
                    message: "set_gprm_mode requires (gN, value, counter|register)".to_string(),
                })?;
                let Reg::Gprm(dst_gprm) = parse_reg(dst_tok, aliases, line)? else {
                    return Err(VmError::CompileError {
                        line,
                        message: "set_gprm_mode destination must be a GPRM (g0..g15)".to_string(),
                    });
                };
                let src_tok = args.get(1).copied().ok_or_else(|| VmError::CompileError {
                    line,
                    message: "set_gprm_mode requires (gN, value, counter|register)".to_string(),
                })?;
                let src = parse_operand(src_tok, aliases, line)?;
                let counter_mode = match args.get(2).copied().unwrap_or("register") {
                    "counter" | "1" => true,
                    "register" | "reg" | "0" => false,
                    other => {
                        return Err(VmError::CompileError {
                            line,
                            message: format!(
                                "invalid set_gprm_mode mode `{other}` (expected counter or register)"
                            ),
                        });
                    }
                };
                Ok(Instruction::SetSystem {
                    op: SetSystemOp::SetGprmMode {
                        dst_gprm,
                        src,
                        counter_mode,
                    },
                    cond,
                    link,
                })
            }
            "set_amxmd" => {
                let tok = args.first().copied().ok_or_else(|| VmError::CompileError {
                    line,
                    message: "set_amxmd requires a value or GPRM".to_string(),
                })?;
                let val = parse_gprm_only_or_imm(tok, aliases, line)?;
                Ok(Instruction::SetSystem {
                    op: SetSystemOp::SetAmxmd(val),
                    cond,
                    link,
                })
            }
            "swp" => {
                let a_tok = args.first().copied().ok_or_else(|| VmError::CompileError {
                    line,
                    message: "swp requires (gA, gB)".to_string(),
                })?;
                let b_tok = args.get(1).copied().ok_or_else(|| VmError::CompileError {
                    line,
                    message: "swp requires (gA, gB)".to_string(),
                })?;
                let Reg::Gprm(dst_gprm) = parse_reg(a_tok, aliases, line)? else {
                    return Err(VmError::CompileError {
                        line,
                        message: "swp operands must be GPRMs (g0..g15)".to_string(),
                    });
                };
                let Reg::Gprm(src_gprm) = parse_reg(b_tok, aliases, line)? else {
                    return Err(VmError::CompileError {
                        line,
                        message: "swp operands must be GPRMs (g0..g15)".to_string(),
                    });
                };
                Ok(Instruction::Set {
                    dst_gprm,
                    op: SetOp::Swp,
                    src: Operand::Reg(Reg::Gprm(src_gprm)),
                    cond,
                    link,
                })
            }
            other => Err(VmError::CompileError {
                line,
                message: format!("unknown DVD-Script instruction `{other}`"),
            }),
        };
    }

    // GPRM swap: `gA <-> gB`
    if let Some((lhs_str, rhs_str)) = action.split_once("<->") {
        let Reg::Gprm(dst_gprm) = parse_reg(lhs_str.trim(), aliases, line)? else {
            return Err(VmError::CompileError {
                line,
                message: "left-hand side of `<->` must be a GPRM (g0..g15)".to_string(),
            });
        };
        let Reg::Gprm(src_gprm) = parse_reg(rhs_str.trim(), aliases, line)? else {
            return Err(VmError::CompileError {
                line,
                message: "right-hand side of `<->` must be a GPRM (g0..g15)".to_string(),
            });
        };
        return Ok(Instruction::Set {
            dst_gprm,
            op: SetOp::Swp,
            src: Operand::Reg(Reg::Gprm(src_gprm)),
            cond,
            link,
        });
    }

    // GPRM assignment / arithmetic / bitwise / rnd operations
    let ops = [
        ("+=", SetOp::Add),
        ("-=", SetOp::Sub),
        ("*=", SetOp::Mul),
        ("/=", SetOp::Div),
        ("%=", SetOp::Mod),
        ("&=", SetOp::And),
        ("|=", SetOp::Or),
        ("^=", SetOp::Xor),
        ("=", SetOp::Mov),
    ];
    for (sym, set_op) in ops {
        if let Some((lhs_str, rhs_str)) = action.split_once(sym) {
            let Reg::Gprm(dst_gprm) = parse_reg(lhs_str.trim(), aliases, line)? else {
                return Err(VmError::CompileError {
                    line,
                    message: "left-hand side of assignment must be a GPRM (g0..g15)".to_string(),
                });
            };
            let rhs_trim = rhs_str.trim();
            if set_op == SetOp::Mov
                && let Some(inner) = rhs_trim
                    .strip_prefix("rnd(")
                    .and_then(|s| s.strip_suffix(')'))
            {
                let src = parse_operand(inner.trim(), aliases, line)?;
                return Ok(Instruction::Set {
                    dst_gprm,
                    op: SetOp::Rnd,
                    src,
                    cond,
                    link,
                });
            }
            let src = parse_operand(rhs_trim, aliases, line)?;
            return Ok(Instruction::Set {
                dst_gprm,
                op: set_op,
                src,
                cond,
                link,
            });
        }
    }

    Err(VmError::CompileError {
        line,
        message: format!("unrecognized statement `{action}`"),
    })
}

fn check_domain_jump_ss_fp_vmgm(domain: VmDomain, line: usize) -> VmResult<()> {
    if domain == VmDomain::VtsTitle {
        return Err(VmError::CompileError {
            line,
            message: "JumpSS is illegal inside VtsTitle (use call_ss_vmgm / call_ss_vtsm)"
                .to_string(),
        });
    }
    Ok(())
}

fn parse_condition(expr: &str, aliases: &HashMap<String, Reg>, line: usize) -> VmResult<Condition> {
    let ops = [
        ("==", CompareOp::Eq),
        ("!=", CompareOp::Ne),
        (">=", CompareOp::Ge),
        ("<=", CompareOp::Le),
        (">", CompareOp::Gt),
        ("<", CompareOp::Lt),
        ("&", CompareOp::BitwiseAnd),
    ];
    for (sym, op) in ops {
        if let Some((lhs_s, rhs_s)) = expr.split_once(sym) {
            let lhs = parse_reg(lhs_s.trim(), aliases, line)?;
            let rhs = parse_operand(rhs_s.trim(), aliases, line)?;
            return Ok(Condition { lhs, op, rhs });
        }
    }
    Err(VmError::CompileError {
        line,
        message: format!("invalid condition `{expr}`"),
    })
}

fn parse_reg(tok: &str, aliases: &HashMap<String, Reg>, line: usize) -> VmResult<Reg> {
    if let Some(&reg) = aliases.get(tok) {
        return Ok(reg);
    }
    if let Some(num) = tok.strip_prefix('g')
        && let Ok(n) = num.parse::<u8>()
        && n <= 15
    {
        return Ok(Reg::Gprm(n));
    }
    if let Some(num) = tok.strip_prefix('s')
        && let Ok(n) = num.parse::<u8>()
        && n <= 23
    {
        return Ok(Reg::Sprm(n));
    }
    Err(VmError::CompileError {
        line,
        message: format!("invalid register `{tok}` (expected g0..g15, s0..s23, or alias)"),
    })
}

fn parse_operand(tok: &str, aliases: &HashMap<String, Reg>, line: usize) -> VmResult<Operand> {
    if let Ok(reg) = parse_reg(tok, aliases, line) {
        return Ok(Operand::Reg(reg));
    }
    let val = parse_u16(Some(tok), line)?;
    Ok(Operand::Imm(val))
}

fn parse_u16(tok: Option<&str>, line: usize) -> VmResult<u16> {
    let s = tok.ok_or_else(|| VmError::CompileError {
        line,
        message: "missing integer operand".to_string(),
    })?;
    let parsed = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u16::from_str_radix(hex, 16)
    } else {
        s.parse::<u16>()
    };
    parsed.map_err(|_| VmError::CompileError {
        line,
        message: format!("invalid 16-bit integer `{s}`"),
    })
}

fn parse_u8(tok: Option<&str>, line: usize) -> VmResult<u8> {
    let v = parse_u16(tok, line)?;
    u8::try_from(v).map_err(|_| VmError::CompileError {
        line,
        message: format!("integer {v} exceeds 8-bit range 0..=255"),
    })
}
