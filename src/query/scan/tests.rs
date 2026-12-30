use super::*;
use std::{fs, io};

#[test]
fn discovery_failure_wins_over_earlier_missing_metadata() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::write(root.join("a.rs"), [])?;
    fs::create_dir(root.join("later"))?;
    fs::write(root.join("later/b.rs"), [])?;
    for plan in [
        Plan::SumSizes,
        Plan::SumFiltered("rs", None),
        Plan::CountNonempty("rs"),
    ] {
        let mut attempts = 0;
        let mut read = |path: &Path| {
            attempts += 1;
            Err(TreeError::new(
                "read metadata",
                path,
                io::ErrorKind::NotFound.into(),
            ))
        };
        for limits in [
            QueryLimits {
                max_depth: Some(1),
                max_entries: None,
            },
            QueryLimits {
                max_entries: Some(3),
                max_depth: None,
            },
        ] {
            let err =
                evaluate_with_size(plan, root, limits, &Access::default(), &mut read).unwrap_err();
            assert!(
                matches!(err,EvaluationError::DepthLimit{path,..}|EvaluationError::EntryLimit{path,..} if path==root.join("later"))
            );
        }
        let err = evaluate_with_size(plan, root, QueryLimits::default(), &Access::default(), read)
            .unwrap_err();
        assert!(matches!(err,EvaluationError::Io(e) if e.path()==root.join("a.rs")));
        assert_eq!(attempts, 1);
    }
    Ok(())
}

#[test]
fn skipped_sizes_leave_the_other_files_in_the_aggregate() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    for name in ["denied.rs", "gone.rs", "kept.rs"] {
        fs::write(root.join(name), [])?;
    }
    for (plan, expected) in [
        (Plan::SumSizes, 7.0),
        (Plan::SumFiltered("rs", Some("RS")), 7.0),
        (Plan::CountNonempty("rs"), 1.0),
    ] {
        let access = Access::new(crate::ErrorPolicy::Skip, &[]);
        let read = |path: &Path| {
            let kind = match path.file_stem().and_then(OsStr::to_str) {
                Some("denied") => io::ErrorKind::PermissionDenied,
                Some("gone") => io::ErrorKind::NotFound,
                _ => return Ok(7),
            };
            Err(TreeError::new("read metadata", path, kind.into()))
        };
        let limits = QueryLimits::default();
        let (value, stats) = evaluate_with_size(plan, root, limits, &access, read).unwrap();
        assert_eq!(value, QueryValue::Number(expected));
        assert_eq!(stats.metadata_reads, 3);
        let skipped = access.into_skipped();
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].path(), root.join("denied.rs"));
    }
    Ok(())
}

#[test]
fn document_order_controls_floating_point_addition() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir(root.join("middle"))?;
    for path in ["z.rs", "middle/file.RS", "a.rs"] {
        fs::write(root.join(path), [])?;
    }
    for plan in [Plan::SumSizes, Plan::SumFiltered("rs", Some("RS"))] {
        let (value, _) = evaluate_with_size(
            plan,
            root,
            QueryLimits::default(),
            &Access::default(),
            |path| Ok(if path.ends_with("a.rs") { 1 << 53 } else { 1 }),
        )
        .unwrap();
        assert_eq!(value, QueryValue::Number((1u64 << 53) as f64));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn encode_only_the_requested_name_component() {
    use std::os::unix::ffi::OsStrExt;

    let name = OsStr::from_bytes(b"\xff.rs");
    assert_eq!(equals(name, "f.rs"), None);
    assert_eq!(extension_matches(name, "rs", None), Some(true));
    assert_eq!(
        extension_matches(OsStr::from_bytes(b"f.\xff"), "rs", Some("RS")),
        None
    );
    assert_eq!(extension_matches(OsStr::new("f."), "", None), Some(true));
    assert_eq!(extension_matches(OsStr::new(".rs"), "", None), Some(false));
}
