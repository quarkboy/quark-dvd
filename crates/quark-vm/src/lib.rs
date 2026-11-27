//! DVD-Video Virtual Machine (VM): complete 64-bit ISA codec, DVD-Script compiler,
//! and deterministic interactive VM simulator/debugger.
//!
//! Specification reference: DVD-Video Book Part 3 (Virtual Machine Instruction Set,
//! System Parameter Registers, and Domain Jump/Call legality) and `crates/quark-vm/qvm-syntax.html`.

pub mod decompile;
pub mod isa;
pub mod registers;
pub mod script;
pub mod sim;

use std::fmt;

/// DVD-Video execution domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VmDomain {
    FirstPlay,
    Vmgm,
    Vtsm,
    VtsTitle,
}

/// Errors returned by the VM decoder, DVD-Script compiler, or simulator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VmError {
    InvalidInstruction(String),
    CompileError { line: usize, message: String },
    RuntimeError(String),
    Io(String),
}

impl fmt::Display for VmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidInstruction(m) => write!(f, "invalid VM instruction: {m}"),
            Self::CompileError { line, message } => {
                write!(f, "DVD-Script compile error at line {line}: {message}")
            }
            Self::RuntimeError(m) => write!(f, "VM runtime error: {m}"),
            Self::Io(m) => write!(f, "VM IO error: {m}"),
        }
    }
}

impl std::error::Error for VmError {}

pub type VmResult<T> = Result<T, VmError>;
