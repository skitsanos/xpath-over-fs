mod common;

use common::Reference;
use std::fs;
use std::path::Path;
use xpath_over_fs::NodeKind::{Directory, Document, File};
use xpath_over_fs::{NativeTree, Node, NodeKind, TreeError};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const EXPECTED: [(&str, NodeKind, usize); 12] = [
    (".", Directory, 0),
    ("Cargo.toml", File, 1),
    ("README.md", File, 1),
    ("src", Directory, 1),
    ("src/lib.rs", File, 2),
    ("src/main.rs", File, 2),
    ("tests", Directory, 1),
    ("tests/foo.rs", File, 2),
    ("vendor", Directory, 1),
    ("vendor/dep", Directory, 2),
    ("vendor/dep/Cargo.toml", File, 3),
    ("vendor/dep/example.rs", File, 3),
];

fn child<'t>(parent: Node<'t>, name: &str) -> Node<'t> {
    parent
        .children()
        .unwrap()
        .find(|node| node.path().unwrap().file_name().unwrap() == name)
        .unwrap_or_else(|| panic!("missing {name} under {parent:?}"))
}

#[test]
fn document_stops_at_the_supplied_root() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(&fixture.root)?;
    let document = tree.document();
    assert_eq!(document.kind(), Document);
    assert_eq!(document.depth(), None);
    assert_eq!(document.path(), None);
    assert_eq!(document.parent(), None);
    assert_eq!(document.children()?.collect::<Vec<_>>(), [tree.root()]);
    assert_eq!(tree.root().parent(), Some(document));
    assert_eq!(tree.root().path().as_deref(), Some(fixture.root.as_path()));
    assert_eq!(tree.root().children()?.len(), 5);
    assert!(document < tree.root());
    Ok(())
}

#[test]
fn preorder_matches_all_twelve_reference_entries() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(&fixture.root)?;
    // Populate a later branch first. The discovery order must not leak into comparisons.
    let dep = child(child(tree.root(), "vendor"), "dep");
    let nested_manifest = child(dep, "Cargo.toml");

    let nodes = tree.root().preorder().collect::<Result<Vec<_>, _>>()?;
    assert_eq!(nodes.len(), EXPECTED.len());
    assert_eq!(nodes[10], nested_manifest);
    assert_ne!(nodes[1], nested_manifest);
    assert!(nodes.windows(2).all(|pair| pair[0] < pair[1]));

    for (&node, (path, kind, depth)) in nodes.iter().zip(EXPECTED) {
        let expected = fixture.root.join(path);
        assert_eq!(node.path().as_deref(), Some(expected.as_path()));
        assert_eq!(node.kind(), kind);
        assert_eq!(node.depth(), Some(depth));
        assert!(node.parent().unwrap().children()?.any(|n| n == node));
        if kind == File {
            assert_eq!(node.children()?.len(), 0);
            let bytes = if path == "src/main.rs" { 5 } else { 0 };
            assert_eq!(fs::metadata(expected)?.len(), bytes);
        }
    }
    Ok(())
}

#[test]
fn first_file_per_directory_and_first_file_overall_are_distinct() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(&fixture.root)?;
    let nodes = tree
        .root()
        .preorder()
        .collect::<Result<Vec<_>, TreeError>>()?;
    let mut local = Vec::new();
    for dir in nodes.iter().filter(|n| n.kind() == Directory) {
        if let Some(first) = dir.children()?.find(|n| n.kind() == File) {
            local.push(first);
        }
    }
    assert_eq!(local, [nodes[1], nodes[4], nodes[7], nodes[10]]);
    let global = nodes.into_iter().find(|n| n.kind() == File);
    assert_eq!(global, Some(local[0]));
    Ok(())
}

#[test]
fn directories_are_lazy_and_cached_only_within_their_tree() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(&fixture.root)?;
    let mut walk = tree.document().preorder();
    assert_eq!(walk.next().transpose()?, Some(tree.document()));
    assert_eq!(walk.next().transpose()?, Some(tree.root()));
    fs::write(fixture.root.join("late"), [])?;
    let src = child(tree.root(), "src");
    assert_eq!(tree.root().children()?.len(), 6);

    fs::write(fixture.root.join("src/new.rs"), [])?;
    let new_file = child(src, "new.rs");
    fs::remove_file(fixture.root.join("src/new.rs"))?;
    fs::remove_file(fixture.root.join("late"))?;
    assert_eq!(tree.root().children()?.len(), 6);
    assert_eq!(child(child(tree.root(), "src"), "new.rs"), new_file);

    let fresh = NativeTree::open(&fixture.root)?;
    assert_ne!(fresh.root(), tree.root());
    assert_eq!(fresh.root().partial_cmp(&tree.root()), None);
    assert_eq!(fresh.root().children()?.len(), 5);
    assert_eq!(child(fresh.root(), "src").children()?.len(), 2);
    Ok(())
}

#[test]
fn failed_listing_is_terminal_for_the_walk_and_cached_per_directory() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(&fixture.root)?;
    let tests = child(tree.root(), "tests");
    let path = fixture.root.join("tests");
    fs::remove_dir_all(&path)?;
    let mut walk = tree.root().preorder();
    let error = walk
        .find_map(Result::err)
        .expect("missing directory must fail");
    assert_eq!(error.path(), path);
    assert_eq!(error.operation(), "read directory");
    assert_eq!(error.io_error().kind(), std::io::ErrorKind::NotFound);
    assert!(walk.next().is_none());

    fs::create_dir(&path)?;
    assert!(tests.children().is_err());
    let fresh = NativeTree::open(&fixture.root)?;
    assert_eq!(child(fresh.root(), "tests").children()?.len(), 0);
    Ok(())
}

#[test]
fn prefix_names_sort_by_component_instead_of_joined_path() -> TestResult {
    let temp = tempfile::tempdir()?;
    fs::write(temp.path().join("a.txt"), [])?;
    fs::create_dir(temp.path().join("a"))?;
    fs::write(temp.path().join("a/z"), [])?;
    let tree = NativeTree::open(temp.path())?;
    let nodes = tree.root().preorder().collect::<Result<Vec<_>, _>>()?;
    assert!(nodes[2].path().unwrap().ends_with(Path::new("a/z")));
    assert!(nodes[2] < nodes[3]);
    Ok(())
}
