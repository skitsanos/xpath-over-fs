//! Exercise the full evaluator with observable caches and deterministic failures.

#[path = "../../tests/common/mod.rs"]
mod common;

use super::*;
use crate::{CompiledQuery, EvaluationError, QueryLimits, QueryValue};
use common::Reference;
use std::io;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn run(tree: &NativeTree, source: &str) -> Result<QueryValue, EvaluationError> {
    CompiledQuery::compile(source)
        .unwrap()
        .evaluate_tree(tree, QueryLimits::default())
}

#[test]
fn evaluation_reads_only_requested_attributes_and_directories() -> TestResult {
    let fixture = Reference::new()?;
    for (source, directories, metadata) in [
        ("/directory/directory[@name='src']/file", 2, 0),
        ("//file[@extension='rs']", 5, 0),
        ("//file[@extension='rs'][@size > 0]", 5, 4),
        ("//file[@extension='rs'][@size > 1048576]", 5, 4),
        ("sum(//file/@size)", 5, 7),
        ("//file[1]", 5, 0),
        ("(//file)[1]", 5, 0),
        ("//file[not(ancestor::directory[@name='vendor'])]", 5, 0),
        ("string(//file[@name='main.rs'])", 5, 0),
        ("//file[true() or @size > 0]/@name", 5, 0),
        ("//file[@size > 0]/@* | //file/@size", 5, 7),
        ("count(//file/@name | //file/@extension)", 5, 0),
    ] {
        let tree = NativeTree::open(&fixture.root)?;
        run(&tree, source)?;
        assert_eq!(tree.directory_reads(), directories, "{source}");
        assert_eq!(tree.metadata_reads(), metadata, "{source}");
    }
    Ok(())
}

#[test]
fn permission_failure_discards_matches_and_stops_later_reads() -> TestResult {
    let fixture = Reference::new()?;
    for (relative, source, expected_reads) in [
        ("tests", "//directory[not(*)]", 2),
        ("tests", "//file[@size > 0]", 2),
        ("vendor/dep", "//file", 4),
    ] {
        let tree = NativeTree::open(&fixture.root)?;
        let mut dir = tree.root();
        for part in relative.split('/') {
            dir = dir
                .children()?
                .find(|entry| entry.path().unwrap().ends_with(part))
                .unwrap();
        }
        let path = dir.path().unwrap();
        // Inject the same failure a denied read would cache, regardless of privileges.
        tree.entries.borrow_mut()[dir.index].children = Some(Err(TreeError::new(
            "read directory",
            &path,
            io::ErrorKind::PermissionDenied.into(),
        )));
        let Err(EvaluationError::Io(error)) = run(&tree, source) else {
            panic!("expected permission failure for {source}")
        };
        assert_eq!(error.path(), path);
        assert_eq!(error.io_error().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(tree.directory_reads(), expected_reads);
        assert_eq!(tree.metadata_reads(), 0);
    }
    Ok(())
}

#[test]
fn disappearing_file_fails_both_aggregation_and_owned_conversion() -> TestResult {
    for source in ["sum(//file/@size)", "//file/@size", "//file[@size >= 0]"] {
        let fixture = Reference::new()?;
        let tree = NativeTree::open(&fixture.root)?;
        let missing = fixture.root.join("src/main.rs");
        for node in tree.root().preorder() {
            if node?.path().as_ref() == Some(&missing) {
                break;
            }
        }
        std::fs::remove_file(&missing)?;
        let Err(EvaluationError::Io(error)) = run(&tree, source) else {
            panic!("expected failure for {source}")
        };
        assert_eq!(error.operation(), "read metadata");
        assert_eq!(error.io_error().kind(), io::ErrorKind::NotFound);
        assert_eq!(error.path(), missing);
        // Three earlier files succeeded. No later file was touched.
        assert_eq!(tree.metadata_reads(), 4);
    }
    Ok(())
}

#[test]
fn over_budget_listing_is_never_cached_as_a_partial_directory() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(&fixture.root)?;
    let limits = QueryLimits {
        max_entries: Some(5),
        max_depth: None,
    };
    let query = CompiledQuery::compile("//file[@size > 0]")?;
    let result = query.evaluate_tree(&tree, limits);
    assert!(matches!(result, Err(EvaluationError::EntryLimit { .. })));
    assert_eq!(tree.entry_count(), 1);
    assert_eq!(tree.directory_reads(), 1);
    assert_eq!(tree.metadata_reads(), 0);
    Ok(())
}

#[cfg(unix)]
#[test]
fn native_paths_survive_until_unicode_is_requested() -> TestResult {
    use crate::ResultNode;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let temp = tempfile::tempdir()?;
    let tree = NativeTree::open(temp.path())?;
    let path = temp.path().join(OsStr::from_bytes(b"\xff.rs"));
    let mut entries = tree.entries.borrow_mut();
    let index = entries.len();
    entries.push(Entry::native(path.clone(), NodeKind::File, ROOT, 1));
    entries[ROOT].children = Some(Ok(index..index + 1));
    drop(entries);
    let QueryValue::Nodes(nodes) = run(&tree, "//file[@extension='rs']")? else {
        panic!()
    };
    assert!(matches!(&nodes[..], [ResultNode::Entry(entry)] if entry.path == path));
    for source in [
        "//file/@name",
        "string(//file/@path)",
        "//file[@name='abc']",
    ] {
        assert!(
            matches!(run(&tree, source), Err(EvaluationError::Encoding(e)) if e.path() == path)
        );
    }
    assert_eq!(tree.metadata_reads(), 0);
    Ok(())
}
