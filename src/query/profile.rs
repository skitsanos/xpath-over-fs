//! Validate the parser's expanded axes and all subexpressions, without evaluating them.

use super::{CompileError, CompileErrorKind as Kind};
use crate::ATTRIBUTE_NAMES;
use xpath_eval::{
    Axis, Expr, FilterExpr, FunctionCall, LocationPath, NodeTest, PathExpr, PrimaryExpr, QName,
};

pub(super) fn validate(source: &str, expression: &mut Expr) -> Result<(), CompileError> {
    Validator { source }.expression(expression).map(|_| ())
}

/// XPath converts scalar arguments implicitly, but cannot convert them to node sets.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Nodes,
    Scalar,
}

struct Validator<'a> {
    source: &'a str,
}

impl Validator<'_> {
    fn error(&self, kind: Kind, token: &str, message: String) -> CompileError {
        CompileError::profile(self.source, kind, token, message)
    }

    fn expression(&self, expr: &mut Expr) -> Result<Shape, CompileError> {
        match expr {
            Expr::Or(left, right)
            | Expr::And(left, right)
            | Expr::Equality(left, _, right)
            | Expr::Relational(left, _, right)
            | Expr::Additive(left, _, right)
            | Expr::Multiplicative(left, _, right) => {
                self.expression(left)?;
                self.expression(right)?;
                Ok(Shape::Scalar)
            }
            Expr::Negate(inner) => {
                self.expression(inner)?;
                Ok(Shape::Scalar)
            }
            Expr::Union(left, right) => {
                self.require_nodes(self.expression(left)?, "|")?;
                self.require_nodes(self.expression(right)?, "|")?;
                Ok(Shape::Nodes)
            }
            Expr::Path(PathExpr::Location(path)) => self.location(path),
            Expr::Path(PathExpr::Filter(filter)) => self.filter(filter),
            Expr::Path(PathExpr::FilterLocation(filter, path)) => {
                self.require_nodes(self.filter(filter)?, "/")?;
                self.location(path)
            }
        }
    }

    fn require_nodes(&self, shape: Shape, token: &str) -> Result<(), CompileError> {
        if shape == Shape::Nodes {
            return Ok(());
        }
        Err(self.error(
            Kind::ExpectedNodeSet,
            token,
            format!("'{token}' requires a node set"),
        ))
    }

    fn filter(&self, filter: &mut FilterExpr) -> Result<Shape, CompileError> {
        let shape = match &mut filter.primary {
            PrimaryExpr::Variable(name) => {
                let variable = format!("${}", qualified(name));
                return Err(self.error(
                    Kind::UnsupportedVariable,
                    &variable,
                    format!("unsupported variable {variable}"),
                ));
            }
            PrimaryExpr::Parenthesized(expr) => self.expression(expr)?,
            PrimaryExpr::Number(_) | PrimaryExpr::Literal(_) => Shape::Scalar,
            PrimaryExpr::Function(call) => {
                self.function(call)?;
                Shape::Scalar
            }
        };
        if !filter.predicates.is_empty() {
            self.require_nodes(shape, "[")?;
            self.predicates(&mut filter.predicates)?;
        }
        Ok(shape)
    }

    fn predicates(&self, predicates: &mut [Expr]) -> Result<(), CompileError> {
        for predicate in predicates {
            self.expression(predicate)?;
        }
        Ok(())
    }

    fn location(&self, path: &mut LocationPath) -> Result<Shape, CompileError> {
        for step in &mut path.steps {
            self.axis(step.axis)?;
            self.node_test(step.axis, &step.node_test)?;
            self.predicates(&mut step.predicates)?;
            // xpath-eval enumerates attributes before testing their names. Route
            // wildcards through the same presence check as named attributes so
            // unavailable timestamps disappear before positional predicates.
            if step.axis == Axis::Attribute
                && matches!(step.node_test, NodeTest::AnyName | NodeTest::Node)
            {
                step.node_test = NodeTest::QName(QName {
                    prefix: None,
                    local: super::ANY_ATTRIBUTE.into(),
                });
            }
        }
        Ok(Shape::Nodes)
    }

    fn axis(&self, axis: Axis) -> Result<(), CompileError> {
        let unsupported = match axis {
            Axis::Following => "following",
            Axis::Preceding => "preceding",
            Axis::Namespace => "namespace",
            Axis::Child
            | Axis::Parent
            | Axis::SelfAxis
            | Axis::Attribute
            | Axis::Descendant
            | Axis::DescendantOrSelf
            | Axis::Ancestor
            | Axis::AncestorOrSelf
            | Axis::FollowingSibling
            | Axis::PrecedingSibling => return Ok(()),
        };
        Err(self.error(
            Kind::UnsupportedAxis,
            unsupported,
            format!("unsupported axis {unsupported}::"),
        ))
    }

    fn node_test(&self, axis: Axis, test: &NodeTest) -> Result<(), CompileError> {
        let unsupported = match test {
            NodeTest::AnyName | NodeTest::Node => return Ok(()),
            NodeTest::QName(name) if name.prefix.is_some() => {
                return Err(self.namespace(&qualified(name)));
            }
            NodeTest::NamespaceWildcard(prefix) => {
                return Err(self.namespace(&format!("{prefix}:*")));
            }
            NodeTest::QName(name) => return self.entry_or_attribute(axis, &name.local),
            NodeTest::Text => "text",
            NodeTest::Comment => "comment",
            NodeTest::ProcessingInstruction(_) => "processing-instruction",
        };
        Err(self.error(
            Kind::UnsupportedNodeTest,
            unsupported,
            format!("unsupported node test {unsupported}()"),
        ))
    }

    fn namespace(&self, name: &str) -> CompileError {
        self.error(
            Kind::UnsupportedNamespace,
            name,
            format!("unsupported namespace in {name}"),
        )
    }

    fn entry_or_attribute(&self, axis: Axis, name: &str) -> Result<(), CompileError> {
        if axis == Axis::Attribute {
            if !ATTRIBUTE_NAMES.contains(&name) {
                return Err(self.error(
                    Kind::UnknownAttribute,
                    name,
                    format!("unknown attribute @{name}"),
                ));
            }
        } else if !ENTRY_KINDS.contains(&name) {
            return Err(self.error(
                Kind::UnknownEntryKind,
                name,
                format!("unknown entry kind '{name}'"),
            ));
        }
        Ok(())
    }

    fn function(&self, call: &mut FunctionCall) -> Result<(), CompileError> {
        let name = &call.name.local;
        let arity = signature(name).filter(|_| call.name.prefix.is_none());
        let Some(arity) = arity else {
            let full = qualified(&call.name);
            return Err(self.error(
                Kind::UnsupportedFunction,
                &full,
                format!("unsupported function {full}()"),
            ));
        };
        let count = call.args.len();
        if !arity.contains(&count) {
            let expected = match (*arity.start(), *arity.end()) {
                (min, usize::MAX) => format!("at least {min}"),
                (min, max) if min == max => min.to_string(),
                (min, max) => format!("{min} or {max}"),
            };
            return Err(self.error(
                Kind::InvalidArity,
                name,
                format!("invalid argument count for {name}(), expected {expected}, got {count}"),
            ));
        }
        for arg in &mut call.args {
            let shape = self.expression(arg)?;
            if matches!(name.as_str(), "count" | "sum" | "name") {
                self.require_nodes(shape, name)?;
            }
        }
        Ok(())
    }
}

fn qualified(name: &QName) -> String {
    match &name.prefix {
        Some(prefix) => format!("{prefix}:{}", name.local),
        None => name.local.clone(),
    }
}

pub const ENTRY_KINDS: &[&str] = &["directory", "file", "symlink", "other"];

const FUNCTIONS: &[(&[&str], usize, usize)] = &[
    (&["position", "last", "true", "false"], 0, 0),
    (
        &[
            "name",
            "string",
            "string-length",
            "normalize-space",
            "number",
        ],
        0,
        1,
    ),
    (
        &[
            "count", "sum", "boolean", "not", "floor", "ceiling", "round",
        ],
        1,
        1,
    ),
    (
        &[
            "contains",
            "starts-with",
            "substring-before",
            "substring-after",
        ],
        2,
        2,
    ),
    (&["concat"], 2, usize::MAX),
    (&["substring"], 2, 3),
    (&["translate"], 3, 3),
];

pub fn function_names() -> impl Iterator<Item = &'static str> {
    FUNCTIONS
        .iter()
        .flat_map(|(names, _, _)| names.iter().copied())
}

fn signature(name: &str) -> Option<std::ops::RangeInclusive<usize>> {
    FUNCTIONS
        .iter()
        .find(|(names, _, _)| names.contains(&name))
        .map(|(_, min, max)| *min..=*max)
}
