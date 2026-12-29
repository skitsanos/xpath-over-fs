//! Only a terminal, context-local predicate can be moved outside XPath 1.0.
use super::super::plan::primary;
use super::reader::BLOCK;
use crate::{CompileError, CompileErrorKind};
use xpath_eval::{Axis, Expr, NodeTest, PathExpr, PrimaryExpr};

pub(super) fn take_literal(source: &str, expr: &mut Expr) -> Result<Option<String>, CompileError> {
    let Expr::Path(PathExpr::Location(path)) = expr else {
        return Ok(None);
    };
    let Some(step) = path.steps.last_mut() else {
        return Ok(None);
    };
    if !matches!(step.axis, Axis::Child | Axis::Descendant)
        || !matches!(&step.node_test, NodeTest::QName(n) if n.prefix.is_none() && n.local == "file")
    {
        return Ok(None);
    }
    let Some(PrimaryExpr::Function(call)) = step.predicates.last().and_then(primary) else {
        return Ok(None);
    };
    if call.name.prefix.as_deref() != Some("fs") || call.name.local != "contains" {
        return Ok(None);
    }
    let error =
        |kind, message: &str| CompileError::profile(source, kind, "fs:contains", message.into());
    let [context, needle] = call.args.as_slice() else {
        return Err(error(
            CompileErrorKind::InvalidArity,
            "fs:contains expects two arguments",
        ));
    };
    let invalid = || {
        error(
            CompileErrorKind::UnsupportedFunction,
            "expected fs:contains(., 'literal') with 1 to 8192 bytes and no NUL, CR or LF",
        )
    };
    let Some(PrimaryExpr::Literal(text)) = primary(needle) else {
        return Err(invalid());
    };
    if !is_context(context)
        || text.is_empty()
        || text.len() > BLOCK
        || text.contains(['\0', '\r', '\n'])
    {
        return Err(invalid());
    }
    let literal = text.clone();
    step.predicates.pop();
    // The ordinary profile validator will reject any remaining prefixed call.
    Ok(Some(literal))
}

fn is_context(expr: &Expr) -> bool {
    let Expr::Path(PathExpr::Location(path)) = expr else {
        return false;
    };
    matches!(path.steps.as_slice(), [step] if !path.is_absolute
        && step.axis == Axis::SelfAxis && step.node_test == NodeTest::Node && step.predicates.is_empty())
}
