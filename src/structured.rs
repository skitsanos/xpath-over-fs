//! Versioned, serializable filesystem results for CLI and agent transports.
//! No display parsing, content reads or protocol-specific error handling.

mod diagnostic;
mod path;

pub use diagnostic::{Code, Diagnostic};
use path::RelativePath;

use crate::{CompiledQuery, QueryOptions, QueryValue, ResultEntry, ResultNode};
use serde::{Serialize, Serializer};
use std::path::{Path, PathBuf};

/// Wire format version, independent of the crate version.
pub const VERSION: u8 = 1;

/// An owned evaluation with relative diagnostics in native path order.
pub struct Report {
    root: PathBuf,
    value: QueryValue,
    /// Adapter costs, excluded from the wire value.
    pub stats: crate::EvaluationStats,
    pub skipped: Vec<Diagnostic>,
}

/// Evaluate a compiled metadata query once, retaining its exact base path.
/// Compilation errors can be converted separately using `Diagnostic::from`.
pub fn evaluate(
    query: &CompiledQuery,
    root: impl AsRef<Path>,
    options: &QueryOptions,
) -> Result<Report, Diagnostic> {
    let root = options
        .limits
        .resolve_root(root.as_ref())
        .map_err(|error| Diagnostic::evaluation(None, error))?;
    let evaluation = query
        .evaluate_resolved(root.clone(), options)
        .map_err(|error| Diagnostic::evaluation(Some(&root), error))?;
    let skipped = evaluation
        .skipped
        .iter()
        .map(|error| Diagnostic::tree(Some(&root), error))
        .collect();
    Ok(Report {
        root,
        stats: evaluation.stats,
        value: evaluation.value,
        skipped,
    })
}

impl Report {
    /// Number of nodes in the completed result, or `None` for a scalar.
    /// Consumers can reject oversized collections before serializing them.
    pub fn node_count(&self) -> Option<usize> {
        match &self.value {
            QueryValue::Nodes(nodes) => Some(nodes.len()),
            _ => None,
        }
    }

    /// Borrow the typed result without constructing a second tree of JSON values.
    pub fn result(&self) -> impl Serialize + '_ {
        match &self.value {
            QueryValue::Boolean(value) => Value::Boolean(*value),
            QueryValue::String(value) => Value::String(value),
            QueryValue::Number(value) => Value::Number(number(*value)),
            QueryValue::Nodes(nodes) => Value::Nodes(Nodes {
                root: &self.root,
                nodes,
            }),
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "type", content = "value", rename_all = "lowercase")]
enum Value<'a> {
    Boolean(bool),
    String(&'a str),
    Number(Number),
    Nodes(Nodes<'a>),
}

#[derive(Serialize)]
#[serde(untagged)]
enum Number {
    Finite(f64),
    Special(&'static str),
}

fn number(value: f64) -> Number {
    if value.is_nan() {
        Number::Special("NaN")
    } else if value == f64::INFINITY {
        Number::Special("Infinity")
    } else if value == f64::NEG_INFINITY {
        Number::Special("-Infinity")
    } else if value == 0.0 && value.is_sign_negative() {
        Number::Special("-0")
    } else {
        Number::Finite(value)
    }
}

struct Nodes<'a> {
    root: &'a Path,
    nodes: &'a [ResultNode],
}

impl Serialize for Nodes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.nodes.iter().map(|node| match node {
            ResultNode::Document => Node::Document,
            ResultNode::Entry(entry) => Node::Entry(Entry::new(self.root, entry)),
            ResultNode::Attribute { owner, name, value } => Node::Attribute {
                owner: Entry::new(self.root, owner),
                name,
                value,
            },
        }))
    }
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Node<'a> {
    Document,
    Entry(Entry),
    Attribute {
        owner: Entry,
        name: &'static str,
        value: &'a str,
    },
}

#[derive(Serialize)]
struct Entry {
    kind: &'static str,
    depth: usize,
    path: RelativePath,
}

impl Entry {
    fn new(root: &Path, entry: &ResultEntry) -> Self {
        Self {
            kind: entry.kind.local_name().expect("native entries have a kind"),
            depth: entry.depth,
            path: RelativePath::new(root, &entry.path),
        }
    }
}
