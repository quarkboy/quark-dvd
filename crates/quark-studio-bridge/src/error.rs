//! Typed error model for `quark-studio-bridge`.

use std::fmt;

use quark_json::{JsonWriter, ToJson};

/// Broad error category returned across the Studio IPC boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BridgeErrorKind {
    Io,
    Parse,
    Invalid,
    Encode,
    NotFound,
}

impl BridgeErrorKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Io => "io",
            Self::Parse => "parse",
            Self::Invalid => "invalid",
            Self::Encode => "encode",
            Self::NotFound => "not_found",
        }
    }
}

/// Structured error produced by Studio bridge operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeError {
    pub kind: BridgeErrorKind,
    pub message: String,
    pub path: Option<String>,
}

impl BridgeError {
    pub fn new(kind: BridgeErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            path: None,
        }
    }

    pub fn with_path(
        kind: BridgeErrorKind,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            message: message.into(),
            path: Some(path.into()),
        }
    }

    pub fn io(message: impl Into<String>) -> Self {
        Self::new(BridgeErrorKind::Io, message)
    }

    pub fn parse(message: impl Into<String>) -> Self {
        Self::new(BridgeErrorKind::Parse, message)
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(BridgeErrorKind::Invalid, message)
    }

    pub fn encode(message: impl Into<String>) -> Self {
        Self::new(BridgeErrorKind::Encode, message)
    }
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(p) = &self.path {
            write!(f, "{}: {p}", self.message)
        } else {
            f.write_str(&self.message)
        }
    }
}

impl std::error::Error for BridgeError {}

impl From<BridgeError> for String {
    fn from(e: BridgeError) -> Self {
        e.to_string()
    }
}

impl From<String> for BridgeError {
    fn from(message: String) -> Self {
        Self::new(BridgeErrorKind::Invalid, message)
    }
}

impl ToJson for BridgeError {
    fn write_json(&self, w: &mut JsonWriter) {
        w.object(|o| {
            o.field("kind", self.kind.as_str());
            o.field("message", &self.message);
            o.field("path", self.path.as_deref());
        });
    }
}
