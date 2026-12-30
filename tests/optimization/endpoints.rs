use super::*;

#[test]
fn extension_pairs_count_each_file_once() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    for name in ["a.jpg", "b.JPG", "c.Jpg", "d", ".jpg"] {
        fs::write(root.join(name), [])?;
    }
    #[cfg(unix)]
    fs::write(root.join("trailing."), [])?;
    for (expr, expected) in [
        ("'jpg'=@extension or @extension='JPG'", 2),
        ("@extension='jpg' or 'jpg'=@extension", 1),
        ("@extension='txt' or @extension='pdf'", 0),
        (
            "''=@extension or 'Jpg'=@extension",
            1 + usize::from(cfg!(unix)),
        ),
    ] {
        let query = CompiledQuery::compile(&format!("count(//file[{expr}])"))?;
        let (value, stats, _) = compare(&query, root, QueryLimits::default())?;
        assert_eq!(value, QueryValue::Number(expected as f64));
        assert_eq!(stats.peak_retained_entries, 1);
        assert_eq!(stats.metadata_reads, 0);
    }
    Ok(())
}

#[test]
fn endpoints_compare_after_filtering_and_merge_subtrees_in_order() -> TestResult {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("b"))?;
    for name in ["a.txt", "b/n.rs", "b/o.rs", "c.rs", "d.rs", "e.pdf"] {
        fs::write(root.join(name), [])?;
    }
    for source in [
        "//file[@extension='rs'][1]",
        "//file[@extension='rs'][last()]",
        "//file['rs'=@extension][last()]",
        "//file[@name='d.rs'][last()]",
        "//file[last()]",
        "//file[1][@extension='rs']",
        "(//file[@extension='rs'])[last()]",
        "//file[@extension='rs'][2]",
    ] {
        compare(
            &CompiledQuery::compile(source)?,
            root,
            QueryLimits::default(),
        )?;
    }
    let flat = root.join("b");
    for filter in ["", "[@extension='rs']", "[@extension='pdf']"] {
        for position in ["1", "last()"] {
            let query = CompiledQuery::compile(&format!("//file{filter}[{position}]"))?;
            let (_, stats, _) = compare(&query, &flat, QueryLimits::default())?;
            assert!(stats.peak_retained_entries <= 2);
        }
    }
    Ok(())
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn positional_filters_check_root_siblings_before_subtrees() -> TestResult {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir(root.join("a"))?;
    let nested = root.join("a").join(OsStr::from_bytes(b"x.\xff"));
    let direct = root.join(OsStr::from_bytes(b"z.\xff"));
    for file in [&nested, &direct] {
        fs::write(file, [])?;
    }
    for pos in ["1", "last()"] {
        let q = CompiledQuery::compile(&format!("//file[@extension='rs'][{pos}]"))?;
        assert!(
            matches!(compare(&q,root,QueryLimits::default()),Err(EvaluationError::Encoding(e)) if e.path()==direct)
        );
    }
    Ok(())
}
