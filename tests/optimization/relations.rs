use super::*;

pub(super) const NEAREST: &str =
    "//file[@extension='rs']/ancestor::directory[file[@name='Cargo.toml']][1]";

fn boundaries(source: &str, root: &Path, entries: usize) -> TestResult {
    let query = CompiledQuery::compile(source)?;
    compare(&query, root, QueryLimits::default())?;
    for depth in 0..=3 {
        for max in 0..=entries + 1 {
            let limits = QueryLimits {
                max_entries: Some(max),
                max_depth: Some(depth),
            };
            if let Err(e) = compare(&query, root, limits) {
                assert!(matches!(
                    e,
                    EvaluationError::DepthLimit { .. } | EvaluationError::EntryLimit { .. }
                ));
            }
        }
    }
    Ok(())
}

#[test]
fn nearest_uses_reverse_proximity_and_fresh_manifest_results() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    boundaries(NEAREST, root, 12)?;
    let count = format!("count({NEAREST})");
    boundaries(&count, root, 12)?;
    let query = CompiledQuery::compile(&count)?;
    let check = |n| -> TestResult {
        assert_eq!(
            compare(&query, root, QueryLimits::default())?.0,
            QueryValue::Number(n)
        );
        Ok(())
    };
    check(2.0)?;
    fs::rename(root.join("Cargo.toml"), root.join("cargo.toml"))?;
    check(1.0)?;
    fs::write(root.join("src/Cargo.toml"), [])?;
    check(2.0)?;
    fs::write(root.join("vendor/Cargo.toml"), [])?;
    check(2.0)?;
    fs::write(root.join("vendor/x.RS"), [])?;
    check(2.0)?;
    fs::write(root.join("vendor/y.rs"), [])?;
    check(3.0)?;
    compare(
        &CompiledQuery::compile(NEAREST)?,
        root,
        QueryLimits::default(),
    )?;
    Ok(())
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn name_errors_follow_extension_checks_and_manifest_short_circuit() -> TestResult {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let query = CompiledQuery::compile(NEAREST)?;
    let invalid = root.join(OsStr::from_bytes(b"z\xff.rs"));
    fs::write(&invalid, [])?;
    assert!(
        matches!(compare(&query,root,QueryLimits::default()),Err(EvaluationError::Encoding(e)) if e.path()==invalid)
    );
    fs::write(root.join("Cargo.toml"), [])?;
    compare(&query, root, QueryLimits::default())?;
    let bad = root.join(OsStr::from_bytes(b"zz.\xfe"));
    fs::write(&bad, [])?;
    assert!(
        matches!(compare(&query,root,QueryLimits::default()),Err(EvaluationError::Encoding(e)) if e.path()==bad)
    );
    let aggregate = CompiledQuery::compile("count(//file[@extension='rs'][@size > 0])")?;
    assert!(
        matches!(compare(&aggregate,root,QueryLimits::default()),Err(EvaluationError::Encoding(e)) if e.path()==bad)
    );
    // A hit in a nearer directory must not suppress a later ancestor error.
    fs::remove_file(bad)?;
    fs::remove_file(root.join("Cargo.toml"))?;
    fs::rename(&invalid, root.join(OsStr::from_bytes(b"z\xff.txt")))?;
    fs::create_dir(root.join("project"))?;
    fs::write(root.join("project/Cargo.toml"), [])?;
    fs::write(root.join("project/x.rs"), [])?;
    assert!(matches!(
        compare(&query, root, QueryLimits::default()),
        Err(EvaluationError::Encoding(_))
    ));
    Ok(())
}

#[test]
fn sibling_unions_skip_only_the_endpoint_in_each_parent() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    fs::create_dir(root.join("empty"))?;
    fs::write(root.join("z"), [])?;
    #[cfg(unix)]
    std::os::unix::fs::symlink("src", root.join("link"))?;
    let empty = tempfile::tempdir()?;
    for axis in ["preceding", "following"] {
        for suffix in ["", "[1]"] {
            let source = format!("//file/{axis}-sibling::file{suffix}");
            for expression in [&source, &format!("count({source})")] {
                boundaries(expression, root, 14 + usize::from(cfg!(unix)))?;
                compare(
                    &CompiledQuery::compile(expression)?,
                    empty.path(),
                    QueryLimits::default(),
                )?;
            }
            assert_eq!(
                CompiledQuery::compile(&format!("count({source})"))?.evaluate(root)?,
                QueryValue::Number(4.0)
            );
        }
    }
    Ok(())
}

#[test]
fn filtered_origins_select_unfiltered_neighbors_in_document_order() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    fs::create_dir(root.join("c"))?;
    for name in [
        "a", "b.pdf", "c/a.pdf", "c/b", "c/d.txt", "c/e.pdf", "d.txt", "e", "f.pdf", "g.pdf",
        "i.txt",
    ] {
        fs::write(root.join(name), [])?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink("a", root.join("h"))?;
    for axis in ["preceding", "following"] {
        for suffix in ["", "[1]"] {
            for test in ["@extension='pdf'", "@name='b.pdf'", "@name='none'"] {
                let path = format!("//file[{test}]/{axis}-sibling::file{suffix}");
                for expr in [&path, &format!("count({path})")] {
                    boundaries(expr, root, 13 + usize::from(cfg!(unix)))?;
                }
            }
        }
    }
    let source = "//file[@extension='pdf']/following-sibling::file[1]";
    let QueryValue::Nodes(nodes) = CompiledQuery::compile(source)?.evaluate(root)? else {
        panic!("expected nodes")
    };
    let paths = nodes
        .iter()
        .map(|node| match node {
            ResultNode::Entry(e) => e.path.clone(),
            _ => panic!("expected entry"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        ["c/b", "d.txt", "g.pdf", "i.txt"].map(|p| root.join(p))
    );
    Ok(())
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn filtered_sibling_errors_follow_discovery_then_document_order() -> TestResult {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir(root.join("a"))?;
    let first = root.join(OsStr::from_bytes(b"a/x.\xff"));
    fs::write(&first, [])?;
    fs::write(root.join(OsStr::from_bytes(b"z.\xfe")), [])?;
    for axis in ["preceding", "following"] {
        let q = CompiledQuery::compile(&format!("//file[@extension='pdf']/{axis}-sibling::file"))?;
        assert!(
            matches!(compare(&q,root,QueryLimits::default()), Err(EvaluationError::Encoding(e)) if e.path() == first)
        );
        let limited = QueryLimits {
            max_depth: Some(1),
            max_entries: None,
        };
        assert!(matches!(
            compare(&q, root, limited),
            Err(EvaluationError::DepthLimit { .. })
        ));
    }
    Ok(())
}
