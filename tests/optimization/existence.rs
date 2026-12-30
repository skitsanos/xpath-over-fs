use super::*;

#[test]
fn directory_matches_precede_child_discovery() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir_all(root.join("a/b"))?;
    fs::write(root.join("a/b/item"), [])?;
    for (source, expected, reads) in [
        ("boolean(//directory)", true, 0),
        ("boolean((/)//directory)", true, 0),
        ("not((/)//directory)", false, 0),
        (
            "false() or (/directory)/descendant-or-self::directory",
            true,
            0,
        ),
        ("boolean((/directory)[1]//directory)", true, 1),
        ("boolean((/directory)//directory[file])", true, 3),
        ("boolean((/directory)//directory[1])", true, 3),
        ("boolean((/directory)[false()]//directory)", false, 0),
        ("not(//directory)", false, 0),
        ("boolean(/descendant::directory[@depth=0])", true, 0),
        ("boolean(/descendant-or-self::directory[@depth=1])", true, 1),
        ("boolean(//directory[@name='b'])", true, 2),
        ("not(//directory[@name='b'])", false, 2),
        ("boolean(//directory[file])", true, 3),
        ("boolean(//directory[@name='absent'])", false, 3),
        ("boolean(//directory[1])", true, 3),
    ] {
        let query = CompiledQuery::compile(source)?;
        let limits = QueryLimits {
            max_depth: Some(reads),
            max_entries: Some(reads + 1),
        };
        let (value, stats, _) = compare(&query, root, limits)?;
        assert_eq!(value, QueryValue::Boolean(expected), "{source}");
        assert_eq!(stats.directory_reads, reads, "{source}");
        assert_eq!(stats.peak_retained_entries, reads + 1);
        let fewer = QueryLimits {
            max_entries: Some(reads),
            ..limits
        };
        assert!(matches!(
            compare(&query, root, fewer),
            Err(EvaluationError::EntryLimit { .. })
        ));
        if reads > 0 {
            let shallower = QueryLimits {
                max_depth: Some(reads - 1),
                ..limits
            };
            assert!(matches!(
                compare(&query, root, shallower),
                Err(EvaluationError::DepthLimit { .. })
            ));
        }
    }
    let all = CompiledQuery::compile("//directory")?;
    assert_eq!(
        compare(&all, root, QueryLimits::default())?
            .1
            .directory_reads,
        3
    );
    Ok(())
}

#[test]
fn filtered_starts_preserve_order_and_stop_at_first_matching_descendant() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    for path in ["a/miss", "b/hit", "c/hit"] {
        fs::create_dir_all(root.join(path))?;
    }
    for (filter, expected, reads) in [("", true, 4), ("[1]", false, 3), ("[last()]", true, 2)] {
        let q = CompiledQuery::compile(&format!(
            "boolean((/directory/directory){filter}//directory[@name='hit'])"
        ))?;
        let (value, stats, _) = compare(&q, root, QueryLimits::default())?;
        assert_eq!(value, QueryValue::Boolean(expected));
        assert_eq!(stats.directory_reads, reads);
    }
    Ok(())
}
