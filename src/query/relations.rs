//! Whole-query plans for relationships between regular files and their parents.
//! Retain the native tree to preserve the generic evaluator's discovery phase.

use super::plan::{FileTest, file_test, first, named, primary};
use super::{EvaluationError, QueryLimits, QueryValue, ResultEntry, ResultNode};
use crate::{NativeTree, Node, NodeKind, TreeError};
use std::collections::BTreeMap;
use xpath_eval::{Axis, Expr, NodeTest, PathExpr, PrimaryExpr, Step};

mod siblings;

enum Relation<'a> {
    Siblings(siblings::Path<'a>),
    Predicate(siblings::Predicate<'a>),
    Nearest {
        extension: &'a str,
        manifest: &'a str,
    },
}

pub(super) struct Selection<'a> {
    relation: Relation<'a>,
    count: bool,
}

pub(super) fn select(expr: &Expr) -> Option<Selection<'_>> {
    let (path, count) = match primary(expr) {
        Some(PrimaryExpr::Function(call)) if call.name.local == "count" => {
            (call.args.first()?, true)
        }
        _ => (expr, false),
    };
    let Expr::Path(PathExpr::Location(path)) = path else {
        return None;
    };
    let [desc, files, tail @ ..] = path.steps.as_slice() else {
        return None;
    };
    if !path.is_absolute
        || desc.axis != Axis::DescendantOrSelf
        || desc.node_test != NodeTest::Node
        || !desc.predicates.is_empty()
        || !named(files, Axis::Child, "file")
    {
        return None;
    }
    let relation = match tail {
        [] => Relation::Predicate(siblings::Predicate::parse(files)?),
        [last] if last.axis == Axis::Ancestor => nearest(files, last)?,
        _ => Relation::Siblings(siblings::Path::parse(files, tail)?),
    };
    Some(Selection { relation, count })
}

fn nearest<'a>(files: &'a Step, last: &'a Step) -> Option<Relation<'a>> {
    let FileTest::Extension(extension) = file_test(&files.predicates)? else {
        return None;
    };
    if !named(last, Axis::Ancestor, "directory") {
        return None;
    }
    let [Expr::Path(PathExpr::Location(test)), position] = last.predicates.as_slice() else {
        return None;
    };
    if test.is_absolute || !first(std::slice::from_ref(position)) {
        return None;
    }
    let [child] = test.steps.as_slice() else {
        return None;
    };
    if !named(child, Axis::Child, "file") {
        return None;
    }
    let FileTest::Name(manifest) = file_test(&child.predicates)? else {
        return None;
    };
    Some(Relation::Nearest {
        extension,
        manifest,
    })
}

impl Selection<'_> {
    pub(super) fn evaluate(
        &self,
        tree: &NativeTree,
        limits: QueryLimits,
    ) -> Result<QueryValue, EvaluationError> {
        discover(tree, limits)?;
        match self.relation {
            Relation::Siblings(ref path) => Ok(path.evaluate(tree, self.count)?),
            Relation::Predicate(ref test) => Ok(test.evaluate(tree, self.count)?),
            Relation::Nearest {
                extension,
                manifest,
            } => {
                let nodes = projects(tree, extension, manifest, &mut 0)?;
                Ok(if self.count {
                    QueryValue::Number(nodes.len() as f64)
                } else {
                    QueryValue::Nodes(nodes)
                })
            }
        }
    }
}

fn discover(tree: &NativeTree, limits: QueryLimits) -> Result<(), EvaluationError> {
    let mut pending = vec![tree.root()];
    while let Some(dir) = pending.pop() {
        let depth = dir.depth().expect("native directory");
        let allowance = limits.allowance(depth, tree.entry_count());
        let Some(listing) = dir.bounded_children(allowance) else {
            return Err(limits.exceeded(depth, dir.path().expect("native directory")));
        };
        pending.extend(listing?.rev().filter(|n| n.kind() == NodeKind::Directory));
    }
    Ok(())
}

fn projects(
    tree: &NativeTree,
    extension: &str,
    manifest: &str,
    checks: &mut usize,
) -> Result<Vec<ResultNode>, TreeError> {
    // All extension errors precede all ancestor predicates. A parent needs
    // testing only once, at the first qualifying file in document order.
    let mut seen = vec![false; tree.entry_count() + 1];
    let mut parents = Vec::new();
    for file in tree.root().preorder() {
        let file = file?;
        if file.kind() != NodeKind::File
            || !file
                .attribute("extension")?
                .is_some_and(|a| a.value() == extension)
        {
            continue;
        }
        let parent = file.parent().expect("file has a parent");
        if !seen[parent.index()] {
            seen[parent.index()] = true;
            parents.push(parent);
        }
    }
    let mut cache = vec![None; seen.len()];
    let mut selected = BTreeMap::new();
    for parent in parents {
        let mut found = false;
        // The [1] predicate runs after the manifest predicate on ALL ancestors.
        for dir in std::iter::successors(Some(parent), |n| n.parent())
            .take_while(|n| n.kind() == NodeKind::Directory)
        {
            let present = match cache[dir.index()] {
                Some(hit) => hit,
                None => {
                    let hit = has_manifest(dir, manifest, checks)?;
                    cache[dir.index()] = Some(hit);
                    hit
                }
            };
            if present && !found {
                selected.insert(dir.path().unwrap(), dir.depth().unwrap());
                found = true;
            }
        }
    }
    Ok(selected
        .into_iter()
        .map(|(path, depth)| {
            ResultNode::Entry(ResultEntry {
                path,
                depth,
                kind: NodeKind::Directory,
            })
        })
        .collect())
}

fn has_manifest(dir: Node<'_>, name: &str, checks: &mut usize) -> Result<bool, TreeError> {
    for file in dir.children()?.filter(|n| n.kind() == NodeKind::File) {
        *checks += 1;
        if file.attribute("name")?.is_some_and(|a| a.value() == name) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
#[test]
fn name_checks_are_bounded_by_the_number_of_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    for i in 0..256 {
        std::fs::write(root.join(format!("f{i}.rs")), []).unwrap();
    }
    for (name, expected) in [("Cargo.toml", 256), ("A", 1), ("z", 258)] {
        if name != "Cargo.toml" {
            std::fs::write(root.join(name), []).unwrap();
        }
        let tree = NativeTree::open(root).unwrap();
        discover(&tree, QueryLimits::default()).unwrap();
        let mut checks = 0;
        let nodes = projects(&tree, "rs", name, &mut checks).unwrap();
        assert_eq!(nodes.is_empty(), name == "Cargo.toml");
        assert_eq!(checks, expected);
        assert_eq!(tree.directory_reads(), 1);
    }
}

#[cfg(test)]
#[test]
fn contextual_relationships_fall_back() {
    for source in [
        "//file/preceding-sibling::file[2]",
        "//file[following-sibling::file[1]]",
        "//file[not(preceding-sibling::file[@name=@stem])]",
        "//file/preceding-sibling::file/@*",
        "//file/preceding-sibling::file/@name[1]",
        "//file[1]/following-sibling::file",
        "//file['x'!=@name]/preceding-sibling::file",
        "//file[@name=@stem]/following-sibling::file",
        "//file[@extension='pdf'][1]/preceding-sibling::file",
        "//file[@name='x']/following-sibling::file[1][@name='a']",
        "//file/following-sibling::*",
        "//file[@extension='rs']/ancestor::directory[1][file[@name='Cargo.toml']]",
        "//file[@extension='rs']/ancestor::directory[file[1][@name='Cargo.toml']][1]",
    ] {
        let query = super::CompiledQuery::compile(source).unwrap();
        assert!(select(&query.expression).is_none(), "{source}");
    }
}
