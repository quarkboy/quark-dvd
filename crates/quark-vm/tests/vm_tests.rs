use std::fs;
use std::path::PathBuf;

use quark_fixtures::write_synthetic_disc;
use quark_spec::types::VideoStandard;
use quark_vm::VmDomain;
use quark_vm::isa::{
    CompareOp, Condition, Instruction, JumpCallOp, LinkOp, LinkSubOp, Operand, Reg, SetOp,
    SetSystemOp, decode, encode,
};
use quark_vm::script::compile_script;

#[test]
fn bundled_syntax_reference_examples_compile_as_menu_scripts() {
    let reference = include_str!("../qvm-syntax.html");
    let examples: Vec<_> = reference
        .split("<pre>")
        .skip(1)
        .map(|block| {
            block
                .split_once("</pre>")
                .unwrap()
                .0
                .replace("&amp;", "&")
                .replace("&gt;", ">")
                .replace("&lt;", "<")
        })
        .map(|source| compile_script(&source, VmDomain::Vtsm).unwrap())
        .collect();
    assert_eq!(examples.len(), 3);
    assert_eq!(examples[0].len(), 5);
    assert_eq!(examples[1].len(), 4);
    assert_eq!(
        examples[1][0],
        quark_spec::vm::VmCommand(0x5106_0081_8000_0003_u64.to_be_bytes())
    );
    assert_eq!(
        examples[2],
        [quark_spec::vm::VmCommand(
            0x5106_0081_8000_0003_u64.to_be_bytes()
        )]
    );
}
use quark_vm::sim::{DiscImage, PlayerStatus, RemoteDir, VmSimulator};

#[test]
fn vm_isa_encode_decode_roundtrip() {
    let cases = vec![
        Instruction::Nop,
        Instruction::Goto {
            line: 5,
            cond: Some(Condition {
                lhs: Reg::Gprm(2),
                op: CompareOp::Eq,
                rhs: Operand::Imm(42),
            }),
        },
        Instruction::Break { cond: None },
        Instruction::Link {
            link: LinkOp::Pgcn(3),
            cond: Some(Condition {
                lhs: Reg::Sprm(8),
                op: CompareOp::Ge,
                rhs: Operand::Imm(2048),
            }),
        },
        Instruction::Link {
            link: LinkOp::Sub {
                op: LinkSubOp::Rsm,
                button: 2,
            },
            cond: None,
        },
        Instruction::JumpCall {
            op: JumpCallOp::JumpSsVtsm {
                vts: 2,
                ttn: 3,
                menu_id: 3,
            },
            cond: None,
        },
        Instruction::JumpCall {
            op: JumpCallOp::CallSsVtsmMenu {
                menu_id: 3,
                rsm_cell: 1,
            },
            cond: None,
        },
        Instruction::SetSystem {
            op: SetSystemOp::SetStn {
                audio: Some(Operand::Imm(1)),
                subp: Some(Operand::Imm(0x40)),
                angle: Some(Operand::Imm(2)),
            },
            cond: None,
            link: None,
        },
        Instruction::SetSystem {
            op: SetSystemOp::SetHlBtn(Operand::Imm(3 << 10)),
            cond: None,
            link: None,
        },
        Instruction::Set {
            dst_gprm: 4,
            op: SetOp::Add,
            src: Operand::Imm(10),
            cond: Some(Condition {
                lhs: Reg::Gprm(1),
                op: CompareOp::Ne,
                rhs: Operand::Imm(0),
            }),
            link: None,
        },
    ];

    for inst in cases {
        let raw = encode(inst).unwrap();
        let decoded = decode(raw).unwrap();
        assert_eq!(decoded, inst, "roundtrip mismatch for {inst:?} ({raw})");
    }

    // Verify JumpSS VTSM exact 8-byte layout per DVD-Video VM ISA:
    // byte 3 = ttn, byte 4 = vts, byte 5 = 0x80 | menu_id
    let jss = encode(Instruction::JumpCall {
        op: JumpCallOp::JumpSsVtsm {
            vts: 2,
            ttn: 5,
            menu_id: 3,
        },
        cond: None,
    })
    .unwrap();
    assert_eq!(jss.0, [0x30, 0x06, 0x00, 0x05, 0x02, 0x83, 0x00, 0x00]);
}

#[test]
fn dvd_script_compiler_and_domain_validation() {
    let src = r"
        // Complex First-Play script with named GPRMs, labels, and conditionals
        let played = g0;
        if (played == 1) goto main_menu;
        played = 1;
        set_audio(0);
        set_subp(0, on);
        jump_tt(1);
        main_menu:
        jump_ss_vtsm(1, 1, 3);
    ";
    let cmds = compile_script(src, VmDomain::FirstPlay).unwrap();
    assert_eq!(cmds.len(), 6);

    // Verify VM bytecode -> .qvm decompiler round-trips cleanly back to identical 64-bit bytecode!
    let qvm = quark_vm::decompile::decompile_to_qvm(&cmds, Some("FP_PGC"));
    assert!(qvm.contains("line_06:"));
    assert!(qvm.contains("if (g0 == 1) goto line_06;"));
    assert!(qvm.contains("jump_ss_vtsm(1, 1, 3);"));
    let recompiled = compile_script(&qvm, VmDomain::FirstPlay).unwrap();
    assert_eq!(recompiled, cmds);

    assert_eq!(
        decode(cmds[0]).unwrap(),
        Instruction::Goto {
            line: 6,
            cond: Some(Condition {
                lhs: Reg::Gprm(0),
                op: CompareOp::Eq,
                rhs: Operand::Imm(1),
            }),
        }
    );

    // Illegal cross-domain jump: JumpTT inside VTSM must be rejected at compile time!
    assert!(compile_script("jump_tt(1);", VmDomain::Vtsm).is_err());
    // Illegal cross-domain call: CallSS inside FirstPlay must be rejected!
    assert!(compile_script("call_ss_vtsm(3, 1);", VmDomain::FirstPlay).is_err());
    // Illegal cross-domain jump: JumpSS VTSM inside VTSM must be rejected!
    assert!(compile_script("jump_ss_vtsm(2, 1, 3);", VmDomain::Vtsm).is_err());
}

#[test]
fn vm_simulator_full_disc_navigation_flow() {
    let dir: PathBuf =
        std::env::temp_dir().join(format!("quark_vm_sim_test_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    write_synthetic_disc(&dir, VideoStandard::Ntsc).unwrap();

    let disc = DiscImage::load(&dir).unwrap();
    let mut sim = VmSimulator::new(disc);

    // 1. Boot -> FP_PGC jumps to VTS 1 Root Menu, Pre command highlights Button 1
    let status = sim.boot().unwrap();
    assert_eq!(
        status,
        PlayerStatus::MenuWaiting {
            vts_nr: 1,
            pgcn: 1,
            button: 1
        }
    );

    // 2. Press Down -> Button 2, Press Up -> Button 1
    assert_eq!(sim.press_direction(RemoteDir::Down).unwrap(), 2);
    assert_eq!(sim.press_direction(RemoteDir::Up).unwrap(), 1);

    // 3. Activate Button 1 (`JumpVTS_TT 1`) -> plays Title 1
    let status = sim.activate_button().unwrap();
    assert_eq!(
        status,
        PlayerStatus::PlayingTitle {
            vts_nr: 1,
            title_nr: 1,
            pgcn: 1,
            cell: 1
        }
    );

    // 4. Finish Title 1 -> Post command (`CallSS VTSM menu=3, rsm=1`) returns to Root Menu
    let status = sim.finish_title_playback().unwrap();
    assert_eq!(
        status,
        PlayerStatus::MenuWaiting {
            vts_nr: 1,
            pgcn: 1,
            button: 1
        }
    );
    assert!(sim.resume_state.is_some());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn simulator_resolves_programs_to_cells_and_keeps_counter_mode() {
    let dir = std::env::temp_dir().join(format!("quark_vm_program_{}", std::process::id()));
    write_synthetic_disc(&dir, VideoStandard::Ntsc).unwrap();
    let mut disc = DiscImage::load(&dir).unwrap();
    fs::remove_dir_all(dir).unwrap();
    let pgc = &mut disc.vts_list[0].pgcit.entries[0].pgc;
    pgc.program_map = vec![1, 4];
    pgc.cell_playback.resize(4, pgc.cell_playback[0]);
    pgc.commands.pre_commands.clear();
    disc.vts_list[0].ptt_srpt.titles[0] = vec![
        quark_spec::ifo::PttEntry { pgcn: 1, pgn: 1 },
        quark_spec::ifo::PttEntry { pgcn: 1, pgn: 2 },
    ];
    for link in [
        LinkOp::Pgn { pgn: 2, button: 0 },
        LinkOp::Pttn { pttn: 2, button: 0 },
    ] {
        let mut image = disc.clone();
        image.vmg.first_play_pgc.commands.pre_commands = [
            Instruction::SetSystem {
                op: SetSystemOp::SetGprmMode {
                    dst_gprm: 2,
                    src: Operand::Imm(11),
                    counter_mode: true,
                },
                link: None,
                cond: None,
            },
            Instruction::Set {
                dst_gprm: 0,
                op: SetOp::Div,
                src: Operand::Imm(0),
                cond: None,
                link: None,
            },
            Instruction::Set {
                dst_gprm: 1,
                op: SetOp::Mod,
                src: Operand::Imm(0),
                cond: None,
                link: None,
            },
            Instruction::JumpCall {
                op: JumpCallOp::JumpTt(1),
                cond: None,
            },
        ]
        .into_iter()
        .map(|i| encode(i).unwrap())
        .collect();
        image.vts_list[0].pgcit.entries[0].pgc.commands.pre_commands =
            vec![encode(Instruction::Link { link, cond: None }).unwrap()];
        let mut sim = VmSimulator::new(image);
        sim.boot().unwrap();
        assert_eq!((sim.current_cell, sim.sprm[7]), (4, 2));
        assert_eq!(&sim.gprm[..2], &[u16::MAX; 2]);
        sim.advance_time(3);
        assert_eq!(sim.gprm[2], 14);
    }
}

#[test]
fn imported_compound_menu_instructions_keep_their_link_and_line_number() {
    use quark_spec::vm::VmCommand;
    let cmds = [
        0x5604_0000_0c00_0007_u64,
        0x5106_0081_8000_0003,
        0x5604_0000_1000_0007,
    ]
    .map(|v| VmCommand(v.to_be_bytes()));
    for command in cmds {
        let script = quark_vm::decompile::decompile_to_qvm(&[command], None);
        assert!(
            !script.contains("dvd_command("),
            "expected native QVM for compound command, got: {script}"
        );
        assert_eq!(compile_script(&script, VmDomain::Vtsm).unwrap(), [command]);
    }
    assert!(compile_script("dvd_command(123);", VmDomain::Vtsm).is_err());
}

#[test]
fn all_dvd_vm_instructions_roundtrip_through_qvm_and_decompiler() {
    let cases: &[(VmDomain, &str)] = &[
        (
            VmDomain::Vtsm,
            "set_tmp_pml(4, target);\nnop;\ntarget:\nbreak;\n",
        ),
        (
            VmDomain::Vtsm,
            "link_nolink;\nlink_nolink(2);\nlink_top_c;\nlink_top_c(3);\nlink_next_c;\nlink_prev_c(4);\nlink_top_pg;\nlink_next_pg(5);\nlink_prev_pg;\nlink_top_pgc;\nlink_next_pgc(6);\nlink_prev_pgc;\nlink_goup_pgc;\nlink_tail_pgc;\nlink_tail_pgc(7);\nrsm;\nrsm(8);\n",
        ),
        (VmDomain::Vmgm, "jump_ss_vmgm_pgc(5);\n"),
        (
            VmDomain::VtsTitle,
            "call_ss_fp;\ncall_ss_fp(2);\ncall_ss_vmgm_pgc(4, 1);\n",
        ),
        (
            VmDomain::Vtsm,
            "set_hl_btn(g2);\nset_audio(g3);\nset_subp(g4);\nset_angle(2);\nset_angle(g5);\nset_stn(audio=1, subp=0:off);\nset_stn(audio=0, subp=2:on, angle=3);\nset_stn(audio=g0, subp=g1, angle=g2);\nset_nvt_timer(30, 4);\nset_nvt_timer(g6, 5);\nset_gprm_mode(g2, 10, counter);\nset_gprm_mode(g2, g0, register);\nset_amxmd(0x0015);\nset_amxmd(g7);\n",
        ),
        (VmDomain::Vtsm, "g0 <-> g1;\ng2 = rnd(6);\ng3 = rnd(g4);\n"),
        (
            VmDomain::Vtsm,
            "set_stn(audio=1, subp=0:off) -> link_pgn(3);\nset_hl_btn(3) -> link_pgcn(2);\ng0 = 1 -> link_pgn(2);\ng1 += 2 -> link_tail_pgc;\ng2 <-> g3 -> link_cn(4, 1);\ng4 = rnd(5) -> link_next_pg(2);\n",
        ),
    ];
    for &(domain, src) in cases {
        let compiled = compile_script(src, domain)
            .unwrap_or_else(|e| panic!("failed to compile:\n{src}\nerror: {e}"));
        let decompiled = quark_vm::decompile::decompile_to_qvm(&compiled, None);
        assert!(
            !decompiled.contains("dvd_command("),
            "unexpected dvd_command fallback for:\n{src}\ngot:\n{decompiled}"
        );
        let recompiled = compile_script(&decompiled, domain)
            .unwrap_or_else(|e| panic!("failed to recompile:\n{decompiled}\nerror: {e}"));
        assert_eq!(
            compiled, recompiled,
            "byte mismatch on roundtrip:\noriginal:\n{src}\ndecompiled:\n{decompiled}"
        );
    }

    // Alias `swp(g0, g1)` matches `g0 <-> g1`
    assert_eq!(
        compile_script("swp(g0, g1);", VmDomain::Vtsm).unwrap(),
        compile_script("g0 <-> g1;", VmDomain::Vtsm).unwrap()
    );
    // Mixing immediate and GPRM in one set_stn must be rejected
    assert!(compile_script("set_stn(audio=1, subp=g0);", VmDomain::Vtsm).is_err());
    // Combining both if (...) and -> link in one instruction must be rejected
    assert!(compile_script("if (g0 == 1) g1 = 2 -> link_pgcn(3);", VmDomain::Vtsm).is_err());
}

#[test]
fn final_cell_transfer_precedes_post_script_and_fallthrough_stops() {
    let dir = std::env::temp_dir().join(format!("quark-final-cell-{}", std::process::id()));
    write_synthetic_disc(&dir, VideoStandard::Ntsc).unwrap();
    let mut disc = DiscImage::load(&dir).unwrap();
    fs::remove_dir_all(dir).unwrap();
    let pgc = &mut disc.vts_list[0].pgcit.entries[0].pgc;
    pgc.cell_playback.last_mut().unwrap().cell_cmd_nr = 1;
    pgc.commands.cell_commands = compile_script("jump_vts_tt(1);", VmDomain::VtsTitle).unwrap();
    pgc.commands.post_commands = compile_script("exit;", VmDomain::VtsTitle).unwrap();
    let mut sim = VmSimulator::new(disc.clone());
    assert!(matches!(
        sim.test_title_ending(1, 1).unwrap(),
        PlayerStatus::PlayingTitle { cell: 1, .. }
    ));
    let pgc = &mut disc.vts_list[0].pgcit.entries[0].pgc;
    pgc.commands.cell_commands = compile_script("g0 = 5;", VmDomain::VtsTitle).unwrap();
    pgc.commands.post_commands.clear();
    pgc.next_pgc_nr = 0;
    let mut sim = VmSimulator::new(disc.clone());
    assert_eq!(sim.test_title_ending(1, 1).unwrap(), PlayerStatus::Stopped);
    assert_eq!(sim.gprm[0], 5);
    disc.vts_list[0].pgcit.entries[0].pgc.commands.pre_commands =
        compile_script("exit;", VmDomain::VtsTitle).unwrap();
    assert!(VmSimulator::new(disc).test_title_ending(1, 1).is_err());
}
