#![cfg(windows)]

use std::os::windows::fs::{symlink_dir, symlink_file};
use std::{fs, path::Path, process::Command};
use xpath_over_fs::{CompiledQuery, NativeTree, NodeKind, QueryLimits, QueryValue};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn opaque_children(root: &Path, entries: usize) -> TestResult {
    let tree = NativeTree::open(root)?;
    assert_eq!(tree.root().children()?.len(), entries);
    for child in tree.root().children()? {
        assert!(matches!(child.kind(), NodeKind::Other | NodeKind::Symlink));
        assert_eq!(child.children()?.len(), 0);
        assert!(NativeTree::open(child.path().unwrap()).is_err());
    }
    let limits = QueryLimits {
        max_entries: Some(entries + 1),
        max_depth: Some(1),
    };
    for source in [
        "count(//file)",
        "sum(//file/@size)",
        "count(//file/preceding-sibling::file)",
    ] {
        let q = CompiledQuery::compile(source)?;
        let (actual, stats) = q.evaluate_with_stats(root, limits)?;
        assert_eq!(actual, QueryValue::Number(0.0));
        assert_eq!(actual, q.evaluate_reference_with_stats(root, limits)?.0);
        assert_eq!(stats.directory_reads, 1);
        for insufficient in [
            QueryLimits {
                max_depth: Some(0),
                ..limits
            },
            QueryLimits {
                max_entries: Some(entries),
                ..limits
            },
        ] {
            let error = q.evaluate_with_stats(root, insufficient).unwrap_err();
            let baseline = q
                .evaluate_reference_with_stats(root, insufficient)
                .unwrap_err();
            assert_eq!(format!("{error:?}"), format!("{baseline:?}"));
        }
    }
    #[cfg(feature = "content")]
    {
        let query = xpath_over_fs::ContentQuery::compile("//file[fs:contains(.,'secret')]")?;
        let (value, stats) = query.evaluate_with_stats(root, limits, 0)?;
        assert_eq!(stats.content_opens, 0);
        assert_eq!(value, QueryValue::Nodes(vec![]));
    }
    Ok(())
}

#[test]
fn junction_is_an_opaque_child_and_an_invalid_root() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    fs::create_dir(&root)?;
    fs::create_dir(temp.path().join("external"))?;
    fs::write(temp.path().join("external/file"), "secret")?;
    let result = Command::new("cmd.exe")
        .current_dir(temp.path())
        .args(["/D", "/C", r"mklink /J root\junction external"])
        .output()?;
    assert!(result.status.success(), "{result:?}");
    opaque_children(&root, 1)
}

#[test]
fn symlink_files_and_directories_never_become_candidates() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("root");
    fs::create_dir(&root)?;
    let target = temp.path().join("external");
    fs::create_dir(&target)?;
    fs::write(target.join("file"), "secret")?;
    if let Err(e) = symlink_dir(&target, root.join("dir")) {
        if e.raw_os_error() == Some(1314) {
            eprintln!("Skipped Windows symlinks, missing privilege (1314)");
            return Ok(());
        }
        return Err(e.into());
    }
    symlink_file(target.join("file"), root.join("link"))?;
    opaque_children(&root, 2)
}

#[test]
fn volume_root_and_slash_separated_attributes() -> TestResult {
    let temp = tempfile::tempdir()?;
    let volume = temp.path().ancestors().last().unwrap();
    let tree = NativeTree::open(volume)?;
    assert_eq!(tree.root().attribute("path")?.unwrap().value(), ".");
    assert_eq!(
        tree.root().attribute("name")?.unwrap().value(),
        volume.to_str().unwrap()
    );
    assert_eq!(tree.directory_reads(), 0);
    fs::create_dir(temp.path().join("A"))?;
    fs::write(temp.path().join("A/File.RS"), [])?;
    let q = CompiledQuery::compile("string(//file/@path)")?;
    assert_eq!(
        q.evaluate(temp.path())?,
        QueryValue::String("A/File.RS".into())
    );
    Ok(())
}
