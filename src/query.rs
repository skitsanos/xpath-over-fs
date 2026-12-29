//! Root-independent compilation and per-root XPath evaluation.

mod adapter;
#[cfg(feature = "content")]
mod content;
#[path = "../vendor/xpath-eval/mod.rs"]
mod engine;
#[cfg(feature = "content")]
pub use content::{ContentQuery, ContentStats};
mod error;
mod evaluation;
mod plan;
mod profile;
pub use profile::{ENTRY_KINDS, function_names};
mod relations;
mod scan;

// Private name test introduced only after validation. "*" is not a legal QName.
const ANY_ATTRIBUTE: &str = "*";

pub use error::{CompileError, CompileErrorKind};
pub use evaluation::{
    Evaluation, EvaluationError, EvaluationStats, QueryLimits, QueryOptions, QueryValue,
    ResultEntry, ResultNode,
};

use std::fmt;
use std::sync::Arc;

/// A parsed and validated XPath expression, independent of any filesystem tree.
///
/// Compilation checks every branch, including predicates and function arguments.
/// Clones share the immutable expression and source text.
///
/// ```
/// use xpath_over_fs::{CompiledQuery, CompileErrorKind};
///
/// let query = CompiledQuery::compile("//file[@extension='rs']")?;
/// assert_eq!(query.source(), "//file[@extension='rs']");
///
/// let error = CompiledQuery::compile("true() or matches('a', 'a')").unwrap_err();
/// assert_eq!(error.kind(), CompileErrorKind::UnsupportedFunction);
/// # Ok::<(), xpath_over_fs::CompileError>(())
/// ```
#[derive(Clone, PartialEq)]
pub struct CompiledQuery {
    source: Arc<str>,
    expression: Arc<xpath_eval::Expr>,
}

impl CompiledQuery {
    /// Parse XPath 1.0 and enforce the filesystem profile without accessing a root.
    pub fn compile(source: &str) -> Result<Self, CompileError> {
        Self::validated(source, parse(source)?)
    }

    fn validated(source: &str, mut expression: xpath_eval::Expr) -> Result<Self, CompileError> {
        profile::validate(source, &mut expression)?;
        Ok(Self {
            source: Arc::from(source),
            expression: Arc::new(expression),
        })
    }

    /// The original UTF-8 expression, including whitespace.
    pub fn source(&self) -> &str {
        &self.source
    }
}

impl fmt::Debug for CompiledQuery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CompiledQuery")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

fn parse(source: &str) -> Result<xpath_eval::Expr, CompileError> {
    xpath_eval::parse(source).map_err(|error| CompileError::syntax(error.position, error.message))
}
