//! Verification report, diagnostic, and P-STD telemetry types.

use std::fmt;

/// Severity of a verification diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Info => f.write_str("INFO"),
            Self::Warning => f.write_str("WARN"),
            Self::Error => f.write_str("ERROR"),
        }
    }
}

/// A single DVD-Video compliance diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: &'static str,
    pub location: String,
    pub message: String,
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {} ({}): {}",
            self.severity, self.code, self.location, self.message
        )
    }
}

/// One time-sampled point for hardware playback bitrate & P-STD buffer graphing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PstdTelemetryPoint {
    pub time_sec: f64,
    pub mux_mbps: f64,
    pub video_mbps: f64,
    pub video_buf_pct: f64,
    pub audio_buf_pct: f64,
    pub spu_buf_pct: f64,
}

#[derive(Debug, Clone)]
pub struct VobTimeline {
    pub label: String,
    pub packs: usize,
    pub samples: Vec<PstdTelemetryPoint>,
}

/// Hardware P-STD buffer & sliding-window bitrate analysis summary.
#[derive(Debug, Default, Clone)]
pub struct PstdAnalysis {
    pub total_packs: usize,
    pub peak_mux_mbps: f64,
    pub peak_video_mbps: f64,
    pub peak_video_buf_bytes: usize,
    pub peak_audio_buf_bytes: usize,
    pub peak_spu_buf_bytes: usize,
    pub underflow_count: usize,
    pub overflow_count: usize,
    pub timelines: Vec<VobTimeline>,
    pub samples: Vec<PstdTelemetryPoint>,
}

/// Aggregate result of verifying a DVD-Video directory or disc.
#[derive(Debug, Default, Clone)]
pub struct VerificationReport {
    pub diagnostics: Vec<Diagnostic>,
    pub pstd_analysis: PstdAnalysis,
}

impl VerificationReport {
    pub fn push(
        &mut self,
        severity: Severity,
        code: &'static str,
        location: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.diagnostics.push(Diagnostic {
            severity,
            code,
            location: location.into(),
            message: message.into(),
        });
    }

    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count()
    }

    pub fn is_ok(&self) -> bool {
        self.error_count() == 0
    }
}
