//! Exclusions and the skip policy, across streamed, relational and generic evaluation.
mod common;

use common::Reference;
use std::{fs, path::Path};
use xpath_over_fs::{
    CompiledQuery, ErrorPolicy, Evaluation, EvaluationError, QueryLimits, QueryOptions, QueryValue,
    ResultNode,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const COMPLETE_WALKS: &[&str] = &[
    "(//file)[1]",
    "//file[1]",
    "//file[last()]",
    "//file[@extension='rs'][last()]",
    "//file['rs'=@extension][1]",
    "count(//file)",
    "count(//file[@extension='rs'])",
    "count(//file[@extension='rs' or 'RS'=@extension])",
    "count(//file[@name='Cargo.toml'])",
    "count(//file[@extension='rs'][@size > 0])",
    "sum(//file/@size)",
    "sum(//file[@extension='rs']/@size)",
    "sum(//file['rs'=@extension or @extension='RS']/@size)",
    "//file/preceding-sibling::file",
    "//file/preceding-sibling::file/@name",
    "//file[not(following-sibling::file[@name='lib.rs'])]",
    "count(//file[preceding-sibling::file[@extension='rs']])",
    "//file/preceding-sibling::file[@extension='rs'][1]",
    "count(//file['rs'=@extension]/following-sibling::file[@name='README.md'])",
    "count(//file/following-sibling::file)",
    "//file[@extension='rs']/following-sibling::file[1]",
    "count(//file[@name='README.md']/preceding-sibling::file)",
    "//file[@extension='rs']/ancestor::directory[file[@name='Cargo.toml']][1]",
    "//file[@extension='rs']",
    "//file[@size != 5]/@size",
    "//directory[not(directory)]/@path",
    "count(//node())",
];

fn evaluate(root: &Path, source: &str, options: &QueryOptions) -> Evaluation {
    let run = |source: &str| {
        let query = CompiledQuery::compile(source).unwrap();
        let result = query.evaluate_with_options(root, options);
        result.unwrap_or_else(|e| panic!("{source}: {e}"))
    };
    let automatic = run(source);
    // An extra pair of parentheses bypasses the specialized plans.
    let generic = run(&format!("({source})"));
    assert_eq!(automatic.value, generic.value, "{source}");
    let messages = |e: &Evaluation| e.skipped.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(messages(&automatic), messages(&generic), "{source}");
    automatic
}

/// Compare results from different roots.
fn relative(value: QueryValue, root: &Path) -> QueryValue {
    let QueryValue::Nodes(mut nodes) = value else {
        return value;
    };
    for node in &mut nodes {
        if let ResultNode::Entry(entry) | ResultNode::Attribute { owner: entry, .. } = node {
            entry.path = entry.path.strip_prefix(root).unwrap().to_owned();
        }
    }
    QueryValue::Nodes(nodes)
}

fn skip() -> QueryOptions {
    QueryOptions {
        on_error: ErrorPolicy::Skip,
        ..QueryOptions::default()
    }
}

fn exclude(names: &[&str]) -> QueryOptions {
    QueryOptions {
        exclude: names.iter().map(|&name| name.into()).collect(),
        ..QueryOptions::default()
    }
}

/// Every query must see the first tree as it sees the second.
fn assert_same_view(root: &Path, options: &QueryOptions, expected_root: &Path) {
    for source in COMPLETE_WALKS {
        let actual = evaluate(root, source, options).value;
        let expected = evaluate(expected_root, source, &QueryOptions::default()).value;
        assert_eq!(
            relative(actual, root),
            relative(expected, expected_root),
            "{source} with {options:?}"
        );
    }
}

#[test]
fn excluded_names_are_invisible_at_every_depth() -> TestResult {
    let full = Reference::new()?;
    for (names, removed) in [
        (&["tests"][..], &["tests"][..]),
        (&["dep"], &["vendor/dep"]),
        (&["src", "dep"], &["src", "vendor/dep"]),
        (&["Cargo.toml"], &["Cargo.toml", "vendor/dep/Cargo.toml"]),
    ] {
        let pruned = Reference::new()?;
        for path in removed.iter().map(|path| pruned.root.join(path)) {
            if path.is_dir() {
                fs::remove_dir_all(path)?;
            } else {
                fs::remove_file(path)?;
            }
        }
        assert_same_view(&full.root, &exclude(names), &pruned.root);
    }
    Ok(())
}

#[test]
fn exclusions_match_whole_names_exactly_and_never_the_root() -> TestResult {
    let fixture = Reference::new()?;
    // The fixture root is named data.
    let options = exclude(&["data", "SRC", "sr", "vendor/dep", "", "*"]);
    assert_same_view(&fixture.root, &options, &fixture.root);
    Ok(())
}

#[test]
fn excluded_entries_use_no_entry_or_depth_budget() -> TestResult {
    let fixture = Reference::new()?;
    // Without vendor and its three descendants, eight entries remain at depth two.
    let options = |max_entries| QueryOptions {
        limits: QueryLimits {
            max_depth: Some(2),
            max_entries: Some(max_entries),
        },
        ..exclude(&["vendor"])
    };
    for source in COMPLETE_WALKS {
        evaluate(&fixture.root, source, &options(8));
        let result =
            CompiledQuery::compile(source)?.evaluate_with_options(&fixture.root, &options(7));
        assert!(
            matches!(result, Err(EvaluationError::EntryLimit { .. })),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn skipping_errors_still_fails_on_limits_and_an_unusable_root() -> TestResult {
    let fixture = Reference::new()?;
    let options = QueryOptions {
        limits: QueryLimits {
            max_depth: Some(2),
            max_entries: None,
        },
        ..skip()
    };
    for source in COMPLETE_WALKS {
        let query = CompiledQuery::compile(source)?;
        assert!(matches!(
            query.evaluate_with_options(&fixture.root, &options),
            Err(EvaluationError::DepthLimit { .. })
        ));
        for root in ["missing", "README.md"] {
            assert!(matches!(
                query.evaluate_with_options(fixture.root.join(root), &skip()),
                Err(EvaluationError::Io(e)) if e.operation() == "validate root"
            ));
        }
    }
    Ok(())
}

#[cfg(unix)]
mod denied {
    use super::*;
    use std::io::ErrorKind;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    /// Restores access on drop so that the fixture can be removed after a failure.
    struct Denied(PathBuf);

    impl Denied {
        /// None if this account ignores permissions.
        fn new(path: PathBuf) -> Option<Self> {
            fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
            let denied = Self(path);
            if fs::read_dir(&denied.0).is_ok() {
                eprintln!("Privileged runner bypassed mode 000");
                return None;
            }
            Some(denied)
        }
    }

    impl Drop for Denied {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }

    #[test]
    fn matching_directory_needs_no_access_but_earlier_subtrees_do() -> TestResult {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::create_dir(root.join("a"))?;
        fs::create_dir(root.join("b"))?;
        let Some(denied) = Denied::new(root.join("a")) else {
            return Ok(());
        };
        for source in [
            "boolean(//directory[@name='a'])",
            "not(//directory[@name='a'])",
            "boolean((/directory)//directory[@name='a'])",
            "not((/directory)[1]//directory[@name='a'])",
        ] {
            let strict = CompiledQuery::compile(source)?.evaluate(root)?;
            let report = evaluate(root, source, &skip());
            assert_eq!(report.value, strict);
            assert!(report.skipped.is_empty());
        }
        for source in [
            "boolean(//directory[@name='b'])",
            "boolean((/directory)//directory[@name='b'])",
            "boolean((/directory)//directory[@name='a'][file])",
            "boolean(//directory[@name='a'][file])",
        ] {
            let strict = CompiledQuery::compile(source)?.evaluate(root);
            assert!(matches!(strict, Err(EvaluationError::Io(e)) if e.path() == denied.0));
            let report = evaluate(root, source, &skip());
            assert_eq!(report.skipped.len(), 1);
            assert_eq!(report.skipped[0].path(), denied.0);
        }
        Ok(())
    }

    #[test]
    fn unreadable_directory_counts_as_empty_and_is_reported_once() -> TestResult {
        let fixture = Reference::new()?;
        let emptied = Reference::new()?;
        fs::remove_dir_all(emptied.root.join("vendor/dep"))?;
        fs::create_dir(emptied.root.join("vendor/dep"))?;
        let Some(denied) = Denied::new(fixture.root.join("vendor/dep")) else {
            return Ok(());
        };
        assert_same_view(&fixture.root, &skip(), &emptied.root);
        for source in COMPLETE_WALKS {
            let skipped = evaluate(&fixture.root, source, &skip()).skipped;
            assert_eq!(skipped.len(), 1, "{source}: {skipped:?}");
            assert_eq!(skipped[0].path(), denied.0);
            assert_eq!(skipped[0].operation(), "read directory");
            assert_eq!(skipped[0].io_error().kind(), ErrorKind::PermissionDenied);

            let query = CompiledQuery::compile(source)?;
            let strict = query.evaluate_with_options(&fixture.root, &QueryOptions::default());
            assert!(matches!(strict, Err(EvaluationError::Io(e)) if e.path() == denied.0));
        }
        Ok(())
    }

    #[test]
    fn unvisited_and_excluded_directories_are_not_reported() -> TestResult {
        let fixture = Reference::new()?;
        let Some(_denied) = Denied::new(fixture.root.join("vendor/dep")) else {
            return Ok(());
        };
        for source in ["boolean(//file)", "count(/directory/file)"] {
            assert!(evaluate(&fixture.root, source, &skip()).skipped.is_empty());
        }
        for source in COMPLETE_WALKS {
            // Exclusion avoids the failure altogether, so strict evaluation succeeds.
            evaluate(&fixture.root, source, &exclude(&["dep"]));
        }
        Ok(())
    }

    #[test]
    fn unreadable_root_fails_under_either_policy() -> TestResult {
        let fixture = Reference::new()?;
        let Some(denied) = Denied::new(fixture.root.clone()) else {
            return Ok(());
        };
        for source in COMPLETE_WALKS {
            let result =
                CompiledQuery::compile(source)?.evaluate_with_options(&fixture.root, &skip());
            assert!(
                matches!(result, Err(EvaluationError::Io(e)) if e.path() == denied.0),
                "{source}"
            );
        }
        Ok(())
    }
}

// macOS volumes reject these names at creation. An in-memory case in
// src/tree/evaluation_tests.rs covers the generic evaluator there.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn undecodable_names_are_reported_once_per_entry() -> TestResult {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let fixture = Reference::new()?;
    let bad = fixture.root.join("src").join(OsStr::from_bytes(b"a.\xff"));
    fs::write(&bad, "text")?;
    for (source, expected) in [
        ("count(//file[@extension='rs'])", 4.0),
        ("count(//file['rs'=@extension])", 4.0),
        ("count(//file[@extension='rs' or 'RS'=@extension])", 4.0),
        (
            "count(//file[preceding-sibling::file[@extension='rs']])",
            1.0,
        ),
        (
            "count(//file/preceding-sibling::file[@extension='rs'][1])",
            1.0,
        ),
        ("sum(//file[@extension='rs' or @extension='RS']/@size)", 5.0),
        ("count(//file[@name='Cargo.toml'])", 2.0),
        ("count(//file[@extension='rs'][@size > 0])", 1.0),
    ] {
        let evaluation = evaluate(&fixture.root, source, &skip());
        assert_eq!(evaluation.value, QueryValue::Number(expected), "{source}");
        assert_eq!(evaluation.skipped.len(), 1, "{source}");
        assert_eq!(evaluation.skipped[0].path(), bad);
        assert_eq!(evaluation.skipped[0].operation(), "encode attribute");
        let strict = CompiledQuery::compile(source)?.evaluate(&fixture.root);
        assert!(matches!(strict, Err(EvaluationError::Encoding(e)) if e.path() == bad));
    }
    Ok(())
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn sibling_encoding_errors_require_a_reachable_target_or_a_requested_value() -> TestResult {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let bad = root.join(OsStr::from_bytes(b"z.\xff"));
    for file in [root.join("a.pdf"), root.join("b.pdf"), bad.clone()] {
        fs::write(file, [])?;
    }
    for source in [
        "//file[preceding-sibling::file[@name='a.pdf']]",
        "//file/preceding-sibling::file/@name",
    ] {
        assert!(evaluate(root, source, &skip()).skipped.is_empty());
        CompiledQuery::compile(source)?.evaluate(root)?;
    }
    for source in [
        "//file[following-sibling::file[@name='b.pdf']]",
        "//file/following-sibling::file/@name",
        "//file[@extension='pdf'][last()]",
    ] {
        let skipped = evaluate(root, source, &skip()).skipped;
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].path(), bad);
        assert!(
            matches!(CompiledQuery::compile(source)?.evaluate(root),Err(EvaluationError::Encoding(e)) if e.path()==bad)
        );
    }
    let count = CompiledQuery::compile("count(//file/following-sibling::file/@name)")?;
    assert_eq!(count.evaluate(root)?, QueryValue::Number(2.0));
    Ok(())
}
