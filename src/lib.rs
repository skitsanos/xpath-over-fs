//! Compile a filesystem XPath expression once and evaluate it against native
//! directories. Each evaluation reads the filesystem afresh and returns owned results.
//!
//! ```
//! use xpath_over_fs::{CompiledQuery, QueryLimits, QueryValue};
//!
//! let query = CompiledQuery::compile("/directory/file[@extension='rs']/@path")?;
//! let limits = QueryLimits { max_depth: Some(1), max_entries: Some(1000) };
//! if let QueryValue::Nodes(matches) = query.evaluate_with_limits(".", limits)? {
//!     println!("{} Rust files in the supplied directory", matches.len());
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! For direct navigation use [`NativeTree`]. The document has one child,
//! the supplied directory. Each directory is listed on first access, so
//! unvisited directories can reflect later changes. This is neither an
//! atomic snapshot nor a sandbox against concurrent path replacement.
//!
//! ```
//! use xpath_over_fs::{NativeTree, NodeKind, TreeError};
//!
//! let tree = NativeTree::open(".")?;
//! let root = tree.root();
//! assert_eq!(root.parent(), Some(tree.document()));
//! assert_eq!(root.attribute("path")?.unwrap().value(), ".");
//! for child in root.children()? {
//!     if child.kind() == NodeKind::Directory {
//!         println!("{}", child.attribute("name")?.unwrap().value());
//!     }
//! }
//! # Ok::<(), TreeError>(())
//! ```

#![forbid(unsafe_code)]

mod native;
mod query;
pub mod structured;
mod tree;

pub use native::{ErrorPolicy, TreeError};
pub use query::{
    CompileError, CompileErrorKind, CompiledQuery, Evaluation, EvaluationError, EvaluationStats,
    QueryLimits, QueryOptions, QueryValue, ResultEntry, ResultNode,
};
#[cfg(feature = "content")]
pub use query::{ContentQuery, ContentStats};
pub use query::{ENTRY_KINDS, function_names};
pub use tree::{ATTRIBUTE_NAMES, Attribute, NativeTree, Node, NodeKind};
