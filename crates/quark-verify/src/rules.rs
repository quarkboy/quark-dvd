//! Diagnostic rule registry for `quark-verify`.
//!
//! Provides stable metadata (code, default severity, category, title, spec reference)
//! so Quark Studio and CLI tools can list, filter, and document every compliance check.

use crate::Severity;

/// Logical category of a DVD-Video verification rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleCategory {
    Filesystem,
    IsoUdf,
    Ifo,
    LanguageUnit,
    Pgc,
    Cell,
    Puo,
    Vm,
    Hli,
    VobPstd,
}

impl RuleCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Filesystem => "filesystem",
            Self::IsoUdf => "iso_udf",
            Self::Ifo => "ifo",
            Self::LanguageUnit => "language_unit",
            Self::Pgc => "pgc",
            Self::Cell => "cell",
            Self::Puo => "puo",
            Self::Vm => "vm",
            Self::Hli => "hli",
            Self::VobPstd => "vob_pstd",
        }
    }
}

/// Static metadata describing a single verification rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleMeta {
    pub code: &'static str,
    pub severity: Severity,
    pub category: RuleCategory,
    pub title: &'static str,
    pub spec_ref: &'static str,
}

/// Complete registry of all `quark-verify` diagnostic codes, sorted by code.
pub const RULES: &[RuleMeta] = &[
    RuleMeta {
        code: "DVD-CELL-001",
        severity: Severity::Error,
        category: RuleCategory::Cell,
        title: "Cell start sector exceeds last sector",
        spec_ref: "DVD-Video Book Part 3 §4.3.2",
    },
    RuleMeta {
        code: "DVD-CELL-002",
        severity: Severity::Error,
        category: RuleCategory::Cell,
        title: "Cell first_ilvu_end_sector out of range",
        spec_ref: "DVD-Video Book Part 3 §4.3.2",
    },
    RuleMeta {
        code: "DVD-CELL-003",
        severity: Severity::Error,
        category: RuleCategory::Cell,
        title: "Cell last_vobu_start_sector out of range",
        spec_ref: "DVD-Video Book Part 3 §4.3.2",
    },
    RuleMeta {
        code: "DVD-CELL-004",
        severity: Severity::Warning,
        category: RuleCategory::Cell,
        title: "Cell playback table missing corresponding VOB/Cell ID in C_ADT",
        spec_ref: "DVD-Video Book Part 3 §4.3.2",
    },
    RuleMeta {
        code: "DVD-CELL-005",
        severity: Severity::Warning,
        category: RuleCategory::Cell,
        title: "Cell playback time is zero",
        spec_ref: "DVD-Video Book Part 3 §4.3.2",
    },
    RuleMeta {
        code: "DVD-CELL-006",
        severity: Severity::Error,
        category: RuleCategory::Cell,
        title: "Cell command index exceeds cell command table size",
        spec_ref: "DVD-Video Book Part 3 §4.3.2",
    },
    RuleMeta {
        code: "DVD-CELL-007",
        severity: Severity::Warning,
        category: RuleCategory::Cell,
        title: "Seamless flag set on first cell or across non-contiguous VOB ID",
        spec_ref: "DVD-Video Book Part 3 §4.3.2",
    },
    RuleMeta {
        code: "DVD-CELL-008",
        severity: Severity::Warning,
        category: RuleCategory::Cell,
        title: "Cell still time combined with seamless playback",
        spec_ref: "DVD-Video Book Part 3 §4.3.2",
    },
    RuleMeta {
        code: "DVD-FS-001",
        severity: Severity::Error,
        category: RuleCategory::Filesystem,
        title: "Missing VIDEO_TS.IFO",
        spec_ref: "DVD-Video Book Part 3 §3.1",
    },
    RuleMeta {
        code: "DVD-FS-002",
        severity: Severity::Error,
        category: RuleCategory::Filesystem,
        title: "Missing or mismatched IFO/BUP backup file",
        spec_ref: "DVD-Video Book Part 3 §3.1",
    },
    RuleMeta {
        code: "DVD-FS-003",
        severity: Severity::Error,
        category: RuleCategory::Filesystem,
        title: "VOB file exceeds 1 GiB hardware limit",
        spec_ref: "DVD-Video Book Part 3 §3.1",
    },
    RuleMeta {
        code: "DVD-FS-004",
        severity: Severity::Error,
        category: RuleCategory::Filesystem,
        title: "File size is not a multiple of 2048-byte DVD sector",
        spec_ref: "DVD-Video Book Part 3 §3.1",
    },
    RuleMeta {
        code: "DVD-FS-005",
        severity: Severity::Warning,
        category: RuleCategory::Filesystem,
        title: "Missing VTS IFO or VOB file referenced by VMG",
        spec_ref: "DVD-Video Book Part 3 §3.1",
    },
    RuleMeta {
        code: "DVD-FS-006",
        severity: Severity::Warning,
        category: RuleCategory::Filesystem,
        title: "Orphan or unexpected file in VIDEO_TS",
        spec_ref: "DVD-Video Book Part 3 §3.1",
    },
    RuleMeta {
        code: "DVD-HLI-001",
        severity: Severity::Error,
        category: RuleCategory::Hli,
        title: "HLI button count exceeds hardware maximum of 36",
        spec_ref: "DVD-Video Book Part 3 §4.4.3",
    },
    RuleMeta {
        code: "DVD-HLI-002",
        severity: Severity::Error,
        category: RuleCategory::Hli,
        title: "Button bounding box inverted or out of video frame",
        spec_ref: "DVD-Video Book Part 3 §4.4.3",
    },
    RuleMeta {
        code: "DVD-HLI-003",
        severity: Severity::Warning,
        category: RuleCategory::Hli,
        title: "Overlapping menu button bounding boxes",
        spec_ref: "DVD-Video Book Part 3 §4.4.3",
    },
    RuleMeta {
        code: "DVD-HLI-004",
        severity: Severity::Error,
        category: RuleCategory::Hli,
        title: "Button directional link targets non-existent button ID",
        spec_ref: "DVD-Video Book Part 3 §4.4.3",
    },
    RuleMeta {
        code: "DVD-HLI-005",
        severity: Severity::Warning,
        category: RuleCategory::Hli,
        title: "Unreachable menu button from button 1 via remote navigation",
        spec_ref: "Hardware player compatibility",
    },
    RuleMeta {
        code: "DVD-HLI-006",
        severity: Severity::Error,
        category: RuleCategory::Hli,
        title: "Illegal VM command attached to menu button",
        spec_ref: "DVD-Video Book Part 3 §4.6",
    },
    RuleMeta {
        code: "DVD-HLI-007",
        severity: Severity::Warning,
        category: RuleCategory::Hli,
        title: "Button color scheme index out of range (1..=3)",
        spec_ref: "DVD-Video Book Part 3 §4.4.3",
    },
    RuleMeta {
        code: "DVD-HLI-008",
        severity: Severity::Warning,
        category: RuleCategory::Hli,
        title: "Forced-select or forced-action button ID out of range",
        spec_ref: "DVD-Video Book Part 3 §4.4.3",
    },
    RuleMeta {
        code: "DVD-IFO-001",
        severity: Severity::Error,
        category: RuleCategory::Ifo,
        title: "Failed to parse VMG or VTS IFO binary structure",
        spec_ref: "DVD-Video Book Part 3 §4.1",
    },
    RuleMeta {
        code: "DVD-IFO-002",
        severity: Severity::Error,
        category: RuleCategory::Ifo,
        title: "Invalid title count or VTS count in VMG",
        spec_ref: "DVD-Video Book Part 3 §4.1.1",
    },
    RuleMeta {
        code: "DVD-IFO-003",
        severity: Severity::Error,
        category: RuleCategory::Ifo,
        title: "Title references out-of-range VTS or VTS title number",
        spec_ref: "DVD-Video Book Part 3 §4.1.2",
    },
    RuleMeta {
        code: "DVD-IFO-004",
        severity: Severity::Error,
        category: RuleCategory::Ifo,
        title: "IFO sector pointer mismatch with actual file sizes",
        spec_ref: "DVD-Video Book Part 3 §4.1",
    },
    RuleMeta {
        code: "DVD-IFO-005",
        severity: Severity::Warning,
        category: RuleCategory::Ifo,
        title: "Video standard mismatch across VMG/VTS domains",
        spec_ref: "DVD-Video Book Part 3 §4.1",
    },
    RuleMeta {
        code: "DVD-IFO-006",
        severity: Severity::Error,
        category: RuleCategory::Ifo,
        title: "VOBU_ADMAP entries not strictly increasing",
        spec_ref: "DVD-Video Book Part 3 §4.2.5",
    },
    RuleMeta {
        code: "DVD-IFO-007",
        severity: Severity::Error,
        category: RuleCategory::Ifo,
        title: "C_ADT sector range out of bounds of VOB files",
        spec_ref: "DVD-Video Book Part 3 §4.2.4",
    },
    RuleMeta {
        code: "DVD-IFO-008",
        severity: Severity::Warning,
        category: RuleCategory::Ifo,
        title: "PTT_SRPT chapter entry references invalid PGC or program",
        spec_ref: "DVD-Video Book Part 3 §4.2.2",
    },
    RuleMeta {
        code: "DVD-IFO-010",
        severity: Severity::Warning,
        category: RuleCategory::Ifo,
        title: "TMAPTI time map missing or inconsistent",
        spec_ref: "DVD-Video Book Part 3 §4.2.6",
    },
    RuleMeta {
        code: "DVD-IFO-011",
        severity: Severity::Warning,
        category: RuleCategory::Ifo,
        title: "Audio or subpicture attribute table inconsistency",
        spec_ref: "DVD-Video Book Part 3 §4.2.1",
    },
    RuleMeta {
        code: "DVD-ISO-001",
        severity: Severity::Error,
        category: RuleCategory::IsoUdf,
        title: "Failed to open or parse ISO 9660 / UDF 1.02 image",
        spec_ref: "ECMA-119 / UDF 1.02",
    },
    RuleMeta {
        code: "DVD-ISO-002",
        severity: Severity::Error,
        category: RuleCategory::IsoUdf,
        title: "Missing UDF 1.02 Volume Recognition Sequence or AVDP",
        spec_ref: "UDF 1.02 §2.2",
    },
    RuleMeta {
        code: "DVD-ISO-003",
        severity: Severity::Warning,
        category: RuleCategory::IsoUdf,
        title: "ISO/UDF file extent order violates DVD-Video sector layout",
        spec_ref: "DVD-Video Book Part 3 §3.2",
    },
    RuleMeta {
        code: "DVD-LU-001",
        severity: Severity::Warning,
        category: RuleCategory::LanguageUnit,
        title: "Duplicate language code in menu PGCI_UT",
        spec_ref: "DVD-Video Book Part 3 §4.1.4",
    },
    RuleMeta {
        code: "DVD-LU-002",
        severity: Severity::Warning,
        category: RuleCategory::LanguageUnit,
        title: "Duplicate menu entry type within a language unit",
        spec_ref: "DVD-Video Book Part 3 §4.1.4",
    },
    RuleMeta {
        code: "DVD-LU-003",
        severity: Severity::Warning,
        category: RuleCategory::LanguageUnit,
        title: "Missing Root menu entry in VTSM language unit",
        spec_ref: "DVD-Video Book Part 3 §4.2.3",
    },
    RuleMeta {
        code: "DVD-LU-004",
        severity: Severity::Warning,
        category: RuleCategory::LanguageUnit,
        title: "Language unit menu existence flags disagree with PGC entries",
        spec_ref: "DVD-Video Book Part 3 §4.1.4",
    },
    RuleMeta {
        code: "DVD-PGC-002",
        severity: Severity::Error,
        category: RuleCategory::Pgc,
        title: "PGC total commands exceed hardware limit of 128",
        spec_ref: "DVD-Video Book Part 3 §4.3.1",
    },
    RuleMeta {
        code: "DVD-PGC-003",
        severity: Severity::Error,
        category: RuleCategory::Pgc,
        title: "PGC program map entry exceeds cell count",
        spec_ref: "DVD-Video Book Part 3 §4.3.1",
    },
    RuleMeta {
        code: "DVD-PGC-004",
        severity: Severity::Warning,
        category: RuleCategory::Pgc,
        title: "PGC program map is not monotonically increasing",
        spec_ref: "DVD-Video Book Part 3 §4.3.1",
    },
    RuleMeta {
        code: "DVD-PGC-005",
        severity: Severity::Warning,
        category: RuleCategory::Pgc,
        title: "PGC next/prev/goup pointer targets out-of-range PGC",
        spec_ref: "DVD-Video Book Part 3 §4.3.1",
    },
    RuleMeta {
        code: "DVD-PGC-010",
        severity: Severity::Warning,
        category: RuleCategory::Pgc,
        title: "Dummy PGC has non-zero playback time or still time",
        spec_ref: "Hardware player compatibility",
    },
    RuleMeta {
        code: "DVD-PGC-011",
        severity: Severity::Warning,
        category: RuleCategory::Pgc,
        title: "PGC playback time disagrees with sum of cell durations",
        spec_ref: "DVD-Video Book Part 3 §4.3.1",
    },
    RuleMeta {
        code: "DVD-PGC-012",
        severity: Severity::Warning,
        category: RuleCategory::Pgc,
        title: "PGC stream control enables non-existent audio/subpicture stream",
        spec_ref: "DVD-Video Book Part 3 §4.3.1",
    },
    RuleMeta {
        code: "DVD-PGC-013",
        severity: Severity::Warning,
        category: RuleCategory::Pgc,
        title: "Unreferenced PGC in domain",
        spec_ref: "Hardware player compatibility",
    },
    RuleMeta {
        code: "DVD-PGC-014",
        severity: Severity::Warning,
        category: RuleCategory::Pgc,
        title: "Dead-end PGC with no post-commands and no next PGC",
        spec_ref: "Hardware player compatibility",
    },
    RuleMeta {
        code: "DVD-PGC-015",
        severity: Severity::Warning,
        category: RuleCategory::Pgc,
        title: "First-Play PGC has no pre-commands to enter disc navigation",
        spec_ref: "DVD-Video Book Part 3 §4.1.1",
    },
    RuleMeta {
        code: "DVD-PUO-001",
        severity: Severity::Info,
        category: RuleCategory::Puo,
        title: "Prohibited User Operations mask restricts standard playback controls",
        spec_ref: "DVD-Video Book Part 3 §4.3.1",
    },
    RuleMeta {
        code: "DVD-VM-001",
        severity: Severity::Error,
        category: RuleCategory::Vm,
        title: "Unrecognized or invalid DVD VM instruction encoding",
        spec_ref: "DVD-Video Book Part 3 §4.6",
    },
    RuleMeta {
        code: "DVD-VM-010",
        severity: Severity::Error,
        category: RuleCategory::Vm,
        title: "VM Jump/Call instruction illegal in current execution domain",
        spec_ref: "DVD-Video Book Part 3 §4.6.2",
    },
    RuleMeta {
        code: "DVD-VM-011",
        severity: Severity::Error,
        category: RuleCategory::Vm,
        title: "VM Jump/Call targets out-of-range Title, VTS, or PGC",
        spec_ref: "DVD-Video Book Part 3 §4.6.2",
    },
    RuleMeta {
        code: "DVD-VM-012",
        severity: Severity::Error,
        category: RuleCategory::Vm,
        title: "VM Link instruction illegal in First-Play or current domain",
        spec_ref: "DVD-Video Book Part 3 §4.6.2",
    },
    RuleMeta {
        code: "DVD-VM-013",
        severity: Severity::Error,
        category: RuleCategory::Vm,
        title: "VM Goto target line out of bounds",
        spec_ref: "DVD-Video Book Part 3 §4.6.1",
    },
    RuleMeta {
        code: "DVD-VM-014",
        severity: Severity::Warning,
        category: RuleCategory::Vm,
        title: "VM Goto targets itself (potential infinite loop)",
        spec_ref: "Hardware player compatibility",
    },
    RuleMeta {
        code: "DVD-VM-015",
        severity: Severity::Warning,
        category: RuleCategory::Vm,
        title: "VM SetSTN selects audio or subpicture stream beyond VTS stream count",
        spec_ref: "DVD-Video Book Part 3 §4.6.3",
    },
    RuleMeta {
        code: "DVD-VM-016",
        severity: Severity::Warning,
        category: RuleCategory::Vm,
        title: "VM SetHL_BTN selects button index out of range (1..=36)",
        spec_ref: "DVD-Video Book Part 3 §4.6.3",
    },
    RuleMeta {
        code: "DVD-VM-020",
        severity: Severity::Warning,
        category: RuleCategory::Vm,
        title: "Unreachable VM command after unconditional jump/link/exit",
        spec_ref: "Hardware player compatibility",
    },
    RuleMeta {
        code: "DVD-VM-021",
        severity: Severity::Error,
        category: RuleCategory::Vm,
        title: "CallSS used outside VTS Title domain",
        spec_ref: "DVD-Video Book Part 3 §4.6.2",
    },
    RuleMeta {
        code: "DVD-VM-022",
        severity: Severity::Error,
        category: RuleCategory::Vm,
        title: "RSM (Resume) used outside Menu domain",
        spec_ref: "DVD-Video Book Part 3 §4.6.2",
    },
    RuleMeta {
        code: "DVD-VM-023",
        severity: Severity::Warning,
        category: RuleCategory::Vm,
        title: "Break used outside Pre/Post command table",
        spec_ref: "DVD-Video Book Part 3 §4.6.1",
    },
    RuleMeta {
        code: "DVD-VM-024",
        severity: Severity::Error,
        category: RuleCategory::Vm,
        title: "LinkPGCN targets out-of-range PGC in domain",
        spec_ref: "DVD-Video Book Part 3 §4.6.2",
    },
    RuleMeta {
        code: "DVD-VM-025",
        severity: Severity::Warning,
        category: RuleCategory::Vm,
        title: "LinkTailPGC used in Post-command table",
        spec_ref: "Hardware player compatibility",
    },
    RuleMeta {
        code: "DVD-VM-026",
        severity: Severity::Warning,
        category: RuleCategory::Vm,
        title: "SetHL_BTN value is not a multiple of 1024",
        spec_ref: "DVD-Video Book Part 3 §4.6.3",
    },
    RuleMeta {
        code: "DVD-VM-027",
        severity: Severity::Warning,
        category: RuleCategory::Vm,
        title: "SetTmpPML used outside allowed domain",
        spec_ref: "DVD-Video Book Part 3 §4.6.3",
    },
    RuleMeta {
        code: "DVD-VM-028",
        severity: Severity::Warning,
        category: RuleCategory::Vm,
        title: "GPRM read before any write across disc",
        spec_ref: "Static VM analysis",
    },
    RuleMeta {
        code: "DVD-VM-029",
        severity: Severity::Info,
        category: RuleCategory::Vm,
        title: "GPRM written but never read across disc",
        spec_ref: "Static VM analysis",
    },
    RuleMeta {
        code: "DVD-VOB-000",
        severity: Severity::Error,
        category: RuleCategory::VobPstd,
        title: "VOB file cannot be read or is empty",
        spec_ref: "DVD-Video Book Part 3 §5.1",
    },
    RuleMeta {
        code: "DVD-VOB-001",
        severity: Severity::Error,
        category: RuleCategory::VobPstd,
        title: "Expected NV_PCK at VOBU start sector",
        spec_ref: "DVD-Video Book Part 3 §4.4",
    },
    RuleMeta {
        code: "DVD-VOB-002",
        severity: Severity::Error,
        category: RuleCategory::VobPstd,
        title: "NV_PCK self-pointer (nv_pck_lbn) does not match sector offset",
        spec_ref: "DVD-Video Book Part 3 §4.4.1",
    },
    RuleMeta {
        code: "DVD-VOB-003",
        severity: Severity::Error,
        category: RuleCategory::VobPstd,
        title: "VOBU_EA pointer exceeds VOB bounds or next VOBU",
        spec_ref: "DVD-Video Book Part 3 §4.4.2",
    },
    RuleMeta {
        code: "DVD-VOB-004",
        severity: Severity::Error,
        category: RuleCategory::VobPstd,
        title: "VOBU presentation start/end times (vobu_s_ptm / vobu_e_ptm) invalid",
        spec_ref: "DVD-Video Book Part 3 §4.4.1",
    },
    RuleMeta {
        code: "DVD-VOB-005",
        severity: Severity::Warning,
        category: RuleCategory::VobPstd,
        title: "VOBU duration outside 0.4s..1.0s DVD-Video window",
        spec_ref: "DVD-Video Book Part 3 §5.1",
    },
    RuleMeta {
        code: "DVD-VOB-006",
        severity: Severity::Error,
        category: RuleCategory::VobPstd,
        title: "VOBU_SRI forward/backward search pointer invalid",
        spec_ref: "DVD-Video Book Part 3 §4.4.2",
    },
    RuleMeta {
        code: "DVD-VOB-007",
        severity: Severity::Error,
        category: RuleCategory::VobPstd,
        title: "MPEG-2 Program Stream pack header or SCR invalid",
        spec_ref: "ISO/IEC 13818-1 / DVD Book Part 3",
    },
    RuleMeta {
        code: "DVD-VOB-008",
        severity: Severity::Error,
        category: RuleCategory::VobPstd,
        title: "Program mux rate differs from 10.08 Mbps (25200)",
        spec_ref: "DVD-Video Book Part 3 §5.1",
    },
    RuleMeta {
        code: "DVD-VOB-009",
        severity: Severity::Warning,
        category: RuleCategory::VobPstd,
        title: "Non-monotonic SCR between consecutive VOB packs",
        spec_ref: "ISO/IEC 13818-1 §2.5.3",
    },
    RuleMeta {
        code: "DVD-VOB-010",
        severity: Severity::Warning,
        category: RuleCategory::VobPstd,
        title: "VOBU reference frame pointers (vobu_1stref_ea) invalid",
        spec_ref: "DVD-Video Book Part 3 §4.4.2",
    },
    RuleMeta {
        code: "DVD-VOB-011",
        severity: Severity::Error,
        category: RuleCategory::VobPstd,
        title: "P-STD hardware decoder buffer underflow",
        spec_ref: "DVD-Video Book Part 3 §5.2",
    },
    RuleMeta {
        code: "DVD-VOB-012",
        severity: Severity::Error,
        category: RuleCategory::VobPstd,
        title: "P-STD hardware decoder buffer overflow",
        spec_ref: "DVD-Video Book Part 3 §5.2",
    },
    RuleMeta {
        code: "DVD-VOB-013",
        severity: Severity::Error,
        category: RuleCategory::VobPstd,
        title: "Instantaneous mux bitrate exceeds 10.08 Mbps DVD-Video ceiling",
        spec_ref: "DVD-Video Book Part 3 §5.1",
    },
];

/// Looks up static metadata for a diagnostic code.
pub fn rule_by_code(code: &str) -> Option<&'static RuleMeta> {
    RULES
        .binary_search_by_key(&code, |r| r.code)
        .ok()
        .map(|idx| &RULES[idx])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn rule_codes_are_unique_and_sorted() {
        let mut seen = HashSet::new();
        for w in RULES.windows(2) {
            assert!(
                w[0].code < w[1].code,
                "RULES not strictly sorted: {} >= {}",
                w[0].code,
                w[1].code
            );
        }
        for r in RULES {
            assert!(seen.insert(r.code), "duplicate rule code: {}", r.code);
            assert_eq!(rule_by_code(r.code), Some(r));
        }
    }
}
