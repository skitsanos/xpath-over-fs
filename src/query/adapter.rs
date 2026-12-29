//! Bridge fallible native access to xpath-eval's infallible node interface.

use super::engine::{EvaluationContext, Value};
use super::{ANY_ATTRIBUTE, EvaluationError, QueryLimits, QueryValue, ResultEntry, ResultNode};
use crate::{ATTRIBUTE_NAMES, NativeTree, Node, NodeKind};
use std::cell::OnceCell;
use std::cmp::Ordering;
use xpath_eval::{ExpandedName, Expr, Node as XPathNode, NodeKind as Kind};

struct Session<'a> {
    tree: &'a NativeTree,
    limits: QueryLimits,
    failure: OnceCell<EvaluationError>,
}

impl Session<'_> {
    // All fallible adapter access goes through this gate. The evaluator may keep
    // walking cached handles after an error, but cannot trigger another read.
    fn attempt<T>(&self, read: impl FnOnce() -> Result<T, EvaluationError>) -> Option<T> {
        if self.failure.get().is_some() {
            return None;
        }
        match read() {
            Ok(value) => Some(value),
            Err(error) => {
                let _ = self.failure.set(error);
                None
            }
        }
    }

    fn children<'a>(
        &self,
        node: Node<'a>,
    ) -> Result<impl Iterator<Item = Node<'a>> + 'a, EvaluationError> {
        let depth = node.depth().unwrap_or_default();
        let allowance = self.limits.allowance(depth, self.tree.entry_count());
        // At the boundary, an empty directory is still a valid empty result.
        if let Some(children) = node.bounded_children(allowance) {
            return Ok(children?);
        }
        let path = node
            .path()
            .expect("only native directories require listing");
        Err(self.limits.exceeded(depth, path))
    }
}

#[derive(Clone, Copy)]
struct Handle<'a> {
    session: &'a Session<'a>,
    entry: Node<'a>,
    attribute: Option<&'static str>,
}

impl PartialEq for Handle<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.entry == other.entry && self.attribute == other.attribute
    }
}

impl Eq for Handle<'_> {}

impl Handle<'_> {
    fn local_name(self) -> Option<&'static str> {
        if let Some(name) = self.attribute {
            return Some(name);
        }
        match self.entry.kind() {
            NodeKind::Document => None,
            NodeKind::Directory => Some("directory"),
            NodeKind::File => Some("file"),
            NodeKind::Symlink => Some("symlink"),
            NodeKind::Other => Some("other"),
        }
    }

    fn value(self, name: &str) -> Result<String, EvaluationError> {
        self.entry
            .attribute(name)?
            .map(crate::Attribute::into_value)
            .ok_or_else(|| EvaluationError::XPath(format!("missing selected attribute @{name}")))
    }

    fn into_owned(self) -> Result<ResultNode, EvaluationError> {
        let Some(path) = self.entry.path() else {
            return Ok(ResultNode::Document);
        };
        let owner = ResultEntry {
            path,
            kind: self.entry.kind(),
            depth: self.entry.depth().expect("native entries have a depth"),
        };
        match self.attribute {
            Some(name) => Ok(ResultNode::Attribute {
                owner,
                name,
                value: self.value(name)?,
            }),
            None => Ok(ResultNode::Entry(owner)),
        }
    }
}

impl<'a> XPathNode<'a> for Handle<'a> {
    fn kind(self) -> Kind {
        if self.attribute.is_some() {
            Kind::Attribute
        } else if self.entry.kind() == NodeKind::Document {
            Kind::Root
        } else {
            Kind::Element
        }
    }

    fn parent(self) -> Option<Self> {
        if self.attribute.is_some() {
            return Some(Self {
                attribute: None,
                ..self
            });
        }
        self.entry.parent().map(|entry| Self { entry, ..self })
    }

    fn children(self) -> impl Iterator<Item = Self> + 'a {
        let children = if self.attribute.is_none() {
            self.session.attempt(|| self.session.children(self.entry))
        } else {
            None
        };
        children
            .into_iter()
            .flatten()
            .map(move |entry| Self { entry, ..self })
    }

    fn attributes(self) -> impl Iterator<Item = Self> + 'a {
        // Candidate handles are cheap. has_expanded_name checks existence only
        // after matching the requested name, including the private wildcard.
        let enabled = self.kind() == Kind::Element && self.session.failure.get().is_none();
        ATTRIBUTE_NAMES
            .into_iter()
            .filter(move |_| enabled)
            .map(move |name| Self {
                attribute: Some(name),
                ..self
            })
    }

    fn namespaces(self) -> impl Iterator<Item = Self> + 'a {
        std::iter::empty()
    }

    fn expanded_name(self) -> Option<ExpandedName> {
        self.local_name().map(|name| ExpandedName {
            local_name: name.to_owned(),
            namespace_uri: None,
        })
    }

    fn has_expanded_name(self, namespace: Option<&str>, local: &str) -> bool {
        if namespace.is_some() {
            return false;
        }
        let Some(name) = self.attribute else {
            return self.local_name() == Some(local);
        };
        (local == name || local == ANY_ATTRIBUTE)
            && self
                .session
                .attempt(|| Ok(self.entry.has_attribute(name)?))
                .unwrap_or(false)
    }

    fn string_value(self) -> String {
        self.attribute
            .and_then(|name| self.session.attempt(|| self.value(name)))
            .unwrap_or_default()
    }

    fn document_order(self, other: Self) -> Ordering {
        self.entry
            .partial_cmp(&other.entry)
            .expect("one tree per evaluation")
            .then_with(|| self.attribute.cmp(&other.attribute))
    }
}

pub(super) fn evaluate(
    expression: &Expr,
    tree: &NativeTree,
    limits: QueryLimits,
) -> Result<QueryValue, EvaluationError> {
    let session = Session {
        tree,
        limits,
        failure: OnceCell::new(),
    };
    let document = Handle {
        session: &session,
        entry: tree.document(),
        attribute: None,
    };
    let provisional = super::engine::evaluate(expression, &EvaluationContext::new(document));
    if let Some(error) = session.failure.get() {
        return Err(error.clone());
    }
    let value = provisional.map_err(|error| EvaluationError::XPath(error.to_string()))?;
    Ok(match value {
        Value::Boolean(value) => QueryValue::Boolean(value),
        Value::Number(value) => QueryValue::Number(value),
        Value::String(value) => QueryValue::String(value),
        Value::NodeSet(nodes) => QueryValue::Nodes(
            nodes
                .into_iter()
                .map(Handle::into_owned)
                .collect::<Result<_, _>>()?,
        ),
    })
}
