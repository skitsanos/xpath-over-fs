//! Select unique sibling owners before projecting any attribute.
use super::{
    Axis, FileTest, NativeTree, Node, NodeKind, QueryValue, ResultEntry, ResultNode, Step,
    TreeError, file_test, first, named,
};
use super::{Expr, PathExpr, PrimaryExpr, primary};
use crate::ATTRIBUTE_NAMES;

/// A sibling predicate returns origins, not the matching siblings. Cache
/// inclusive axis ranges only as far as each truth test actually reads.
pub(super) struct Predicate<'a> {
    preceding: bool,
    negate: bool,
    target: FileTest<'a>,
}

impl<'a> Predicate<'a> {
    pub(super) fn parse(files: &'a Step) -> Option<Self> {
        let [expr] = files.predicates.as_slice() else {
            return None;
        };
        let (expr, negate) = match primary(expr) {
            Some(PrimaryExpr::Function(call))
                if matches!(call.name.local.as_str(), "boolean" | "not") =>
            {
                (call.args.first()?, call.name.local == "not")
            }
            _ => (expr, false),
        };
        let Expr::Path(PathExpr::Location(path)) = expr else {
            return None;
        };
        let [step] = path.steps.as_slice() else {
            return None;
        };
        if path.is_absolute || !sibling_file(step) {
            return None;
        }
        Some(Self {
            preceding: step.axis == Axis::PrecedingSibling,
            negate,
            target: file_test(&step.predicates)?,
        })
    }

    pub(super) fn evaluate(
        &self,
        tree: &NativeTree,
        count_only: bool,
    ) -> Result<QueryValue, TreeError> {
        let mut known = vec![None; tree.entry_count() + 1];
        let mut count = 0usize;
        let mut nodes = Vec::new();
        for node in tree.root().preorder() {
            let file = node?;
            if file.kind() != NodeKind::File || self.found(file, &mut known)? == self.negate {
                continue;
            }
            count += 1;
            if !count_only {
                nodes.push(ResultNode::Entry(owner(file)));
            }
        }
        Ok(if count_only {
            QueryValue::Number(count as f64)
        } else {
            QueryValue::Nodes(nodes)
        })
    }

    fn found(&self, file: Node<'_>, known: &mut [Option<bool>]) -> Result<bool, TreeError> {
        let mut found = false;
        let mut end = file.index();
        for sibling in file.siblings_on_axis(self.preceding)? {
            if let Some(hit) = known[sibling.index()] {
                found = hit;
                break;
            }
            end = sibling.index();
            if sibling.kind() == NodeKind::File && accepts(sibling, self.target)? {
                found = true;
                break;
            }
        }
        // Siblings occupy a contiguous range in the native tree. Every newly
        // visited slot has the same first match (or the same empty suffix).
        let origin = file.index();
        if end < origin {
            known[end..origin].fill(Some(found));
        } else if end > origin {
            known[origin + 1..=end].fill(Some(found));
        }
        Ok(found)
    }
}

fn sibling_file(step: &Step) -> bool {
    matches!(step.axis, Axis::PrecedingSibling | Axis::FollowingSibling)
        && named(step, step.axis, "file")
}

fn owner(node: Node<'_>) -> ResultEntry {
    ResultEntry {
        path: node.path().unwrap(),
        kind: NodeKind::File,
        depth: node.depth().unwrap(),
    }
}

pub(super) struct Path<'a> {
    preceding: bool,
    adjacent: bool,
    origins: FileTest<'a>,
    targets: FileTest<'a>,
    attribute: Option<&'static str>,
}

impl<'a> Path<'a> {
    pub(super) fn parse(files: &'a Step, tail: &'a [Step]) -> Option<Self> {
        let (step, attribute) = match tail {
            [step] => (step, None),
            [step, attr] if attr.predicates.is_empty() => {
                let name = ATTRIBUTE_NAMES
                    .into_iter()
                    .find(|name| named(attr, Axis::Attribute, name))?;
                (step, Some(name))
            }
            _ => return None,
        };
        if !sibling_file(step) {
            return None;
        }
        let (filters, adjacent) = match step.predicates.split_last() {
            Some((pos, rest)) if first(std::slice::from_ref(pos)) => (rest, true),
            _ => (step.predicates.as_slice(), false),
        };
        Some(Self {
            preceding: step.axis == Axis::PrecedingSibling,
            adjacent,
            targets: file_test(filters)?,
            origins: file_test(&files.predicates)?,
            attribute,
        })
    }

    pub(super) fn evaluate(
        &self,
        tree: &NativeTree,
        count_only: bool,
    ) -> Result<QueryValue, TreeError> {
        let Self {
            preceding,
            adjacent,
            origins,
            targets,
            attribute,
        } = *self;
        let direct_count = count_only && attribute.is_none();
        let matched = matching_files(tree, origins)?;
        let eligible = target_matches(tree, matched.as_deref(), preceding, targets)?;
        let mut count = 0usize;
        let mut selected = if direct_count {
            Vec::new()
        } else {
            vec![false; tree.entry_count() + 1]
        };
        for node in tree.root().preorder() {
            let dir = node?;
            if dir.kind() != NodeKind::Directory {
                continue;
            }
            // Walk from the origin towards its siblings. A match selects every
            // qualifying file in that direction, or just the nearest for [1].
            let files = dir.children()?.filter(|n| n.kind() == NodeKind::File);
            let mut active = false;
            let visit = |file: Node<'_>| {
                if active && matches(eligible.as_deref(), file) {
                    active = !adjacent;
                    count += 1;
                    if !direct_count {
                        selected[file.index()] = true;
                    }
                }
                active |= matches(matched.as_deref(), file);
            };
            if preceding {
                files.rev().for_each(visit);
            } else {
                files.for_each(visit);
            }
        }
        if direct_count {
            return Ok(QueryValue::Number(count as f64));
        }
        emit(tree, &selected, count, attribute, count_only)
    }
}

fn emit(
    tree: &NativeTree,
    selected: &[bool],
    capacity: usize,
    attribute: Option<&'static str>,
    count_only: bool,
) -> Result<QueryValue, TreeError> {
    let mut nodes = Vec::with_capacity(if count_only { 0 } else { capacity });
    let mut count = 0usize;
    for node in tree.root().preorder() {
        let node = node?;
        if !selected[node.index()] {
            continue;
        }
        if count_only {
            count += usize::from(node.has_attribute(attribute.expect("projected count"))?);
            continue;
        }
        let owner = owner(node);
        if let Some(name) = attribute {
            if let Some(attr) = node.attribute(name)? {
                nodes.push(ResultNode::Attribute {
                    owner,
                    name,
                    value: attr.into_value(),
                });
            }
        } else {
            nodes.push(ResultNode::Entry(owner));
        }
    }
    Ok(if count_only {
        QueryValue::Number(count as f64)
    } else {
        QueryValue::Nodes(nodes)
    })
}

// Test origins in document order before scanning any sibling groups backwards.
// In particular, a nested encoding failure can precede one in a root-level file.
fn matching_files(tree: &NativeTree, test: FileTest<'_>) -> Result<Option<Vec<bool>>, TreeError> {
    if test == FileTest::All {
        return Ok(None);
    }
    let mut matched = vec![false; tree.entry_count() + 1];
    for node in tree.root().preorder() {
        let file = node?;
        if file.kind() == NodeKind::File {
            matched[file.index()] = accepts(file, test)?;
        }
    }
    Ok(Some(matched))
}

fn accepts(file: Node<'_>, test: FileTest<'_>) -> Result<bool, TreeError> {
    let (name, expected) = match test {
        FileTest::All => return Ok(true),
        FileTest::Name(value) => ("name", value),
        FileTest::Extension(value) => ("extension", value),
    };
    Ok(file.attribute(name)?.is_some_and(|a| a.value() == expected))
}

fn matches(mask: Option<&[bool]>, file: Node<'_>) -> bool {
    mask.is_none_or(|m| m[file.index()])
}

// Preserve first failure order: origins in document order, targets in axis
// order. A visited sibling starts a prefix/suffix already checked in full.
// Even [1] after a filter needs all reachable attribute checks.
fn target_matches(
    tree: &NativeTree,
    origins: Option<&[bool]>,
    preceding: bool,
    test: FileTest<'_>,
) -> Result<Option<Vec<bool>>, TreeError> {
    if test == FileTest::All {
        return Ok(None);
    }
    let mut visited = vec![false; tree.entry_count() + 1];
    let mut matched = vec![false; visited.len()];
    for node in tree.root().preorder() {
        let origin = node?;
        if origin.kind() != NodeKind::File || !matches(origins, origin) {
            continue;
        }
        for sibling in origin.siblings_on_axis(preceding)? {
            let i = sibling.index();
            if visited[i] {
                break;
            }
            visited[i] = true;
            if sibling.kind() == NodeKind::File {
                matched[i] = accepts(sibling, test)?;
            }
        }
    }
    Ok(Some(matched))
}
