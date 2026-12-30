#![cfg(windows)]

use std::io::ErrorKind;
use std::os::windows::fs::{symlink_dir, symlink_file};
use std::{fs, path::Path, process::Command};
use xpath_over_fs::{
    CompiledQuery, ErrorPolicy, EvaluationError, NativeTree, NodeKind, QueryLimits, QueryOptions,
    QueryValue, ResultNode,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn opaque_children(root: &Path, entries: usize) -> TestResult {
    let tree = NativeTree::open(root)?;
    assert_eq!(tree.root().children()?.len(), entries);
    for child in tree.root().children()? {
        assert!(matches!(child.kind(), NodeKind::Other | NodeKind::Symlink));
        assert_eq!(child.children()?.len(), 0);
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

/// The same redirection is followed when the caller names it as the root.
fn followed_as_root(link: &Path) -> TestResult {
    let tree = NativeTree::open(link)?;
    assert_eq!(tree.root().path().as_deref(), Some(link));
    let QueryValue::Nodes(files) = CompiledQuery::compile("//file")?.evaluate(link)? else {
        panic!()
    };
    assert!(matches!(&files[..], [ResultNode::Entry(file)] if file.path == link.join("file")));
    Ok(())
}

#[test]
fn junction_is_an_opaque_child_and_a_valid_root() -> TestResult {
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
    opaque_children(&root, 1)?;
    followed_as_root(&root.join("junction"))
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
    opaque_children(&root, 2)?;
    assert!(NativeTree::open(root.join("link")).is_err());
    followed_as_root(&root.join("dir"))
}

#[test]
fn denied_directory_is_skipped_and_reported_unless_strict() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let denied = root.join("denied");
    fs::create_dir(&denied)?;
    fs::write(denied.join("hidden"), [])?;
    fs::write(root.join("visible"), [])?;
    // Deny Everyone, by its language-independent SID, the right to list entries.
    let icacls = |args: [&str; 2]| -> TestResult {
        let output = Command::new("icacls").arg(&denied).args(args).output()?;
        assert!(output.status.success(), "{output:?}");
        Ok(())
    };
    let options = QueryOptions {
        on_error: ErrorPolicy::Skip,
        ..QueryOptions::default()
    };
    icacls(["/deny", "*S-1-1-0:(RD)"])?;
    if fs::read_dir(&denied).is_ok() {
        // An enabled backup privilege, as in an elevated SSH session, ignores the denial.
        eprintln!("Privileged runner bypassed the denied directory");
        return icacls(["/remove:d", "*S-1-1-0"]);
    }
    // Parentheses bypass the specialized plan.
    let results = ["count(//file)", "(count(//file))"].map(|source| {
        let query = CompiledQuery::compile(source).unwrap();
        let skipping = query.evaluate_with_options(root, &options);
        (skipping, query.evaluate(root))
    });
    let xfsq = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_xfsq"));
        command.args(args).arg(root).arg("count(//file)").output()
    };
    let (skipping, strict) = (xfsq(&[]), xfsq(&["--strict"]));
    let partial_json = xfsq(&["--json"]);
    let strict_json = xfsq(&["--json", "--strict"]);
    let denied_root = [&["--json"][..], &["--json", "--strict"]].map(|args| {
        ["count(/directory)", "count(//file)"].map(|expr| {
            Command::new(env!("CARGO_BIN_EXE_xfsq"))
                .args(args)
                .arg(&denied)
                .arg(expr)
                .output()
        })
    });
    icacls(["/remove:d", "*S-1-1-0"])?;

    for [root_only, recursive] in denied_root {
        let (root_only, recursive) = (root_only?, recursive?);
        assert!(root_only.status.success() && root_only.stderr.is_empty());
        let value: serde_json::Value = serde_json::from_slice(&root_only.stdout)?;
        assert_eq!(value["result"]["value"], 1.0);
        assert_eq!(recursive.status.code(), Some(1));
        assert!(recursive.stdout.is_empty());
        let failure: serde_json::Value = serde_json::from_slice(&recursive.stderr)?;
        assert_eq!(failure["status"], "error");
        assert_eq!(failure["error"]["operation"], "read directory");
        assert_eq!(failure["error"]["path"], ".");
    }

    let partial = partial_json?;
    let fatal = strict_json?;
    assert_eq!(partial.status.code(), Some(1));
    assert_eq!(fatal.status.code(), Some(1));
    assert!(partial.stderr.is_empty() && fatal.stdout.is_empty());
    let report: serde_json::Value = serde_json::from_slice(&partial.stdout)?;
    let failure: serde_json::Value = serde_json::from_slice(&fatal.stderr)?;
    assert_eq!(report["status"], "partial");
    assert_eq!(report["result"]["value"], 1.0);
    assert_eq!(report["skipped"][0]["path"], "denied");
    assert_eq!(failure["status"], "error");
    assert_eq!(failure["error"], report["skipped"][0]);

    for (skipping, strict) in results {
        let evaluation = skipping?;
        assert_eq!(evaluation.value, QueryValue::Number(1.0));
        assert_eq!(evaluation.skipped.len(), 1);
        let Err(EvaluationError::Io(strict)) = strict else {
            panic!("{strict:?}")
        };
        for error in [&evaluation.skipped[0], &strict] {
            assert_eq!(error.path(), denied);
            assert_eq!(error.operation(), "read directory");
            assert_eq!(error.io_error().kind(), ErrorKind::PermissionDenied);
        }
    }
    for (output, stdout, prefix) in [
        (skipping?, "1\n", "xfsq: skipped: read directory "),
        (strict?, "", "xfsq: read directory "),
    ] {
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert_eq!(output.stdout, stdout.as_bytes());
        let stderr = String::from_utf8(output.stderr)?;
        assert!(stderr.starts_with(prefix), "{stderr}");
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
    }
    Ok(())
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
