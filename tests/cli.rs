//! Exercise the actual binary, including argument encoding and both output streams.
mod common;

use common::Reference;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use xpath_over_fs::{CompiledQuery, QueryValue, ResultNode};

type TestResult = Result<(), Box<dyn std::error::Error>>;
const REFERENCE: &str = include_str!("../docs/reference-tree.md");

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_xpath-over-fs"))
}

fn xfsq() -> Command {
    Command::new(env!("CARGO_BIN_EXE_xfsq"))
}

fn query(root: &Path, source: &str, options: &[&str]) -> Output {
    let run = |mut cmd: Command| cmd.args(options).arg(root).arg(source).output().unwrap();
    let long = run(cli());
    let short = run(xfsq());
    assert_eq!(long.status, short.status, "{source}: {long:?} {short:?}");
    assert_eq!(long.stdout, short.stdout, "{source}");
    let expected = String::from_utf8_lossy(&long.stderr).replacen("xpath-over-fs: ", "xfsq: ", 1);
    assert_eq!(short.stderr, expected.as_bytes(), "{source}");
    long
}

fn success(output: Output) -> Vec<u8> {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    output.stdout
}

fn failure(output: Output, code: i32, message: &str) {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let diagnostic = String::from_utf8(output.stderr).unwrap();
    assert!(diagnostic.starts_with("xpath-over-fs: "), "{diagnostic}");
    assert!(diagnostic.contains(message), "{diagnostic}");
}

// Take the backticked expressions in the first column, including alternatives.
// A Markdown-escaped union is an ordinary XPath union on the command line.
fn expressions(start: &str, end: &str) -> Vec<String> {
    let section = REFERENCE
        .split_once(start)
        .unwrap()
        .1
        .split_once(end)
        .unwrap()
        .0;
    section
        .lines()
        .filter(|line| line.starts_with("| `"))
        .flat_map(|line| {
            line.split_once(" | ")
                .unwrap()
                .0
                .split('`')
                .skip(1)
                .step_by(2)
        })
        .map(|s| s.replace(r"\|", "|"))
        .collect()
}

fn ordinary_path(path: &Path) -> String {
    path.to_str().unwrap().replace('\\', r"\\")
}

// The reference fixture contains printable names and values. Unusual names
// have independent byte-for-byte assertions below.
fn expected(value: &QueryValue) -> String {
    match value {
        QueryValue::Boolean(v) => format!("{v}\n"),
        QueryValue::Number(v) => format!("{v}\n"),
        QueryValue::String(v) => format!("{v}\n"),
        QueryValue::Nodes(nodes) => nodes
            .iter()
            .map(|node| match node {
                ResultNode::Document => "#document\n".to_owned(),
                ResultNode::Entry(e) => format!("{}\n", ordinary_path(&e.path)),
                ResultNode::Attribute { owner, name, value } => {
                    format!("{}\t@{name}\t{value}\n", ordinary_path(&owner.path))
                }
            })
            .collect(),
    }
}

#[test]
fn every_reference_expression_matches_library_values_and_order() -> TestResult {
    let fixture = Reference::new()?;
    let expressions = expressions("## Expected results", "## Expected I/O");
    assert_eq!(expressions.len(), 41);
    for source in expressions {
        let value = CompiledQuery::compile(&source)?.evaluate(&fixture.root)?;
        let stdout = success(query(&fixture.root, &source, &[]));
        assert_eq!(stdout, expected(&value).as_bytes(), "{source}");
        let implicit = xfsq().current_dir(&fixture.root).arg(&source).output()?;
        // The OS can expand an intermediate alias such as /var when changing cwd.
        let explicit = cli()
            .current_dir(&fixture.root)
            .args([".", &source])
            .output()?;
        assert_eq!(success(implicit), success(explicit), "{source}");
    }
    Ok(())
}

#[test]
fn all_documented_rejections_precede_root_access_even_with_content_enabled() -> TestResult {
    let fixture = Reference::new()?;
    let missing = fixture.root.join("missing");
    let mut invalid = expressions("## Rejection and failure cases", "For the following cases");
    assert_eq!(invalid.len(), 12);
    invalid.push("//file[fs:contains(., 'hello')]".into());
    for source in invalid {
        let error = CompiledQuery::compile(&source).unwrap_err();
        failure(query(&missing, &source, &[]), 2, &error.to_string());
        let implicit = xfsq().current_dir(&fixture.root).arg(&source).output()?;
        assert_eq!(implicit.status.code(), Some(2));
        assert!(implicit.stdout.is_empty());
        assert_eq!(
            implicit.stderr,
            format!("xfsq: invalid XPath: {error}\n").as_bytes()
        );
    }
    Ok(())
}

#[test]
fn limits_are_inclusive_and_never_truncate_results() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let all = success(query(root, "//file", &[]));
    for args in [
        &["--max-depth", "3"][..],
        &["--max-entries=12"],
        &["--max-depth=3", "--max-entries", "12"],
    ] {
        assert_eq!(success(query(root, "//file", args)), all);
    }
    for source in ["//file", "(//file)[1]", "count(//file)", "//file/@size"] {
        failure(
            query(root, source, &["--max-depth", "2"]),
            3,
            "depth limit 2",
        );
        failure(
            query(root, source, &["--max-entries", "11"]),
            3,
            "entry limit 11",
        );
    }
    failure(query(root, "/", &["--max-entries=0"]), 3, "entry limit 0");
    assert_eq!(
        success(query(root, "/", &["--max-depth=0"])),
        b"#document\n"
    );
    Ok(())
}

#[test]
fn null_output_keeps_only_complete_entry_collections() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let mut bytes = Vec::new();
    for file in ["Cargo.toml", "README.md"] {
        bytes.extend_from_slice(root.join(file).to_str().unwrap().as_bytes());
        bytes.push(0);
    }
    assert_eq!(success(query(root, "/directory/file", &["-0"])), bytes);
    assert!(success(query(root, "//other", &["--null"])).is_empty());
    for source in [
        "//file | //file/@size",
        "/",
        "true()",
        "string(.)",
        "count(//file)",
    ] {
        failure(query(root, source, &["--null"]), 2, "--null");
    }
    Ok(())
}

#[test]
fn mixed_nodes_and_scalar_edge_cases_have_stable_records() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let source = "/directory/@name | /directory | / | /directory/file[1]";
    let value = CompiledQuery::compile(source)?.evaluate(root)?;
    assert_eq!(
        success(query(root, source, &[])),
        expected(&value).as_bytes()
    );
    for (source, value) in [
        ("-1.25", "-1.25\n"),
        ("1 div 0", "Infinity\n"),
        ("-1 div 0", "-Infinity\n"),
        ("0 div 0", "NaN\n"),
        ("true()", "true\n"),
        ("''", "\n"),
        ("'one\ntwo\tthree\\end'", "one\\ntwo\\tthree\\\\end\n"),
    ] {
        assert_eq!(
            success(query(root, source, &[])),
            value.as_bytes(),
            "{source}"
        );
    }
    Ok(())
}

#[test]
fn help_version_and_argument_errors_are_separate_from_evaluation() -> TestResult {
    let help = success(cli().arg("--help").output()?);
    assert!(String::from_utf8(help)?.contains("--max-depth"));
    assert_eq!(
        success(cli().arg("-V").output()?),
        concat!("xpath-over-fs ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
    for args in [
        &[][..],
        &["."],
        &["--"],
        &["--bogus", ".", "/"],
        &[".", "/", "extra"],
        &["--max-depth"],
        &["--max-depth", "-1", ".", "/"],
        &["--max-depth=1", "--max-depth=2", ".", "/"],
        &["--max-entries=", ".", "/"],
        &["--max-entries=1.5", ".", "/"],
        &["--max-entries=9999999999999999999999", ".", "/"],
    ] {
        failure(cli().args(args).output()?, 2, "--help");
    }
    let temp = tempfile::tempdir()?;
    fs::create_dir(temp.path().join("-root"))?;
    let output = cli()
        .current_dir(temp.path())
        .args(["--", "-root", "string(/directory/@name)"])
        .output()?;
    assert_eq!(success(output), b"-root\n");
    Ok(())
}

#[test]
fn missing_and_regular_file_roots_are_io_errors() -> TestResult {
    let fixture = Reference::new()?;
    for name in ["missing", "README.md"] {
        let path = fixture.root.join(name);
        let error = CompiledQuery::compile("//file")?
            .evaluate(&path)
            .unwrap_err();
        failure(query(&path, "//file", &[]), 1, &error.to_string());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn unusual_paths_and_attribute_values_cannot_split_records() -> TestResult {
    use std::os::unix::ffi::OsStrExt;
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let file = root.join("a b\nc\t\\d\r\u{1b}é");
    fs::write(&file, [])?;
    let name = r"a b\nc\t\\d\r\u{1b}é";
    let escaped = format!("{}/{name}", ordinary_path(root));
    assert_eq!(
        success(query(root, "//file", &[])),
        format!("{escaped}\n").as_bytes()
    );
    assert_eq!(
        success(query(root, "//file/@name", &[])),
        format!("{escaped}\t@name\t{name}\n").as_bytes()
    );
    let mut raw = file.as_os_str().as_bytes().to_vec();
    raw.push(0);
    assert_eq!(success(query(root, "//file", &["--null"])), raw);
    let invalid = std::ffi::OsStr::from_bytes(b"\xff");
    failure(cli().arg(root).arg(invalid).output()?, 2, "Unicode");
    Ok(())
}

#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn non_unicode_root_and_filename_round_trip_as_native_bytes() -> TestResult {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let temp = tempfile::tempdir()?;
    let root = temp.path().join(OsStr::from_bytes(b"\xfe"));
    fs::create_dir(&root)?;
    let file = root.join(OsStr::from_bytes(b"\xff"));
    fs::write(&file, [])?;
    let escaped = format!("{}/\\xFE/\\xFF\n", ordinary_path(temp.path()));
    assert_eq!(success(query(&root, "//file", &[])), escaped.as_bytes());
    let mut raw = file.as_os_str().as_bytes().to_vec();
    raw.push(0);
    assert_eq!(success(query(&root, "//file", &["-0"])), raw);
    failure(query(&root, "//file/@name", &[]), 1, "encode attribute");
    Ok(())
}

#[cfg(unix)]
#[test]
fn linked_root_and_denied_late_subtree_never_emit_partial_success() -> TestResult {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let link = root.with_file_name("link");
    symlink(root, &link)?;
    failure(query(&link, "/directory", &[]), 1, "validate root");
    let denied = root.join("vendor/dep");
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000))?;
    let result = CompiledQuery::compile("//file")?.evaluate(root);
    let output = query(root, "//file", &[]);
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700))?;
    match result {
        Err(xpath_over_fs::EvaluationError::Io(error)) => {
            assert_eq!(error.path(), denied);
            assert_eq!(
                error.io_error().kind(),
                std::io::ErrorKind::PermissionDenied
            );
            failure(output, 1, &error.to_string());
            eprintln!("Mode 000 blocked the late directory listing");
        }
        Ok(value) => {
            eprintln!("Privileged runner bypassed mode 000");
            assert_eq!(success(output), expected(&value).as_bytes());
        }
        Err(other) => panic!("unexpected failure: {other}"),
    }
    Ok(())
}

#[cfg(unix)]
#[path = "cli/sinks.rs"]
mod sinks;

#[test]
fn short_command_identifies_itself_and_accepts_an_implicit_root() -> TestResult {
    let help = String::from_utf8(success(xfsq().arg("-h").output()?))?;
    assert!(
        help.contains("Usage: xfsq") && help.contains("[ROOT]") && !help.contains("xpath-over-fs")
    );
    assert_eq!(
        success(xfsq().arg("-V").output()?),
        concat!("xfsq ", env!("CARGO_PKG_VERSION"), "\n").as_bytes()
    );
    assert_eq!(success(xfsq().args(["--", "-2"]).output()?), b"-2\n");
    let missing = xfsq().output()?;
    assert_eq!(missing.status.code(), Some(2));
    assert!(missing.stderr.starts_with(b"xfsq: missing XPATH"));
    let fixture = Reference::new()?;
    let implicit = xfsq()
        .current_dir(&fixture.root)
        .args(["--null", "--max-entries=12", "//file"])
        .output()?;
    assert_eq!(
        success(implicit),
        success(
            cli()
                .current_dir(&fixture.root)
                .args(["--null", ".", "//file"])
                .output()?
        )
    );
    Ok(())
}

#[path = "cli/diagnostics.rs"]
mod diagnostics;
