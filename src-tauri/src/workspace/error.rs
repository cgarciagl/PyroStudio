use serde::{Serialize, Serializer};
use thiserror::Error;

/// Structured, recoverable workspace errors.
///
/// Errors cross the IPC boundary as `"[CODE] message"` strings so the frontend can
/// branch on the code without parsing localized text. Messages NEVER include secrets
/// and avoid absolute paths unless strictly necessary for recovery.
#[derive(Debug, Error)]
pub enum WorkspaceError {
    #[error("{}", crate::i18n::translate("workspace.error.noActiveWorkspace", &[]))]
    NoActiveWorkspace,

    #[error("{}", crate::i18n::translate("workspace.error.unavailable", &[]))]
    Unavailable,

    #[error("{}", crate::i18n::translate("workspace.error.invalidManifest", &[("value", .0.clone())]))]
    InvalidManifest(String),

    #[error("{}", crate::i18n::translate("workspace.error.incompatibleVersion", &[("found", .found.to_string()), ("supported", .supported.to_string())]))]
    IncompatibleVersion { found: u32, supported: u32 },

    #[error("{}", crate::i18n::translate("workspace.error.alreadyExists", &[]))]
    AlreadyExists,

    #[error("{}", crate::i18n::translate("workspace.error.notAWorkspace", &[]))]
    NotAWorkspace,

    #[error("{}", crate::i18n::translate("workspace.error.invalidId", &[("value", .0.clone())]))]
    InvalidId(String),

    #[error("{}", crate::i18n::translate("workspace.error.pathEscape", &[]))]
    PathEscape,

    #[error("{}", crate::i18n::translate("workspace.error.notFound", &[("value", .0.clone())]))]
    NotFound(String),

    #[error("{}", crate::i18n::translate("workspace.error.conflict", &[("value", .0.clone())]))]
    Conflict(String),

    #[error("{}", crate::i18n::translate("workspace.error.duplicate", &[("value", .0.clone())]))]
    Duplicate(String),

    #[error("{}", crate::i18n::translate("workspace.error.invalidData", &[("value", .0.clone())]))]
    InvalidData(String),

    #[error("{}", crate::i18n::translate("workspace.error.io", &[("value", .0.clone())]))]
    Io(String),
}

impl WorkspaceError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoActiveWorkspace => "WS_NO_ACTIVE",
            Self::Unavailable => "WS_UNAVAILABLE",
            Self::InvalidManifest(_) => "WS_INVALID_MANIFEST",
            Self::IncompatibleVersion { .. } => "WS_INCOMPATIBLE",
            Self::AlreadyExists => "WS_ALREADY_EXISTS",
            Self::NotAWorkspace => "WS_NOT_A_WORKSPACE",
            Self::InvalidId(_) => "WS_INVALID_ID",
            Self::PathEscape => "WS_PATH_ESCAPE",
            Self::NotFound(_) => "WS_NOT_FOUND",
            Self::Conflict(_) => "WS_CONFLICT",
            Self::Duplicate(_) => "WS_DUPLICATE",
            Self::InvalidData(_) => "WS_INVALID_DATA",
            Self::Io(_) => "WS_IO",
        }
    }
}

impl From<std::io::Error> for WorkspaceError {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind;
        match e.kind() {
            ErrorKind::PermissionDenied => Self::Io(crate::tr!("workspace.error.__1").into()),
            ErrorKind::NotFound => Self::Io(crate::tr!("workspace.error.__2").into()),
            _ => Self::Io(e.kind().to_string()),
        }
    }
}

impl From<serde_json::Error> for WorkspaceError {
    fn from(e: serde_json::Error) -> Self {
        Self::InvalidData(crate::tr!("common.workspace_error___3", v0 = e.line()))
    }
}

impl Serialize for WorkspaceError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format!("[{}] {}", self.code(), self))
    }
}

pub type WsResult<T> = Result<T, WorkspaceError>;
