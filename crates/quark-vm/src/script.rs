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

fn parse_action(
    action: &str,
    cond: Option<Condition>,
    domain: VmDomain,
    aliases: &HashMap<String, Reg>,
    line: usize,
) -> VmResult<Instruction> {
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
    if action == "rsm" {
        return Ok(Instruction::Link {
            link: LinkOp::Sub {
                op: LinkSubOp::Rsm,
                button: 0,
            },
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

    // Function-call style instructions: `name(arg1, arg2, ...)`
    if let Some((name, rest)) = action.split_once('(') {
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

        return match name.trim() {
            "jump_tt" => {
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
                check_domain_jump_ss_fp_vmgm(domain, line)?;
                let menu_id = parse_u8(args.first().copied(), line)?;
                Ok(Instruction::JumpCall {
                    op: JumpCallOp::JumpSsVmgmMenu(menu_id),
                    cond,
                })
            }
            "jump_ss_vtsm" => {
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
            "call_ss_vtsm" => {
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
            "link_pgcn" => {
                let pgcn = parse_u16(args.first().copied(), line)?;
                Ok(Instruction::Link {
                    link: LinkOp::Pgcn(pgcn),
                    cond,
                })
            }
            "link_cn" => {
                let cn = parse_u8(args.first().copied(), line)?;
                let button = args
                    .get(1)
                    .copied()
                    .map_or(Ok(0), |s| parse_u8(Some(s), line))?;
                Ok(Instruction::Link {
                    link: LinkOp::Cn { cn, button },
                    cond,
                })
            }
            "link_pgn" => {
                let pgn = parse_u8(args.first().copied(), line)?;
                let button = args
                    .get(1)
                    .copied()
                    .map_or(Ok(0), |s| parse_u8(Some(s), line))?;
                Ok(Instruction::Link {
                    link: LinkOp::Pgn { pgn, button },
                    cond,
                })
            }
            "link_ptt" => {
                let pttn = parse_u16(args.first().copied(), line)?;
                let button = args
                    .get(1)
                    .copied()
                    .map_or(Ok(0), |s| parse_u8(Some(s), line))?;
                Ok(Instruction::Link {
                    link: LinkOp::Pttn { pttn, button },
                    cond,
                })
            }
            "set_hl_btn" => {
                let btn = parse_u16(args.first().copied(), line)?;
                Ok(Instruction::SetSystem {
                    op: SetSystemOp::SetHlBtn(Operand::Imm(btn << 10)),
                    cond,
                    link: None,
                })
            }
            "set_audio" => {
                let stream = parse_u16(args.first().copied(), line)?;
                Ok(Instruction::SetSystem {
                    op: SetSystemOp::SetStn {
                        audio: Some(Operand::Imm(stream)),
                        subp: None,
                        angle: None,
                    },
                    cond,
                    link: None,
                })
            }
            "set_subp" => {
                let stream = parse_u16(args.first().copied(), line)?;
                let on = args.get(1).is_some_and(|s| *s == "on" || *s == "1");
                let encoded = (stream & 0x3F) | if on { 0x40 } else { 0 };
                Ok(Instruction::SetSystem {
                    op: SetSystemOp::SetStn {
                        audio: None,
                        subp: Some(Operand::Imm(encoded)),
                        angle: None,
                    },
                    cond,
                    link: None,
                })
            }
            "set_angle" => {
                let angle = parse_u16(args.first().copied(), line)?;
                Ok(Instruction::SetSystem {
                    op: SetSystemOp::SetStn {
                        audio: None,
                        subp: None,
                        angle: Some(Operand::Imm(angle)),
                    },
                    cond,
                    link: None,
                })
            }
            other => Err(VmError::CompileError {
                line,
                message: format!("unknown DVD-Script instruction `{other}`"),
            }),
        };
    }

    // GPRM assignment / arithmetic / bitwise operations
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
            let src = parse_operand(rhs_str.trim(), aliases, line)?;
            return Ok(Instruction::Set {
                dst_gprm,
                op: set_op,
                src,
                cond,
                link: None,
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
