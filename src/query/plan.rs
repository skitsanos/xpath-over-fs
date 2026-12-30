//! Recognize only standalone expressions whose traversal and failure order we
//! can reproduce. All other shapes stay on the generic evaluator.

use xpath_eval::{
    Axis, EqualityOp, Expr, FilterExpr, NodeTest, PathExpr, PrimaryExpr, RelationalOp, Step,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Plan<'a> {
    First,
    PerDirectory { test: FileTest<'a>, last: bool },
    Exists { negate: bool },
    CountChildren,
    SumSizes,
    SumFiltered(&'a str, Option<&'a str>),
    CountNonempty(&'a str),
    CountExtensions(&'a str, &'a str),
    Count(FileTest<'a>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FileTest<'a> {
    All,
    Name(&'a str),
    Extension(&'a str),
}

pub(super) fn select(expr: &Expr) -> Option<Plan<'_>> {
    if let Some(predicates) = recursive_files(expr) {
        let (position, filters) = predicates.split_last()?;
        let last = matches!(primary(position), Some(PrimaryExpr::Function(call)) if call.name.local == "last");
        if !last && !first(std::slice::from_ref(position)) {
            return None;
        }
        return Some(Plan::PerDirectory {
            test: file_test(filters)?,
            last,
        });
    }
    let Expr::Path(PathExpr::Filter(filter)) = expr else {
        return None;
    };
    match &filter.primary {
        PrimaryExpr::Parenthesized(inner) if first(&filter.predicates) => {
            recursive_files(inner)?.is_empty().then_some(Plan::First)
        }
        PrimaryExpr::Function(call) if filter.predicates.is_empty() => {
            let [arg] = call.args.as_slice() else {
                return None;
            };
            match call.name.local.as_str() {
                "count" if direct_files(arg) => Some(Plan::CountChildren),
                "sum" => sum_plan(arg),
                "count" => count_plan(recursive_files(arg)?),
                "boolean" | "not" if recursive_files(arg)?.is_empty() => Some(Plan::Exists {
                    negate: call.name.local == "not",
                }),
                _ => None,
            }
        }
        _ => None,
    }
}

pub(super) fn first(predicates: &[Expr]) -> bool {
    matches!(predicates, [expr] if matches!(primary(expr), Some(PrimaryExpr::Number(1.0))))
}

pub(super) fn primary(expr: &Expr) -> Option<&PrimaryExpr> {
    match expr {
        Expr::Path(PathExpr::Filter(FilterExpr {
            primary,
            predicates,
        })) if predicates.is_empty() => Some(primary),
        _ => None,
    }
}

pub(super) fn named(step: &Step, axis: Axis, name: &str) -> bool {
    step.axis == axis
        && matches!(&step.node_test, NodeTest::QName(q) if q.local == name && q.prefix.is_none())
}

fn absolute_pair(expr: &Expr) -> Option<(&Step, &Step)> {
    let Expr::Path(PathExpr::Location(path)) = expr else {
        return None;
    };
    let [a, b] = path.steps.as_slice() else {
        return None;
    };
    (path.is_absolute && a.predicates.is_empty() && named(b, Axis::Child, "file")).then_some((a, b))
}

fn recursive_files(expr: &Expr) -> Option<&[Expr]> {
    let (a, b) = absolute_pair(expr)?;
    (a.axis == Axis::DescendantOrSelf && a.node_test == NodeTest::Node)
        .then_some(b.predicates.as_slice())
}

fn direct_files(expr: &Expr) -> bool {
    absolute_pair(expr)
        .is_some_and(|(a, b)| named(a, Axis::Child, "directory") && b.predicates.is_empty())
}

pub(super) fn file_test(predicates: &[Expr]) -> Option<FileTest<'_>> {
    if predicates.is_empty() {
        return Some(FileTest::All);
    }
    let [Expr::Equality(left, EqualityOp::Eq, right)] = predicates else {
        return None;
    };
    attribute_literal(left, right).or_else(|| attribute_literal(right, left))
}

fn attribute_literal<'a>(attr: &'a Expr, literal: &'a Expr) -> Option<FileTest<'a>> {
    let Expr::Path(PathExpr::Location(path)) = attr else {
        return None;
    };
    let [step] = path.steps.as_slice() else {
        return None;
    };
    if path.is_absolute || !step.predicates.is_empty() {
        return None;
    }
    let PrimaryExpr::Literal(value) = primary(literal)? else {
        return None;
    };
    if named(step, Axis::Attribute, "name") {
        Some(FileTest::Name(value))
    } else if named(step, Axis::Attribute, "extension") {
        Some(FileTest::Extension(value))
    } else {
        None
    }
}

fn extension(expr: &Expr) -> Option<&str> {
    match file_test(std::slice::from_ref(expr))? {
        FileTest::Extension(ext) => Some(ext),
        _ => None,
    }
}

fn sum_plan(expr: &Expr) -> Option<Plan<'_>> {
    let Expr::Path(PathExpr::Location(path)) = expr else {
        return None;
    };
    let [desc, files, size] = path.steps.as_slice() else {
        return None;
    };
    if !path.is_absolute
        || desc.axis != Axis::DescendantOrSelf
        || desc.node_test != NodeTest::Node
        || !desc.predicates.is_empty()
        || !named(files, Axis::Child, "file")
        || !named(size, Axis::Attribute, "size")
        || !size.predicates.is_empty()
    {
        return None;
    }
    match files.predicates.as_slice() {
        [] => Some(Plan::SumSizes),
        [Expr::Or(a, b)] => Some(Plan::SumFiltered(extension(a)?, Some(extension(b)?))),
        [filter] => Some(Plan::SumFiltered(extension(filter)?, None)),
        _ => None,
    }
}

fn count_plan(predicates: &[Expr]) -> Option<Plan<'_>> {
    if let [Expr::Or(a, b)] = predicates {
        return Some(Plan::CountExtensions(extension(a)?, extension(b)?));
    }
    if let Some(test) = file_test(predicates) {
        return Some(Plan::Count(test));
    }
    let [filter, Expr::Relational(left, RelationalOp::Gt, right)] = predicates else {
        return None;
    };
    let ext = extension(filter)?;
    let Expr::Path(PathExpr::Location(path)) = left.as_ref() else {
        return None;
    };
    let [size] = path.steps.as_slice() else {
        return None;
    };
    (!path.is_absolute
        && named(size, Axis::Attribute, "size")
        && size.predicates.is_empty()
        && matches!(primary(right), Some(PrimaryExpr::Number(0.0))))
    .then_some(Plan::CountNonempty(ext))
}
