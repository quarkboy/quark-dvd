//! DVD-Video elementary stream parsers, compliance validators, MPEG-2 frame decoding,
//! lossless LPCM WAV preparation, Line-21 EIA-608 `.scc` closed captions, and SPU / multi-mode
//! 16:9+4:3 menu subpicture encoding.

pub mod audio;
pub mod cc;
pub mod lpcm;
pub mod menu_modes;
pub mod mpeg2;
pub mod mpeg2_decode;
pub mod spu;
pub mod sub_scripts;

use std::fmt;

/// Severity of an elementary stream compliance finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueSeverity {
    Warning,
    Error,
}

/// A DVD-Video elementary stream compliance diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComplianceIssue {
    pub severity: IssueSeverity,
    pub code: &'static str,
    pub message: String,
}

impl fmt::Display for ComplianceIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sev = match self.severity {
            IssueSeverity::Warning => "WARN",
            IssueSeverity::Error => "ERROR",
        };
        write!(f, "[{sev}] {}: {}", self.code, self.message)
    }
}

/// Errors returned while parsing or building elementary streams.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EsError {
    InvalidStream { kind: &'static str, message: String },
    Spec(quark_spec::SpecError),
}

impl From<quark_spec::SpecError> for EsError {
    fn from(value: quark_spec::SpecError) -> Self {
        Self::Spec(value)
    }
}

impl fmt::Display for EsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidStream { kind, message } => write!(f, "{kind}: {message}"),
            Self::Spec(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for EsError {}

pub type EsResult<T> = Result<T, EsError>;
