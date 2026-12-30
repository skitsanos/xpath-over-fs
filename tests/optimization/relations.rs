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
            for target in ["@extension='pdf'", "'d.txt'=@name", "@name='none'"] {
                for origin in ["", "['pdf'=@extension]"] {
                    let path = format!("//file{origin}/{axis}-sibling::file[{target}]{suffix}");
                    for expr in [&path, &format!("count({path})")] {
                        boundaries(expr, root, 12 + usize::from(cfg!(unix)))?;
                    }
                }
            }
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
        for filter in ["@extension='pdf'", "'pdf'=@extension"] {
            let q = CompiledQuery::compile(&format!("//file[{filter}]/{axis}-sibling::file"))?;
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
    }
    Ok(())
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn target_checks_skip_unreachable_files_and_follow_axis_order() -> TestResult {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let a = root.join(OsStr::from_bytes(b"a.\xff"));
    let b = root.join(OsStr::from_bytes(b"b.\xfe"));
    fs::write(&a, [])?;
    let q = CompiledQuery::compile("//file/preceding-sibling::file[@extension='pdf'][1]")?;
    compare(&q, root, QueryLimits::default())?;
    fs::write(&b, [])?;
    fs::write(root.join("z.pdf"), [])?;
    assert!(
        matches!(compare(&q,root,QueryLimits::default()), Err(EvaluationError::Encoding(e)) if e.path() == a)
    );
    let q = CompiledQuery::compile("//file/following-sibling::file['pdf'=@extension]")?;
    assert!(
        matches!(compare(&q,root,QueryLimits::default()), Err(EvaluationError::Encoding(e)) if e.path() == b)
    );
    fs::rename(&a, root.join(OsStr::from_bytes(b"a.\xff.txt")))?;
    let near = root.join(OsStr::from_bytes(b"b.\xfe.txt"));
    fs::rename(&b, &near)?;
    let q =
        CompiledQuery::compile("//file[@extension='pdf']/preceding-sibling::file[@name='x'][1]")?;
    assert!(
        matches!(compare(&q,root,QueryLimits::default()), Err(EvaluationError::Encoding(e)) if e.path() == near)
    );
    Ok(())
}

#[test]
fn literal_first_filters_keep_counts_and_relationships() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    #[cfg(unix)]
    fs::write(root.join("trailing."), [])?;
    for (attr, literal) in [
        ("extension", "rs"),
        ("name", "Cargo.toml"),
        ("extension", ""),
    ] {
        for suffix in [
            "",
            "/preceding-sibling::file",
            "/following-sibling::file[1]",
        ] {
            let path = format!("//file['{literal}'=@{attr}]{suffix}");
            for expr in [path.clone(), format!("count({path})")] {
                boundaries(&expr, root, 12 + usize::from(cfg!(unix)))?;
            }
        }
    }
    let count = CompiledQuery::compile("count(//file['rs'=@extension])")?;
    let (_, auto, reference) = compare(&count, root, QueryLimits::default())?;
    assert!(auto.peak_retained_entries < reference.peak_retained_entries);
    boundaries(
        "//file['rs'=@extension]/ancestor::directory[file['Cargo.toml'=@name]][1]",
        root,
        13,
    )?;
    boundaries("count(//file['rs'=@extension][@size>0])", root, 13)
}

#[test]
fn sibling_projections_resolve_unique_owners_in_order() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    fs::write(root.join("plain"), [])?;
    for direction in ["preceding", "following"] {
        for suffix in [
            "@path",
            "@extension",
            "@size",
            "@modified",
            "@name",
            "@*",
            "@name[1]",
        ] {
            let path = format!("//file/{direction}-sibling::file/{suffix}");
            for expr in [path.clone(), format!("count({path})")] {
                compare(
                    &CompiledQuery::compile(&expr)?,
                    root,
                    QueryLimits::default(),
                )?;
            }
        }
        let path =
            format!("//file[@extension='rs']/{direction}-sibling::file[@name='lib.rs'][1]/@name");
        boundaries(&path, root, 13)?;
        boundaries(&format!("count({path})"), root, 13)?;
    }
    let count = CompiledQuery::compile("count(//file/preceding-sibling::file/@size)")?;
    assert_eq!(
        compare(&count, root, QueryLimits::default())?
            .1
            .metadata_reads,
        0
    );
    Ok(())
}

#[test]
fn sibling_predicates_preserve_origins_and_axis_truth() -> TestResult {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("b"))?;
    for name in ["a.rs", "b/a.rs", "b/c", "b/d.rs", "c", "d.rs", "e.pdf", "f"] {
        fs::write(root.join(name), [])?;
    }
    for axis in ["preceding", "following"] {
        for filter in [
            "",
            "[@name='no-match']",
            "['rs'=@extension]",
            "[@name='c']",
            "[@name='a.rs']",
        ] {
            let path = format!("{axis}-sibling::file{filter}");
            for test in [
                path.clone(),
                format!("not({path})"),
                format!("boolean({path})"),
            ] {
                let query = format!("//file[{test}]");
                for expr in [query.clone(), format!("count({query})")] {
                    compare(
                        &CompiledQuery::compile(&expr)?,
                        root,
                        QueryLimits::default(),
                    )?;
                }
            }
        }
        boundaries(
            &format!("//file[not({axis}-sibling::file[@name='c'])]"),
            root,
            10,
        )?;
    }
    Ok(())
}
