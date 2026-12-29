use super::path::RelativePath;
use crate::{CompileError, CompileErrorKind, EvaluationError, TreeError};
use serde::Serialize;
use std::path::Path;

/// Stable diagnostic categories in schema version 1.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Code {
    Usage,
    Syntax,
    Unsupported,
    Io,
    Encoding,
    Evaluation,
    DepthLimit,
    EntryLimit,
    Output,
}

/// Transport-independent error details. Missing context is omitted on the wire.
#[derive(Debug, Serialize)]
pub struct Diagnostic {
    pub code: Code,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<RelativePath>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<usize>,
}

impl From<&CompileError> for Diagnostic {
    fn from(error: &CompileError) -> Self {
        let code = match error.kind() {
            CompileErrorKind::Syntax => Code::Syntax,
            _ => Code::Unsupported,
        };
        let mut diagnostic = Self::new(code, error.message());
        diagnostic.offset = error.offset();
        diagnostic
    }
}

impl Diagnostic {
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            operation: None,
            path: None,
            offset: None,
            limit: None,
        }
    }

    pub(super) fn tree(root: Option<&Path>, error: &TreeError) -> Self {
        let code = if error.is_encoding_error() {
            Code::Encoding
        } else {
            Code::Io
        };
        // TreeError's Display includes the absolute path. Use only its cause.
        let mut diagnostic = Self::new(code, error.io_error().to_string());
        diagnostic.operation = Some(error.operation());
        diagnostic.path = Some(relative(root, error.path()));
        diagnostic
    }

    pub(super) fn evaluation(root: Option<&Path>, error: EvaluationError) -> Self {
        use EvaluationError::*;
        let (code, name, limit, path) = match error {
            Io(e) | Encoding(e) => return Self::tree(root, &e),
            XPath(message) => return Self::new(Code::Evaluation, message),
            EntryLimit { max_entries, path } => (Code::EntryLimit, "entry", max_entries, path),
            DepthLimit { max_depth, path } => (Code::DepthLimit, "depth", max_depth, path),
            #[cfg(feature = "content")]
            ContentLimit { .. } => unreachable!("metadata queries cannot request content"),
        };
        let mut diagnostic = Self::new(code, format!("{name} limit {limit} exceeded"));
        diagnostic.limit = Some(limit);
        diagnostic.path = Some(relative(root, &path));
        diagnostic
    }
}

// Until root validation completes, the only path that can fail is the root itself.
fn relative(root: Option<&Path>, path: &Path) -> RelativePath {
    root.map_or_else(RelativePath::root, |base| RelativePath::new(base, path))
}
