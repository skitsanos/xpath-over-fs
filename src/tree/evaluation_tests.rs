//! Exercise the full evaluator with observable caches and deterministic failures.

#[path = "../../tests/common/mod.rs"]
mod common;

use super::*;
use crate::{CompiledQuery, ErrorPolicy, EvaluationError, QueryLimits, QueryValue};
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

#[test]
fn siblings_are_ordered_by_position_without_comparing_paths() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(&fixture.root)?;
    let children: Vec<_> = tree.root().children()?.collect();
    // A listing is stored in name order, so its indices already decide.
    for child in &children {
        tree.entries.borrow_mut()[child.index].path = None;
    }
    assert!(children.len() > 2);
    assert!(children.is_sorted_by(|a, b| a < b));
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

fn skipping(root: &Path) -> NativeTree {
    NativeTree::open_with(root, native::Access::new(ErrorPolicy::Skip, &[])).unwrap()
}

#[test]
fn entries_deleted_after_listing_lose_metadata_and_children_without_a_report() -> TestResult {
    let number = QueryValue::Number;
    for (source, expected) in [
        ("count(//file)", number(6.0)),
        ("sum(//file/@size)", number(0.0)),
        ("count(//file/@size)", number(5.0)),
        ("count(//file[@size != 1])", number(5.0)),
        ("count(//file[@size])", number(5.0)),
        ("count(//file[@readonly])", number(5.0)),
        ("count(//file[@modified])", number(5.0)),
        ("count(//file/@*[.='main.rs'])", number(1.0)),
    ] {
        let fixture = Reference::new()?;
        let tree = skipping(&fixture.root);
        // Discover src/main.rs and tests, but do not list tests yet.
        for node in tree.root().preorder() {
            if node?.path().unwrap().ends_with("tests") {
                break;
            }
        }
        std::fs::remove_file(fixture.root.join("src/main.rs"))?;
        std::fs::remove_dir_all(fixture.root.join("tests"))?;
        assert_eq!(run(&tree, source)?, expected, "{source}");
        assert!(tree.into_skipped().is_empty(), "{source}");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_directory_replaced_by_a_link_is_reported_not_followed() -> TestResult {
    let fixture = Reference::new()?;
    let tree = skipping(&fixture.root);
    assert_eq!(tree.root().children()?.len(), 5);
    let path = fixture.root.join("tests");
    std::fs::remove_dir_all(&path)?;
    std::os::unix::fs::symlink("src", &path)?;
    assert_eq!(run(&tree, "count(//file)")?, QueryValue::Number(6.0));
    let skipped = tree.into_skipped();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].path(), path);
    assert_eq!(skipped[0].io_error().kind(), io::ErrorKind::NotADirectory);
    Ok(())
}

#[cfg(unix)]
#[test]
fn an_undecodable_name_is_absent_and_reported_once() -> TestResult {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let temp = tempfile::tempdir()?;
    let path = temp.path().join(OsStr::from_bytes(b"\xff.rs"));
    for (source, count, reports) in [
        ("count(//file[@extension='rs'])", 1.0, 0),
        ("count(//file[@name])", 0.0, 1),
        ("count(//file[@name != 'a' or @stem != 'a'])", 0.0, 1),
        ("count(//file/@path | //file/@name)", 0.0, 1),
    ] {
        let tree = skipping(temp.path());
        let mut entries = tree.entries.borrow_mut();
        entries.push(Entry::native(path.clone(), NodeKind::File, ROOT, 1));
        entries[ROOT].children = Some(Ok(ROOT + 1..ROOT + 2));
        drop(entries);
        assert_eq!(run(&tree, source)?, QueryValue::Number(count), "{source}");
        let skipped = tree.into_skipped();
        assert_eq!(skipped.len(), reports, "{source}");
        assert!(
            skipped
                .iter()
                .all(|e| e.is_encoding_error() && e.path() == path)
        );
    }
    Ok(())
}
