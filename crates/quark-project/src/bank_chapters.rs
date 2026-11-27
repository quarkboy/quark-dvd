//! Direct chapter jumps in imported highlight banks outside the designer's first button set.
use std::collections::BTreeSet;
use std::path::Path;

use quark_ifo::pgc_layout::PgcLayout;
use quark_spec::vm::VmCommand;
use quark_spec::vob::Hli;
use quark_vm::isa::{Instruction, JumpCallOp, decode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BankChapter {
    pub group: u8,
    pub button: u8,
    pub title: u8,
    pub part: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankChapterEdit {
    pub source: BankChapter,
    pub target: u16,
}

// Visit only independently authored slots. Equivalent display modes in repeated
// primary banks inherit the visible designer button through compile_menu_spec.
fn visit(first: &Hli, bank: &Hli, mut visit: impl FnMut(usize, BankChapter)) {
    let repeating = bank.button_group(0) == first.button_group(0);
    let groups = usize::from(bank.gi.btn_md_groups.clamp(1, 3));
    for group in 0..groups {
        for (index, button) in bank.button_group(group).iter().enumerate() {
            if repeating
                && first
                    .button_group(0)
                    .get(index)
                    .is_some_and(|b| b.command == button.command)
            {
                continue;
            }
            if let Ok(Instruction::JumpCall {
                op: JumpCallOp::JumpVtsPtt { ttn, pttn },
                cond: None,
            }) = decode(button.command)
            {
                visit(
                    group * (36 / groups) + index,
                    BankChapter {
                        group: (group + 1) as u8,
                        button: (index + 1) as u8,
                        title: ttn,
                        part: pttn,
                    },
                );
            }
        }
    }
}

pub fn read(path: &Path) -> Result<BTreeSet<BankChapter>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Read {}: {e}", path.display()))?;
    let layout = PgcLayout::parse(&bytes).map_err(|e| format!("Read {}: {e}", path.display()))?;
    let mut result = BTreeSet::new();
    let banks = layout
        .highlights
        .iter()
        .map(|h| &h.hli)
        .filter(|h| h.gi.hli_ss != 0);
    if let Some(first) = banks.clone().next() {
        for bank in banks {
            visit(first, bank, |_, jump| {
                result.insert(jump);
            });
        }
    }
    Ok(result)
}

pub(super) fn apply(first: &Hli, bank: &mut Hli, edits: &[BankChapterEdit]) {
    if edits.is_empty() {
        return;
    }
    let mut changed = Vec::new();
    visit(first, bank, |slot, jump| {
        if let Some(edit) = edits.iter().find(|e| e.source == jump) {
            let VmCommand(mut bytes) = bank.buttons[slot].command;
            let [hi, lo] = edit.target.to_be_bytes();
            bytes[2] = (bytes[2] & 0xfc) | (hi & 3);
            bytes[3] = lo;
            changed.push((slot, VmCommand(bytes)));
        }
    });
    for (slot, cmd) in changed {
        bank.buttons[slot].command = cmd;
    }
}
