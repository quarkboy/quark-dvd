//! Shared filesystem, encoding, and constant helpers for `quark-studio-bridge`.

use std::fs::{self, File};
use std::io::Read as _;
use std::path::Path;

use quark_spec::vm::VmCommand;

/// Maximum sector count of a single-layer DVD-5 disc.
pub const DVD5_MAX_SECTORS: u32 = 2_295_104;

/// Maximum sectors read from a menu cell when decoding its opening I-frame preview.
pub const MAX_MENU_PREVIEW_SECTORS: u32 = 512;

/// Maximum image file size allowed for WebView data-URL previews (20 MiB).
pub const MAX_IMAGE_DATA_URL_BYTES: usize = 20 * 1024 * 1024;

/// Maximum prefix read when probing elementary streams (16 MiB) so multi-GB assets don't OOM.
pub const ASSET_PROBE_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// Ensures the parent directory of `path` exists before writing a file.
pub fn ensure_parent_dir(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }
    Ok(())
}

/// Returns the lowercase file extension without a leading dot, or an empty string.
pub fn ext_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map_or_default(str::to_ascii_lowercase)
}

/// Reads at most `max_bytes` from `path` along with the file's total byte length.
pub fn read_prefix(path: &Path, max_bytes: u64) -> Result<(Vec<u8>, u64), String> {
    let meta_len = fs::metadata(path)
        .map_err(|e| format!("stat {}: {e}", path.display()))?
        .len();
    let mut f = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let cap = usize::try_from(meta_len.min(max_bytes)).unwrap_or(0);
    let mut buf = Vec::with_capacity(cap);
    f.by_ref()
        .take(max_bytes)
        .read_to_end(&mut buf)
        .map_err(|e| format!("read {}: {e}", path.display()))?;
    Ok((buf, meta_len))
}

/// Disassembles a single 8-byte DVD VM command into a human-readable string.
pub fn disasm_cmd(cmd: VmCommand) -> String {
    quark_vm::isa::decode(cmd).map_or_else(|_| cmd.disassemble(), |inst| inst.to_string())
}

/// Pure-Rust RFC 4648 Base64 encoder for WebView `data:` URIs.
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}
