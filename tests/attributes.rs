mod common;

use common::Reference;
use std::fs;
use std::io;
use std::time::{SystemTime, UNIX_EPOCH};
use xpath_over_fs::{NativeTree, Node, NodeKind, TreeError};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn value(node: Node<'_>, name: &str) -> Option<String> {
    node.attribute(name).unwrap().map(|attribute| {
        assert_eq!(attribute.owner(), node);
        assert_eq!(attribute.name(), name);
        attribute.value().to_owned()
    })
}

fn check(node: Node<'_>, name: &str, expected: &str) {
    assert_eq!(
        value(node, name).as_deref(),
        Some(expected),
        "{node:?} @{name}"
    );
}

fn main_file(tree: &NativeTree) -> Node<'_> {
    tree.root()
        .preorder()
        .map(Result::unwrap)
        .find(|&node| value(node, "path").as_deref() == Some("src/main.rs"))
        .unwrap()
}

#[test]
fn reference_paths_names_and_depths_need_no_attribute_io() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(&fixture.root)?;
    assert!(tree.document().attributes()?.is_empty());
    assert_eq!(tree.document().attribute("name")?, None);
    assert_eq!(tree.root().attribute("unknown")?, None);
    let expected = [
        (".", "data", "0"),
        ("Cargo.toml", "Cargo.toml", "1"),
        ("README.md", "README.md", "1"),
        ("src", "src", "1"),
        ("src/lib.rs", "lib.rs", "2"),
        ("src/main.rs", "main.rs", "2"),
        ("tests", "tests", "1"),
        ("tests/foo.rs", "foo.rs", "2"),
        ("vendor", "vendor", "1"),
        ("vendor/dep", "dep", "2"),
        ("vendor/dep/Cargo.toml", "Cargo.toml", "3"),
        ("vendor/dep/example.rs", "example.rs", "3"),
    ];
    let nodes = tree
        .root()
        .preorder()
        .collect::<Result<Vec<_>, TreeError>>()?;
    assert_eq!(nodes.len(), expected.len());
    for (node, (path, name, depth)) in nodes.into_iter().zip(expected) {
        check(node, "path", path);
        check(node, "name", name);
        check(node, "depth", depth);
        if node.kind() == NodeKind::Directory {
            for attr in ["extension", "stem", "size"] {
                assert_eq!(value(node, attr), None);
            }
        }
    }
    assert_eq!(tree.metadata_reads(), 0);
    Ok(())
}

#[test]
fn supplied_parent_directory_has_a_basename() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(fixture.root.join("src").join(".."))?;
    check(tree.root(), "name", "data");
    check(tree.root(), "path", ".");
    assert_eq!(tree.metadata_reads(), 0);
    Ok(())
}

#[test]
fn filtering_by_extension_before_size_reads_only_four_entries() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(&fixture.root)?;
    let nodes = tree.root().preorder().collect::<Result<Vec<_>, _>>()?;
    let rust_files: Vec<_> = nodes
        .iter()
        .copied()
        .filter(|&node| value(node, "extension").as_deref() == Some("rs"))
        .collect();
    assert_eq!(rust_files, [nodes[4], nodes[5], nodes[7], nodes[11]]);
    assert_eq!(tree.metadata_reads(), 0);
    let nonempty: Vec<_> = rust_files
        .into_iter()
        .filter(|&node| value(node, "size").unwrap() != "0")
        .collect();
    assert_eq!(tree.metadata_reads(), 4);
    assert_eq!(nonempty, [nodes[5]]);
    check(nodes[5], "stem", "main");
    check(nodes[5], "size", "5");
    let sum: u64 = nodes
        .into_iter()
        .filter_map(|node| value(node, "size"))
        .map(|s| s.parse::<u64>().unwrap())
        .sum();
    assert_eq!(sum, 5);
    assert_eq!(tree.metadata_reads(), 7);
    Ok(())
}

fn expected_time(time: io::Result<SystemTime>) -> Option<String> {
    match time {
        Ok(time) => Some(
            time.duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs()
                .to_string(),
        ),
        Err(error) if error.kind() == io::ErrorKind::Unsupported => None,
        Err(error) => panic!("unexpected timestamp error: {error}"),
    }
}

#[test]
fn wildcards_match_native_values_and_reuse_one_read_per_entry() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(&fixture.root)?;
    for (i, node) in tree.root().preorder().enumerate() {
        let node = node?;
        let native = fs::symlink_metadata(node.path().unwrap())?;
        let attrs = node.attributes()?;
        let mut names = vec!["depth", "name", "path", "readonly"];
        if native.is_file() {
            names.extend(["extension", "size", "stem"]);
            check(node, "size", &native.len().to_string());
        }
        for (name, time) in [
            ("created", native.created()),
            ("modified", native.modified()),
        ] {
            let expected = expected_time(time);
            assert_eq!(value(node, name), expected);
            if expected.is_some() {
                names.push(name);
            }
        }
        check(
            node,
            "readonly",
            &native.permissions().readonly().to_string(),
        );
        names.sort_unstable();
        assert_eq!(attrs.iter().map(|a| a.name()).collect::<Vec<_>>(), names);
        for attr in &attrs {
            check(node, attr.name(), attr.value());
        }
        assert_eq!(node.attributes()?, attrs);
        assert_eq!(tree.metadata_reads(), i + 1);
    }
    assert_eq!(tree.metadata_reads(), 12);
    Ok(())
}

#[test]
fn first_metadata_access_sets_the_snapshot_until_the_tree_is_dropped() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(&fixture.root)?;
    let file = main_file(&tree);
    let path = file.path().unwrap();
    fs::write(&path, b"before")?;
    check(file, "size", "6");
    fs::write(&path, b"after")?;
    check(file, "size", "6");
    let _ = file.attribute("modified")?;
    let _ = file.attribute("readonly")?;
    assert_eq!(tree.metadata_reads(), 1);
    let fresh = NativeTree::open(&fixture.root)?;
    check(main_file(&fresh), "size", "5");
    Ok(())
}

#[test]
fn missing_file_is_an_error_and_path_fields_still_work() -> TestResult {
    let fixture = Reference::new()?;
    let tree = NativeTree::open(&fixture.root)?;
    let file = main_file(&tree);
    let path = file.path().unwrap();
    fs::remove_file(&path)?;
    check(file, "name", "main.rs");
    assert_eq!(tree.metadata_reads(), 0);
    let error = file.attribute("size").unwrap_err();
    assert_eq!(error.path(), path);
    assert_eq!(error.operation(), "read metadata");
    assert_eq!(error.io_error().kind(), io::ErrorKind::NotFound);
    fs::write(&path, [])?;
    assert_eq!(
        file.attributes().unwrap_err().io_error().kind(),
        io::ErrorKind::NotFound
    );
    assert_eq!(tree.metadata_reads(), 1);
    Ok(())
}

#[test]
fn filenames_keep_case_and_distinguish_missing_and_empty_extensions() -> TestResult {
    let temp = tempfile::tempdir()?;
    let cases = [
        (".env", ".env", None),
        ("2026 report.pdf", "2026 report", Some("pdf")),
        ("archive.tar.gz", "archive.tar", Some("gz")),
        ("photo.JPG", "photo", Some("JPG")),
        ("plain", "plain", None),
        #[cfg(unix)]
        ("trailing.", "trailing", Some("")),
    ];
    for (name, _, _) in cases {
        fs::write(temp.path().join(name), [])?;
    }
    let tree = NativeTree::open(temp.path())?;
    assert_eq!(tree.root().children()?.len(), cases.len());
    for (file, (name, stem, extension)) in tree.root().children()?.zip(cases) {
        check(file, "name", name);
        check(file, "stem", stem);
        assert_eq!(value(file, "extension").as_deref(), extension);
    }
    assert_eq!(tree.metadata_reads(), 0);
    Ok(())
}

#[test]
fn readonly_is_a_string_even_when_false() -> TestResult {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("locked");
    fs::write(&path, [])?;
    fs::write(temp.path().join("writable"), [])?;
    let original = fs::metadata(&path)?.permissions();
    let mut locked = original.clone();
    locked.set_readonly(true);
    fs::set_permissions(&path, locked)?;
    let tree = NativeTree::open(temp.path())?;
    let mut files = tree.root().children()?;
    check(files.next().unwrap(), "readonly", "true");
    check(files.next().unwrap(), "readonly", "false");
    fs::set_permissions(&path, original)?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn dangling_links_use_their_own_metadata() -> TestResult {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("dangling.txt");
    std::os::unix::fs::symlink("missing", &path)?;
    let tree = NativeTree::open(temp.path())?;
    let link = tree.root().children()?.next().unwrap();
    for name in ["size", "stem", "extension"] {
        assert_eq!(value(link, name), None);
    }
    assert_eq!(tree.metadata_reads(), 0);
    let native = fs::symlink_metadata(path)?;
    assert_eq!(value(link, "modified"), expected_time(native.modified()));
    check(
        link,
        "readonly",
        &native.permissions().readonly().to_string(),
    );
    assert_eq!(tree.metadata_reads(), 1);
    Ok(())
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn non_unicode_filename_stays_native_until_a_unicode_value_is_requested() -> TestResult {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let temp = tempfile::tempdir()?;
    let path = temp.path().join(OsStr::from_bytes(&[0xff]));
    fs::write(&path, [])?;
    let tree = NativeTree::open(temp.path())?;
    let file = tree.root().children()?.next().unwrap();
    assert_eq!(file.path(), Some(path.clone()));
    check(file, "size", "0");
    let error = file.attribute("name").unwrap_err();
    assert_eq!(error.path(), path);
    assert_eq!(error.io_error().kind(), io::ErrorKind::InvalidData);
    Ok(())
}
