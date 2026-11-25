//! Bit-exact DVD-Video (DVD Book Part 3) binary structures, parsers, and serializers.

pub mod ifo;
pub mod io;
pub mod pgc;
pub mod spu;
pub mod types;
pub mod vm;
pub mod vob;

use std::fmt;

/// DVD optical sector size in bytes (2048 bytes).
pub const SECTOR_SIZE: usize = 2048;

/// DVD ECC block size in sectors (16 sectors = 32 KiB).
pub const ECC_BLOCK_SECTORS: u32 = 16;

/// DVD ECC block size in bytes (32,768 bytes).
pub const ECC_BLOCK_BYTES: usize = SECTOR_SIZE * (ECC_BLOCK_SECTORS as usize);

/// Maximum size of a single `.VOB` file (1 GiB - 1 sector = 1,073,739,776 bytes).
pub const MAX_VOB_FILE_SIZE: u64 = 1_073_739_776;

/// Maximum number of Video Title Sets (`VTS_01`..`VTS_99`).
pub const MAX_VTS_COUNT: u16 = 99;

/// Maximum number of Titles (`TT_SRPT`).
pub const MAX_TITLE_COUNT: u16 = 99;

/// Maximum total VM commands per PGC (Pre + Post + Cell <= 128).
pub const MAX_PGC_COMMANDS: usize = 128;

/// Maximum number of buttons in a single Highlight Information (`HLI`) table.
pub const MAX_HLI_BUTTONS: usize = 36;

/// Identifier magic for `VIDEO_TS.IFO` / `VIDEO_TS.BUP`.
pub const DVD_VMG_ID: &[u8; 12] = b"DVDVIDEO-VMG";

/// Identifier magic for `VTS_xx_0.IFO` / `VTS_xx_0.BUP`.
pub const DVD_VTS_ID: &[u8; 12] = b"DVDVIDEO-VTS";

/// DVD-Video specification version 1.1 (`0x0011`).
pub const DVD_SPEC_VERSION_1_1: u16 = 0x0011;

/// Errors returned while parsing or serializing DVD-Video binary structures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpecError {
    /// Input buffer ended prematurely.
    UnexpectedEof {
        context: &'static str,
        offset: usize,
        needed: usize,
        available: usize,
    },
    /// Magic header or fixed marker did not match specification.
    InvalidMagic {
        context: &'static str,
        expected: &'static str,
        actual: Vec<u8>,
    },
    /// A field value violated DVD-Video specification bounds.
    InvalidField {
        context: &'static str,
        message: String,
    },
    /// A pointer or offset points outside the buffer or is misaligned.
    OutOfBounds {
        context: &'static str,
        offset: usize,
        len: usize,
    },
}

impl fmt::Display for SpecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof {
                context,
                offset,
                needed,
                available,
            } => write!(
                f,
                "{context}: unexpected EOF at byte 0x{offset:X} (needed {needed}, available {available})"
            ),
            Self::InvalidMagic {
                context,
                expected,
                actual,
            } => write!(
                f,
                "{context}: invalid magic (expected {expected}, got {actual:02X?})"
            ),
            Self::InvalidField { context, message } => write!(f, "{context}: {message}"),
            Self::OutOfBounds {
                context,
                offset,
                len,
            } => write!(
                f,
                "{context}: offset 0x{offset:X} out of bounds (buffer len 0x{len:X})"
            ),
        }
    }
}

impl std::error::Error for SpecError {}

pub type SpecResult<T> = Result<T, SpecError>;
