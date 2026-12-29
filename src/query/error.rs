use std::fmt;

/// The reason a query could not be compiled.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum CompileErrorKind {
    Syntax,
    UnknownEntryKind,
    UnknownAttribute,
    UnsupportedAxis,
    UnsupportedNodeTest,
    UnsupportedNamespace,
    UnsupportedVariable,
    UnsupportedFunction,
    InvalidArity,
    ExpectedNodeSet,
}

/// An XPath syntax or profile error. Locations are zero-based UTF-8 byte offsets.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CompileError {
    kind: CompileErrorKind,
    offset: Option<usize>,
    message: String,
}

impl CompileError {
    pub(super) fn syntax(offset: usize, message: String) -> Self {
        Self {
            kind: CompileErrorKind::Syntax,
            offset: Some(offset),
            message,
        }
    }

    pub(super) fn profile(
        source: &str,
        kind: CompileErrorKind,
        token: &str,
        message: String,
    ) -> Self {
        Self {
            kind,
            offset: unique_offset(source, token),
            message,
        }
    }

    pub fn kind(&self) -> CompileErrorKind {
        self.kind
    }

    /// The parser location or a uniquely identifiable profile violation.
    /// Ambiguous locations are omitted because the AST has no source spans.
    pub fn offset(&self) -> Option<usize> {
        self.offset
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for CompileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)?;
        if let Some(offset) = self.offset {
            write!(f, " at byte {offset}")?;
        }
        Ok(())
    }
}

impl std::error::Error for CompileError {}

// Used only after a profile violation. The AST supplies the offending name.
// Skip string literals and never guess between repeated occurrences.
fn unique_offset(source: &str, token: &str) -> Option<usize> {
    let mut rest = source;
    let mut found = None;
    loop {
        let end = rest.find(['\'', '"']).unwrap_or(rest.len());
        for (index, _) in rest[..end].match_indices(token) {
            let offset = source.len() - rest.len() + index;
            if found.replace(offset).is_some() {
                return None;
            }
        }
        let Some(quote) = rest[end..].chars().next() else {
            return found;
        };
        rest = rest[end + 1..].split_once(quote)?.1;
    }
}
