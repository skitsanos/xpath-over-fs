//! Exercise automatic dispatch against the original XPath evaluator.
mod common;
#[path = "optimization/endpoints.rs"]
mod endpoints;

use common::Reference;
use std::{fs, path::Path};
use xpath_over_fs::{
    CompiledQuery, EvaluationError, EvaluationStats, NodeKind, QueryLimits, QueryValue,
    ResultEntry, ResultNode,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const SHAPES: &[&str] = &[
    "sum(//file/@size)",
    "sum(//file[@extension='rs']/@size)",
    "sum(//file['rs'=@extension or @extension='RS']/@size)",
    "count(//file[@extension='rs'][@size > 0])",
    "(//file)[1]",
    "//file[1]",
    "//file[last()]",
    "//file[@extension='rs'][last()]",
    "//file['rs'=@extension][1]",
    "boolean(//file)",
    "not(//file)",
    "count(/directory/file)",
    "count(//file)",
    "count(//file[@extension='rs'])",
    "count(//file['rs'=@extension or @extension='RS'])",
    "count(//file[@name='Cargo.toml'])",
];

fn compare(
    query: &CompiledQuery,
    root: &Path,
    limits: QueryLimits,
) -> Result<(QueryValue, EvaluationStats, EvaluationStats), EvaluationError> {
    let auto = query.evaluate_with_stats(root, limits);
    let reference = query.evaluate_reference_with_stats(root, limits);
    let context = || format!("{} at {root:?} with {limits:?}", query.source());
    match (auto, reference) {
        (Ok((value, stats)), Ok((expected, baseline))) => {
            assert_eq!(value, expected, "{}", context());
            assert_eq!(
                stats.directory_reads,
                baseline.directory_reads,
                "{}",
                context()
            );
            assert_eq!(
                stats.metadata_reads,
                baseline.metadata_reads,
                "{}",
                context()
            );
            assert!(
                stats.peak_retained_entries <= baseline.peak_retained_entries,
                "{}",
                context()
            );
            Ok((value, stats, baseline))
        }
        (Err(actual), Err(expected)) => {
            // Include the variant, native path, operation, limit and OS cause.
            assert_eq!(
                format!("{actual:?}"),
                format!("{expected:?}"),
                "{}",
                context()
            );
            Err(actual)
        }
        (actual, expected) => panic!("{}: {actual:?} versus {expected:?}", context()),
    }
}

#[test]
fn plans_reduce_retention_and_agree_at_every_fixture_boundary() -> TestResult {
    let fixture = Reference::new()?;
    for source in SHAPES {
        let query = CompiledQuery::compile(source)?;
        let (_, stats, baseline) = compare(&query, &fixture.root, QueryLimits::default())?;
        assert!(
            stats.peak_retained_entries < baseline.peak_retained_entries,
            "{source}"
        );
        for depth in 0..=3 {
            for entries in 0..=13 {
                let limits = QueryLimits {
                    max_depth: Some(depth),
                    max_entries: Some(entries),
                };
                if let Err(error) = compare(&query, &fixture.root, limits) {
                    assert!(matches!(
                        error,
                        EvaluationError::EntryLimit { .. } | EvaluationError::DepthLimit { .. }
                    ));
                }
            }
        }
        for path in ["missing", "README.md"] {
            assert!(matches!(
                compare(&query, &fixture.root.join(path), QueryLimits::default()),
                Err(EvaluationError::Io(_))
            ));
        }
    }
    Ok(())
}

#[test]
fn boolean_stops_after_first_match_but_positional_filters_check_later_limits() -> TestResult {
    let fixture = Reference::new()?;
    let limits = QueryLimits {
        max_depth: Some(1),
        max_entries: Some(6),
    };
    for (source, expected) in [("boolean(//file)", true), ("not(//file)", false)] {
        let (value, stats, _) = compare(&CompiledQuery::compile(source)?, &fixture.root, limits)?;
        assert_eq!(value, QueryValue::Boolean(expected));
        assert_eq!(stats.directory_reads, 1);
    }
    for source in ["//file[1]", "(//file)[1]"] {
        let error = compare(&CompiledQuery::compile(source)?, &fixture.root, limits).unwrap_err();
        assert!(
            matches!(error, EvaluationError::DepthLimit { path, .. } if path == fixture.root.join("src"))
        );
    }
    Ok(())
}

#[test]
fn nested_first_file_precedes_a_file_in_its_parent() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir_all(root.join("a/empty"))?;
    fs::create_dir(root.join("z"))?;
    for source in SHAPES {
        compare(
            &CompiledQuery::compile(source)?,
            root,
            QueryLimits::default(),
        )?;
    }
    for name in ["z/z", "c", "a/y", "a/x", "b"] {
        fs::write(root.join(name), [])?;
    }
    let file = |name: &str| {
        ResultNode::Entry(ResultEntry {
            path: root.join(name),
            kind: NodeKind::File,
            depth: Path::new(name).components().count(),
        })
    };
    for (source, expected, reads) in [
        (
            "//file[1]",
            QueryValue::Nodes(vec![file("a/x"), file("b"), file("z/z")]),
            4,
        ),
        ("(//file)[1]", QueryValue::Nodes(vec![file("a/x")]), 4),
        ("boolean(//file)", QueryValue::Boolean(true), 3),
        ("not(//file)", QueryValue::Boolean(false), 3),
    ] {
        let (value, stats, _) = compare(
            &CompiledQuery::compile(source)?,
            root,
            QueryLimits::default(),
        )?;
        assert_eq!(value, expected);
        assert_eq!(stats.directory_reads, reads);
    }
    Ok(())
}

#[test]
fn literal_filters_use_native_spelling_and_count_hard_links_separately() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::write(root.join("ReadMe.RS"), [])?;
    fs::write(root.join(".rs"), [])?;
    fs::hard_link(root.join("ReadMe.RS"), root.join("alias.rs"))?;
    #[cfg(unix)]
    std::os::unix::fs::symlink("ReadMe.RS", root.join("link.rs"))?;
    eprintln!(
        "Lowercase lookup resolves: {}",
        root.join("readme.rs").exists()
    );
    for (filter, count) in [
        ("@name='readme.rs'", 0),
        ("@name='ReadMe.RS'", 1),
        ("@extension='rs'", 1),
        ("@extension='RS'", 1),
        ("@extension=''", 0),
        ("@name='alias.rs'", 1),
    ] {
        let query = CompiledQuery::compile(&format!("count(//file[{filter}])"))?;
        let (value, stats, _) = compare(&query, root, QueryLimits::default())?;
        assert_eq!(value, QueryValue::Number(count.into()));
        assert_eq!(stats.peak_retained_entries, 1);
    }
    Ok(())
}

#[test]
fn similar_queries_stay_on_the_generic_path() -> TestResult {
    let fixture = Reference::new()?;
    for source in [
        "(//file)[2]",
        "(//file[1])[1]",
        "//file[1][@size > 0]",
        "count(/directory/file[1])",
        "count(//file[@extension!='rs'])",
        "count(//file[@extension='rs'][@size > 1])",
        "count(//file[@name=1])",
        "count(//file[@name='Cargo.toml'] | //directory)",
        "boolean(//file[@name='main.rs'])",
        "not(//file[1])",
        "//file[not(ancestor::directory[@name='vendor'])]",
    ] {
        let (_, stats, reference) = compare(
            &CompiledQuery::compile(source)?,
            &fixture.root,
            QueryLimits::default(),
        )?;
        assert_eq!(stats, reference, "{source}");
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn unreadable_subtrees_respect_document_order_and_failure_visibility() -> TestResult {
    use std::{io::ErrorKind, os::unix::fs::PermissionsExt};
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let denied = root.join("vendor");
    fs::create_dir(&denied)?;
    fs::write(root.join("a.rs"), [])?;
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000))?;
    let exercise = || -> TestResult {
        match fs::read_dir(&denied) {
            Ok(_) => {
                eprintln!("Privileged runner bypassed mode 000");
                return Ok(());
            }
            Err(e) => assert_eq!(e.kind(), ErrorKind::PermissionDenied),
        }
        eprintln!("Mode 000 blocked directory access");
        let check_denied = |source| -> TestResult {
            let query = CompiledQuery::compile(source)?;
            let error = compare(&query, root, QueryLimits::default()).unwrap_err();
            let EvaluationError::Io(error) = error else {
                panic!("{error}")
            };
            assert_eq!(error.path(), denied);
            assert_eq!(error.operation(), "read directory");
            assert_eq!(error.io_error().kind(), ErrorKind::PermissionDenied);
            Ok(())
        };
        for source in [
            "(//file)[1]",
            "//file[1]",
            "count(//file[@name='a.rs'])",
            "sum(//file/@size)",
            "count(//file[@extension='rs'][@size > 0])",
            relations::NEAREST,
            "//file/preceding-sibling::file",
            "count(//file/following-sibling::file[1])",
            "//file[not(ancestor::directory[@name='vendor'])]",
        ] {
            check_denied(source)?;
        }
        for source in ["boolean(//file)", "not(//file)"] {
            compare(
                &CompiledQuery::compile(source)?,
                root,
                QueryLimits::default(),
            )?;
        }
        fs::rename(root.join("a.rs"), root.join("z.rs"))?;
        for source in ["boolean(//file)", "not(//file)"] {
            check_denied(source)?;
        }
        Ok(())
    };
    let result = exercise();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700))?;
    result
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn traversal_errors_precede_encoding_errors_in_document_order() -> TestResult {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir(root.join("a"))?;
    fs::write(root.join(OsStr::from_bytes(b"z\xff.rs")), [])?;
    let first = root.join("a").join(OsStr::from_bytes(b"\xfe.rs"));
    fs::write(&first, [])?;
    let query = CompiledQuery::compile("count(//file[@name='a'])")?;
    let error = compare(&query, root, QueryLimits::default()).unwrap_err();
    assert!(matches!(error, EvaluationError::Encoding(e) if e.path() == first));
    let limits = QueryLimits {
        max_depth: Some(1),
        max_entries: None,
    };
    assert!(matches!(
        compare(&query, root, limits),
        Err(EvaluationError::DepthLimit { .. })
    ));
    let extension = CompiledQuery::compile("count(//file[@extension='rs'])")?;
    assert_eq!(
        compare(&extension, root, QueryLimits::default())?.0,
        QueryValue::Number(2.0)
    );
    Ok(())
}

#[path = "optimization/existence.rs"]
mod existence;
#[path = "optimization/relations.rs"]
mod relations;

#[test]
fn size_aggregates_count_aliases_and_skip_nonmatching_files() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::write(root.join("a.rs"), "abc")?;
    fs::hard_link(root.join("a.rs"), root.join("b.rs"))?;
    fs::write(root.join("c.rs"), [])?;
    fs::write(root.join("d.RS"), "xy")?;
    for (source, n, reads) in [
        ("sum(//file/@size)", 8.0, 4),
        ("sum(//file[@extension='rs']/@size)", 6.0, 3),
        (
            "sum(//file[@extension='rs' or @extension='rs']/@size)",
            6.0,
            3,
        ),
        (
            "sum(//file[@extension='rs' or 'RS'=@extension]/@size)",
            8.0,
            4,
        ),
        ("sum(//file[@extension='pdf']/@size)", 0.0, 0),
        ("count(//file[@extension='rs'][@size > 0])", 2.0, 3),
    ] {
        let (value, stats, _) = compare(
            &CompiledQuery::compile(source)?,
            root,
            QueryLimits::default(),
        )?;
        assert_eq!(value, QueryValue::Number(n));
        assert_eq!(stats.metadata_reads, reads);
    }
    Ok(())
}

#[test]
fn filtered_sum_retains_only_candidates_and_skips_missing_extensions() -> TestResult {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    for i in 0..128 {
        fs::write(root.join(format!("plain{i}")), "skipped")?;
    }
    fs::write(root.join(".jpg"), "skipped")?;
    fs::write(root.join("a.jpg"), "xyz")?;
    #[cfg(unix)]
    fs::write(root.join("b."), "x")?;
    let query = CompiledQuery::compile("sum(//file[@extension='jpg' or @extension='']/@size)")?;
    let (value, stats, _) = compare(&query, root, QueryLimits::default())?;
    let extra = usize::from(cfg!(unix));
    assert_eq!(value, QueryValue::Number((3 + extra) as f64));
    assert_eq!(stats.metadata_reads, 1 + extra);
    assert_eq!(stats.peak_retained_entries, 2 + extra);
    for generic in [
        "sum(//file[@extension!='pdf']/@size)",
        "sum(//file[@name='a.jpg']/@size)",
        "sum(//file[@extension='jpg'][1]/@size)",
    ] {
        let (_, stats, baseline) = compare(
            &CompiledQuery::compile(generic)?,
            root,
            QueryLimits::default(),
        )?;
        assert_eq!(stats, baseline);
    }
    Ok(())
}
