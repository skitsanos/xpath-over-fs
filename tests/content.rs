#![cfg(feature = "content")]

mod common;

use common::Reference;
use std::{fs, path::Path};
use xpath_over_fs::{
    CompiledQuery, ContentQuery, ContentStats, EvaluationError, QueryLimits, QueryValue, ResultNode,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn run(root: &Path, source: &str, cap: u64) -> Result<(QueryValue, ContentStats), EvaluationError> {
    ContentQuery::compile(source)
        .unwrap()
        .evaluate_with_stats(root, QueryLimits::default(), cap)
}

fn paths(value: QueryValue, root: &Path) -> Vec<String> {
    let QueryValue::Nodes(nodes) = value else {
        panic!("expected nodes")
    };
    nodes
        .into_iter()
        .map(|node| {
            let ResultNode::Entry(entry) = node else {
                panic!("expected entry")
            };
            entry
                .path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/")
        })
        .collect()
}

const SEARCH: &str = "//file[fs:contains(., 'hello')]";

#[test]
fn existing_queries_open_nothing_even_with_the_feature_enabled() -> TestResult {
    let fixture = Reference::new()?;
    assert!(CompiledQuery::compile(SEARCH).is_err());
    for source in [
        "string(//file)",
        "//file[string(.)='']",
        "//file[contains(., 'hello')]",
        "//file[@extension='rs'][@size > 0]",
        "count(//file)",
        "boolean(//file)",
        "sum(//file/@size)",
    ] {
        let (actual, stats) = run(&fixture.root, source, 0)?;
        let (expected, traversal) = CompiledQuery::compile(source)?
            .evaluate_with_stats(&fixture.root, QueryLimits::default())?;
        assert_eq!(actual, expected);
        assert_eq!(stats.traversal, traversal);
        assert_eq!(
            (stats.content_opens, stats.bytes_read, stats.binary_skips),
            (0, 0, 0)
        );
    }
    Ok(())
}

#[test]
fn only_a_terminal_file_predicate_with_a_context_and_literal_is_accepted() {
    for source in [
        "//file[fs:contains(.)]",
        "//file[fs:contains(., 'x', 'y')]",
        "//file[fs:contains(@name, 'x')]",
        "//file[fs:contains(., @name)]",
        "//file[fs:contains(., '')]",
        "//file[fs:contains(., 'x\ny')]",
        "//file[fs:contains(., 'x\ry')]",
        "//file[fs:contains(., 'x\0y')]",
        "//file[FS:contains(., 'x')]",
        "//file[fs:matches(., 'x')]",
        "//fs:file[fs:contains(., 'x')]",
        "//directory[fs:contains(., 'x')]",
        "//*[fs:contains(., 'x')]",
        "//file[fs:contains(., 'x')][@size > 0]",
        "//file[fs:contains(., 'a')][fs:contains(., 'b')]",
        "//file[fs:contains(., 'x') and true()]",
        "true() or fs:contains(., 'x')",
        "count(//file[fs:contains(., 'x')])",
        "//file[@bad][fs:contains(., 'x')]",
    ] {
        assert!(ContentQuery::compile(source).is_err(), "{source}");
    }
    let large = format!("//file[fs:contains(., '{}')]", "é".repeat(4097));
    assert!(ContentQuery::compile(&large).is_err());
}

#[test]
fn filter_first_keeps_order_and_skips_an_oversized_non_candidate() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let (all, stats) = run(root, SEARCH, 5)?;
    assert_eq!(paths(all, root), ["src/main.rs"]);
    assert_eq!((stats.content_opens, stats.bytes_read), (7, 5));
    let filtered = "//file[@extension='rs'][fs:contains(., 'hello')]";
    let (files, stats) = run(root, filtered, 5)?;
    assert_eq!(paths(files, root), ["src/main.rs"]);
    assert_eq!((stats.content_opens, stats.bytes_read), (4, 5));
    assert_eq!(stats.traversal.metadata_reads, 0);
    fs::write(root.join("README.md"), "hello world")?;
    fs::write(root.join("vendor/dep/example.rs"), "hello")?;
    let (files, stats) = run(root, filtered, 5)?;
    assert_eq!(paths(files, root), ["src/main.rs", "vendor/dep/example.rs"]);
    assert_eq!((stats.content_opens, stats.bytes_read), (4, 10));
    let (files, stats) = run(
        root,
        "/directory/descendant::file[@size=0][fs:contains(self::node(), \"x\")]",
        0,
    )?;
    assert!(paths(files, root).is_empty());
    assert_eq!((stats.content_opens, stats.bytes_read), (4, 0));
    Ok(())
}

#[test]
fn oversized_file_fails_even_after_an_earlier_match_and_traversal_limits_win() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::write(root.join("a"), "hello")?;
    let large = root.join("b");
    fs::write(&large, "hello!")?;
    assert!(
        matches!(run(root, SEARCH, 5), Err(EvaluationError::ContentLimit { max_bytes: 5, size: 6, path }) if path == large)
    );
    let limits = QueryLimits {
        max_depth: None,
        max_entries: Some(2),
    };
    let result = ContentQuery::compile(SEARCH)?.evaluate_with_stats(root, limits, 0);
    assert!(matches!(result, Err(EvaluationError::EntryLimit { .. })));
    Ok(())
}

#[test]
fn literal_bytes_and_binary_probe_have_explicit_boundaries() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::write(root.join("a"), b"\xffhello")?;
    fs::write(root.join("b"), b"HELLO")?;
    fs::write(root.join("c"), "a+b.é")?;
    fs::write(root.join("d"), "aabxé")?;
    let mut buffer = vec![b'x'; 32768];
    buffer[..5].copy_from_slice(b"hello");
    buffer[8191] = 0;
    fs::write(root.join("e"), &buffer)?;
    buffer[8191] = b'x';
    buffer[8192] = 0;
    fs::write(root.join("f"), &buffer)?;
    let (files, stats) = run(root, SEARCH, 32768)?;
    assert_eq!(paths(files, root), ["a", "f"]);
    assert_eq!(stats.binary_skips, 1);
    assert_eq!(stats.bytes_read, 6 + 5 + 6 + 6 + 2 * 8192);
    let (files, _) = run(root, "//file[fs:contains(., 'a+b.é')]", 32768)?;
    assert_eq!(paths(files, root), ["c"]);
    Ok(())
}

#[test]
fn handles_split_literals_and_stops_before_reading_the_tail() -> TestResult {
    let temp = tempfile::tempdir()?;
    for (offset, needle, bytes) in [
        (0, "hello".to_owned(), 8192),
        (8190, "hello".to_owned(), 16384),
        (8191, "é".repeat(4096), 16384),
        (32763, "hello".to_owned(), 32768),
    ] {
        let mut data = vec![b'x'; 32768];
        data[offset..offset + needle.len()].copy_from_slice(needle.as_bytes());
        fs::write(temp.path().join("f"), data)?;
        let source = format!("//file[fs:contains(., '{needle}')]");
        let (files, stats) = run(temp.path(), &source, 32768)?;
        assert_eq!(paths(files, temp.path()), ["f"]);
        assert_eq!(stats.bytes_read, bytes);
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn links_sockets_and_fifos_never_become_content_candidates() -> TestResult {
    use std::os::unix::{fs::symlink, net::UnixListener};
    let temp = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let root = temp.path();
    fs::write(outside.path().join("target"), "hello")?;
    symlink(outside.path().join("target"), root.join("link"))?;
    symlink(outside.path(), root.join("external"))?;
    symlink("missing", root.join("dangling"))?;
    let _socket = UnixListener::bind(root.join("socket"))?;
    assert!(
        std::process::Command::new("mkfifo")
            .arg(root.join("fifo"))
            .status()?
            .success()
    );
    let (files, stats) = run(root, SEARCH, 10)?;
    assert!(paths(files, root).is_empty());
    assert_eq!((stats.content_opens, stats.bytes_read), (0, 0));
    Ok(())
}

#[cfg(unix)]
#[test]
fn denied_regular_file_reports_the_operation_and_native_path() -> TestResult {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("denied");
    fs::write(&path, "hello")?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000))?;
    let control = fs::File::open(&path);
    let result = run(temp.path(), SEARCH, 5);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    match control {
        Err(err) => {
            assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
            let Err(EvaluationError::Io(error)) = result else {
                panic!("expected permission denial")
            };
            assert_eq!(error.path(), path);
            assert_eq!(error.operation(), "open content");
            assert_eq!(error.io_error().kind(), err.kind());
            eprintln!("Control open and content query both denied");
        }
        Ok(_) => {
            eprintln!("Privileged runner bypassed mode 000");
            result?;
        }
    }
    Ok(())
}

#[test]
fn earlier_positions_select_candidates_and_hard_links_remain_distinct() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir(root.join("sub"))?;
    fs::write(root.join("a"), "hello")?;
    fs::hard_link(root.join("a"), root.join("sub/b"))?;
    fs::write(root.join("c"), "too large")?;
    let (files, stats) = run(root, "//file[1][fs:contains(., 'hello')]", 5)?;
    assert_eq!(paths(files, root), ["a", "sub/b"]);
    assert_eq!((stats.content_opens, stats.bytes_read), (2, 10));
    Ok(())
}
