//! Public evaluation boundary. All data crossing it is independent of the tree.

use super::{CompiledQuery, adapter, plan, relations, scan};
use crate::native::Access;
use crate::{ErrorPolicy, NativeTree, NodeKind, TreeError};
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

/// Inclusive limits. By default neither limit is set. Listing a directory
/// discovers all its children before filtering, including nonmatching entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QueryLimits {
    /// The supplied directory has depth zero.
    pub max_depth: Option<usize>,
    /// Count the supplied directory once. Attributes and the document are free.
    pub max_entries: Option<usize>,
}

impl QueryLimits {
    pub(crate) fn resolve_root(self, root: &Path) -> Result<PathBuf, EvaluationError> {
        self.check_root(root)?;
        Ok(crate::native::root_path(root)?)
    }

    fn check_root(self, root: &Path) -> Result<(), EvaluationError> {
        if self.max_entries == Some(0) {
            return Err(EvaluationError::EntryLimit {
                max_entries: 0,
                path: root.to_owned(),
            });
        }
        Ok(())
    }

    pub(super) fn allowance(self, depth: usize, visited: usize) -> usize {
        if self.max_depth.is_some_and(|max| depth >= max) {
            return 0;
        }
        self.max_entries
            .unwrap_or(usize::MAX)
            .saturating_sub(visited)
    }

    pub(super) fn exceeded(self, depth: usize, path: PathBuf) -> EvaluationError {
        if let Some(max_depth) = self.max_depth
            && depth >= max_depth
        {
            return EvaluationError::DepthLimit { max_depth, path };
        }
        EvaluationError::EntryLimit {
            max_entries: self.max_entries.expect("entry budget exhausted"),
            path,
        }
    }
}

/// Everything a caller can choose for one evaluation. The default is unlimited,
/// excludes nothing and fails on the first error.
///
/// ```
/// use xpath_over_fs::{CompiledQuery, ErrorPolicy, QueryOptions};
///
/// let options = QueryOptions {
///     on_error: ErrorPolicy::Skip,
///     exclude: vec!["target".into(), ".git".into()],
///     ..QueryOptions::default()
/// };
/// let query = CompiledQuery::compile("//file[@extension='rs']")?;
/// let evaluation = query.evaluate_with_options(".", &options)?;
/// for error in &evaluation.skipped {
///     eprintln!("skipped: {error}");
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QueryOptions {
    pub limits: QueryLimits,
    pub on_error: ErrorPolicy,
    /// Exact, case-sensitive entry names to leave out at every depth, along with
    /// everything below them. They are never read and use no entry budget. The
    /// supplied root is always kept.
    pub exclude: Vec<OsString>,
}

/// A result with its costs and everything [`ErrorPolicy::Skip`] left out.
#[derive(Clone, Debug)]
pub struct Evaluation {
    pub value: QueryValue,
    pub stats: EvaluationStats,
    /// At most one error of each kind per entry, in path order. Always empty
    /// under [`ErrorPolicy::Fail`].
    pub skipped: Vec<TreeError>,
}

/// Per-evaluation traversal counters. These do not count operating-system calls.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EvaluationStats {
    /// Directory listings, excluding cache hits.
    pub directory_reads: usize,
    /// Attribute metadata lookups, excluding entry classification and cache hits.
    pub metadata_reads: usize,
    /// Peak native entries held by the tree or by the active directory and
    /// pending traversal stack, including deferred size candidates. Excludes the document, attributes, temporary
    /// listings and owned results.
    pub peak_retained_entries: usize,
}

impl EvaluationStats {
    fn of(tree: &NativeTree) -> Self {
        Self {
            directory_reads: tree.directory_reads(),
            metadata_reads: tree.metadata_reads(),
            // Entries are append-only until the evaluation drops the tree.
            peak_retained_entries: tree.entry_count(),
        }
    }
}

/// An owned native entry. Paths retain their operating-system representation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResultEntry {
    pub path: PathBuf,
    pub kind: NodeKind,
    pub depth: usize,
}

/// One item in a document-ordered, duplicate-free XPath node set.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ResultNode {
    Document,
    Entry(ResultEntry),
    Attribute {
        owner: ResultEntry,
        name: &'static str,
        value: String,
    },
}

/// A successful evaluation. No matches produce an empty `Nodes` vector.
#[derive(Clone, Debug, PartialEq)]
pub enum QueryValue {
    Nodes(Vec<ResultNode>),
    Boolean(bool),
    Number(f64),
    String(String),
}

/// The first failure of an evaluation. No partial results are returned.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum EvaluationError {
    Io(TreeError),
    Encoding(TreeError),
    DepthLimit {
        max_depth: usize,
        path: PathBuf,
    },
    EntryLimit {
        max_entries: usize,
        path: PathBuf,
    },
    #[cfg(feature = "content")]
    ContentLimit {
        max_bytes: u64,
        size: u64,
        path: PathBuf,
    },
    XPath(String),
}

impl From<TreeError> for EvaluationError {
    fn from(error: TreeError) -> Self {
        if error.is_encoding_error() {
            Self::Encoding(error)
        } else {
            Self::Io(error)
        }
    }
}

impl fmt::Display for EvaluationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) | Self::Encoding(error) => error.fmt(f),
            Self::DepthLimit { max_depth, path } => {
                write!(f, "depth limit {max_depth} exceeded while listing {path:?}")
            }
            Self::EntryLimit { max_entries, path } => {
                write!(f, "entry limit {max_entries} exceeded at {path:?}")
            }
            #[cfg(feature = "content")]
            Self::ContentLimit {
                max_bytes,
                size,
                path,
            } => {
                write!(
                    f,
                    "content limit of {max_bytes} bytes exceeded by {path:?} ({size} bytes)"
                )
            }
            Self::XPath(message) => write!(f, "XPath evaluation failed: {message}"),
        }
    }
}

impl std::error::Error for EvaluationError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) | Self::Encoding(error) => Some(error),
            _ => None,
        }
    }
}

impl CompiledQuery {
    /// Evaluate against a fresh view of the root. Only metadata and directory listings are read.
    ///
    /// ```
    /// use xpath_over_fs::{CompiledQuery, QueryValue};
    ///
    /// let query = CompiledQuery::compile("string(/directory/@path)")?;
    /// assert_eq!(query.evaluate(".")?, QueryValue::String(".".into()));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn evaluate(&self, root: impl AsRef<Path>) -> Result<QueryValue, EvaluationError> {
        self.evaluate_with_limits(root, QueryLimits::default())
    }

    /// Enforce discovery limits without truncating the tree or returning partial matches.
    pub fn evaluate_with_limits(
        &self,
        root: impl AsRef<Path>,
        limits: QueryLimits,
    ) -> Result<QueryValue, EvaluationError> {
        self.evaluate_with_stats(root, limits)
            .map(|(value, _)| value)
    }

    /// Automatically select a traversal and return its result and costs.
    pub fn evaluate_with_stats(
        &self,
        root: impl AsRef<Path>,
        limits: QueryLimits,
    ) -> Result<(QueryValue, EvaluationStats), EvaluationError> {
        let options = QueryOptions {
            limits,
            ..QueryOptions::default()
        };
        let evaluation = self.evaluate_with_options(root, &options)?;
        Ok((evaluation.value, evaluation.stats))
    }

    /// Automatically select a traversal, with exclusions and a choice of what
    /// to do about unreadable entries.
    pub fn evaluate_with_options(
        &self,
        root: impl AsRef<Path>,
        options: &QueryOptions,
    ) -> Result<Evaluation, EvaluationError> {
        let root = options.limits.resolve_root(root.as_ref())?;
        self.evaluate_resolved(root, options)
    }

    // Both output modes use the same validated root and traversal. Structured
    // output retains the exact base for relative paths, including terminal "..".
    pub(crate) fn evaluate_resolved(
        &self,
        root: PathBuf,
        options: &QueryOptions,
    ) -> Result<Evaluation, EvaluationError> {
        let limits = options.limits;
        let access = Access::new(options.on_error, &options.exclude);
        if let Some(plan) = plan::select(&self.expression) {
            let (value, stats) = scan::evaluate(plan, root, limits, &access)?;
            return Ok(Evaluation {
                value,
                stats,
                skipped: access.into_skipped(),
            });
        }
        let tree = NativeTree::from_root(root, access);
        let value = match relations::select(&self.expression) {
            Some(relation) => relation.evaluate(&tree, limits)?,
            None => self.evaluate_tree(&tree, limits)?,
        };
        Ok(Evaluation {
            value,
            stats: EvaluationStats::of(&tree),
            skipped: tree.into_skipped(),
        })
    }

    /// Bypass specialized traversal to compare results and costs with the
    /// generic XPath evaluator. The same limits and error rules apply.
    pub fn evaluate_reference_with_stats(
        &self,
        root: impl AsRef<Path>,
        limits: QueryLimits,
    ) -> Result<(QueryValue, EvaluationStats), EvaluationError> {
        limits.check_root(root.as_ref())?;
        let tree = NativeTree::open(root)?;
        let value = self.evaluate_tree(&tree, limits)?;
        Ok((value, EvaluationStats::of(&tree)))
    }

    pub(crate) fn evaluate_tree(
        &self,
        tree: &NativeTree,
        limits: QueryLimits,
    ) -> Result<QueryValue, EvaluationError> {
        adapter::evaluate(&self.expression, tree, limits)
    }
}
