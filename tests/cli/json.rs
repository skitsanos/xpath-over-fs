use super::*;
use serde_json::{Value, json};
use std::sync::LazyLock;
use xpath_over_fs::{CompileErrorKind, NodeKind, ResultEntry};

static SCHEMA: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let schema = serde_json::from_str(include_str!("../../docs/xfsq-v1.schema.json")).unwrap();
    jsonschema::meta::validate(&schema).unwrap();
    jsonschema::validator_for(&schema).unwrap()
});

fn decode(output: Output, code: i32, status: &str) -> Value {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    let (data, empty) = if status == "error" {
        (&output.stderr, &output.stdout)
    } else {
        (&output.stdout, &output.stderr)
    };
    assert!(empty.is_empty(), "{output:?}");
    assert_eq!(data.last(), Some(&b'\n'), "{output:?}");
    assert_eq!(data.iter().filter(|&&b| b == b'\n').count(), 1);
    let response: Value = serde_json::from_slice(data).unwrap();
    SCHEMA.validate(&response).unwrap();
    assert_eq!(response["status"], status);
    response
}

fn result(root: &Path, source: &str) -> Value {
    decode(query(root, source, &["--json"]), 0, "ok")["result"].take()
}

fn error(output: Output, exit: i32, code: &str) -> Value {
    let diagnostic = decode(output, exit, "error")["error"].take();
    assert_eq!(diagnostic["code"], code);
    diagnostic
}

fn identity(root: &Path, entry: &ResultEntry) -> Value {
    let kind = match entry.kind {
        NodeKind::Directory => "directory",
        NodeKind::File => "file",
        NodeKind::Symlink => "symlink",
        NodeKind::Other => "other",
        NodeKind::Document => unreachable!(),
    };
    let components = entry
        .path
        .strip_prefix(root)
        .unwrap()
        .iter()
        .map(|s| s.to_str().unwrap())
        .collect::<Vec<_>>();
    let path = if components.is_empty() {
        ".".to_owned()
    } else {
        components.join("/")
    };
    json!({"kind":kind,"depth":entry.depth,"path":path})
}

fn expected_node(root: &Path, node: &ResultNode) -> Value {
    match node {
        ResultNode::Document => json!({"type":"document"}),
        ResultNode::Entry(entry) => {
            let mut item = identity(root, entry);
            item["type"] = json!("entry");
            item
        }
        ResultNode::Attribute { owner, name, value } => json!({
            "type":"attribute", "owner":identity(root, owner), "name":name, "value":value
        }),
    }
}

#[test]
fn reference_values_and_mixed_nodes_match_the_library() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let mut cases = expressions("## Expected results", "## Expected I/O");
    assert_eq!(cases.len(), 41);
    cases.push("/ | /directory | //file | //file/@size | /directory/@path".into());
    for source in cases {
        let expected = match CompiledQuery::compile(&source)?.evaluate(root)? {
            QueryValue::Boolean(v) => json!({"type":"boolean","value":v}),
            QueryValue::Number(v) => json!({"type":"number","value":v}),
            QueryValue::String(v) => json!({"type":"string","value":v}),
            QueryValue::Nodes(nodes) => {
                let items: Vec<_> = nodes.iter().map(|n| expected_node(root, n)).collect();
                json!({"type":"nodes","value":items})
            }
        };
        assert_eq!(result(root, &source), expected, "{source}");
    }
    Ok(())
}

#[test]
fn numeric_edge_cases_preserve_type_and_sign() -> TestResult {
    let fixture = Reference::new()?;
    for (source, value) in [
        ("0", json!(0.0)),
        ("-0", json!("-0")),
        ("0 div 0", json!("NaN")),
        ("1 div 0", json!("Infinity")),
        ("-1 div 0", json!("-Infinity")),
        ("1 div 4", json!(0.25)),
    ] {
        assert_eq!(
            result(&fixture.root, source),
            json!({"type":"number","value":value})
        );
    }
    assert_eq!(
        result(&fixture.root, "'NaN'"),
        json!({"type":"string","value":"NaN"})
    );
    Ok(())
}

#[test]
fn rejections_keep_original_offsets_and_precede_access() -> TestResult {
    let fixture = Reference::new()?;
    let missing = fixture.root.join("missing");
    let mut cases = expressions("## Rejection and failure cases", "For the following cases");
    assert_eq!(cases.len(), 12);
    cases.extend(
        [
            "'é' + \u{1b}",
            "//unknown | //unknown",
            "//file[fs:contains(., 'hello')]",
        ]
        .map(str::to_owned),
    );
    for source in cases {
        let err = CompiledQuery::compile(&source).unwrap_err();
        let code = if err.kind() == CompileErrorKind::Syntax {
            "syntax"
        } else {
            "unsupported"
        };
        let diagnostic = error(query(&missing, &source, &["--json"]), 2, code);
        assert_eq!(diagnostic["message"], err.message());
        assert_eq!(
            diagnostic.get("offset").cloned(),
            err.offset().map(Value::from)
        );
    }
    Ok(())
}

#[test]
fn usage_and_operands_respect_option_boundaries() -> TestResult {
    for args in [
        &["--null", "--json", "//file"][..],
        &["--json", "-0", "//file"],
        &["--json"],
        &["--unknown", "--json", "/"],
        &["--max-depth=bad", "--json", "/"],
        &["--json", "--exclude", "a/b", "/"],
    ] {
        error(xfsq().args(args).output()?, 2, "usage");
    }
    let fixture = Reference::new()?;
    fs::create_dir(fixture.root.join("--json"))?;
    let run = |args: &[&str]| {
        xfsq()
            .current_dir(&fixture.root)
            .args(args)
            .output()
            .unwrap()
    };
    assert_eq!(success(run(&["--", "--json", "true()"])), b"true\n");
    assert_eq!(success(run(&["--exclude", "--json", "true()"])), b"true\n");
    let implicit = decode(
        run(&["--exclude", "vendor", "--json", "count(//file)"]),
        0,
        "ok",
    );
    assert_eq!(implicit["result"]["value"], 5.0);
    Ok(())
}

#[test]
fn limits_and_root_failures_never_expose_absolute_paths() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let diagnostic = error(query(&root.join("missing"), "/", &["--json"]), 1, "io");
    assert_eq!(diagnostic["path"], ".");
    assert_eq!(diagnostic["operation"], "validate root");
    assert!(!diagnostic["message"].as_str().unwrap().contains("missing"));
    for (option, code, limit, path) in [
        ("--max-depth=2", "depth_limit", 2, "vendor/dep"),
        ("--max-entries=11", "entry_limit", 11, "vendor/dep"),
        ("--max-entries=0", "entry_limit", 0, "."),
    ] {
        let d = error(query(root, "//file", &["--json", option]), 3, code);
        assert_eq!(d["limit"], limit);
        assert_eq!(d["path"], path);
    }
    assert_eq!(
        result(&root.join("src/.."), "//file[1]")["value"][1]["path"],
        "src/lib.rs"
    );
    Ok(())
}

#[test]
fn schema_rejects_contradictory_outcomes() {
    let ok = json!({"version":1,"status":"ok","result":{"type":"nodes","value":[]},"skipped":[]});
    for (key, value) in [
        ("version", json!(2)),
        ("status", json!("partial")),
        ("error", json!({})),
        (
            "skipped",
            json!([{"code":"io","operation":"read directory","path":"x","message":"denied"}]),
        ),
        ("result", json!({"type":"number","value":null})),
        (
            "result",
            json!({"type":"nodes","value":[{"type":"attribute","name":"size","value":"1"}]}),
        ),
    ] {
        let mut invalid = ok.clone();
        invalid[key] = value;
        assert!(!SCHEMA.is_valid(&invalid), "{invalid}");
    }
}

#[test]
#[cfg(unix)]
fn partial_values_include_ordered_reports_and_fatal_errors_override_skips() -> TestResult {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let denied = [root.join("src"), root.join("tests")];
    let set_mode = |mode| {
        denied
            .iter()
            .try_for_each(|dir| fs::set_permissions(dir, fs::Permissions::from_mode(mode)))
    };
    let cases = [
        ("//file[@name='main.rs']", json!([])),
        ("count(//file[@name='main.rs'])", json!(0.0)),
        ("boolean(//file[@name='main.rs'])", json!(false)),
        ("string(//file[@name='main.rs']/@name)", json!("")),
        ("count(//file)", json!(4.0)),
    ];
    set_mode(0o000)?;
    let privileged = fs::read_dir(&denied[0]).is_ok();
    let outputs = cases.map(|(source, expected)| {
        let partial = query(root, source, &["--json"]);
        let strict = query(root, source, &["--strict", "--json"]);
        let clean = query(
            root,
            source,
            &["--json", "--exclude=src", "--exclude=tests"],
        );
        (expected, partial, strict, clean)
    });
    let over = query(root, "//file", &["--json", "--max-depth=2"]);
    set_mode(0o700)?;
    if privileged {
        eprintln!("Privileged runner bypassed mode 000");
        return Ok(());
    }

    for (expected, partial, strict, clean) in outputs {
        let report = decode(partial, 1, "partial");
        assert_eq!(report["result"]["value"], expected);
        assert_eq!(report["result"], decode(clean, 0, "ok")["result"]);
        let skipped = report["skipped"].as_array().unwrap();
        assert_eq!(skipped.len(), 2);
        for (d, path) in skipped.iter().zip(["src", "tests"]) {
            assert_eq!(d["path"], path);
            assert_eq!(d["code"], "io");
            assert_eq!(d["operation"], "read directory");
        }
        assert_eq!(error(strict, 1, "io"), skipped[0]);
    }
    assert_eq!(error(over, 3, "depth_limit")["path"], "vendor/dep");
    Ok(())
}

#[test]
#[cfg(unix)]
fn control_characters_and_links_preserve_relative_identity() -> TestResult {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir()?;
    let dir = temp.path().join("real");
    fs::create_dir(&dir)?;
    let alias = temp.path().join("alias");
    symlink(&dir, &alias)?;
    let name = "a b\nc\t\\d\r\u{1b}\"";
    fs::write(dir.join(name), [])?;
    symlink(&dir, dir.join("link"))?;
    let nodes = result(&alias, "//file | //file/@name | //symlink");
    assert_eq!(nodes["value"][0]["path"], name);
    assert_eq!(nodes["value"][1]["owner"]["path"], name);
    assert_eq!(nodes["value"][1]["value"], name);
    assert_eq!(nodes["value"][2]["kind"], "symlink");
    Ok(())
}

#[test]
#[cfg(all(unix, not(target_vendor = "apple")))]
fn non_unicode_paths_and_encoding_errors_are_lossless() -> TestResult {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let temp = tempfile::tempdir()?;
    let root = temp.path().join(OsStr::from_bytes(b"\xfe"));
    fs::create_dir(&root)?;
    fs::write(root.join(OsStr::from_bytes(b"\xff")), [])?;
    let expected = json!({"encoding":"unix-bytes","units":[255]});
    let nodes = result(&root, "//file | //file/@size");
    assert_eq!(nodes["value"][0]["path"], expected);
    assert_eq!(nodes["value"][1]["owner"]["path"], expected);
    let source = "//file/@name | //file/@path";
    let partial = decode(query(&root, source, &["--json"]), 1, "partial");
    assert_eq!(partial["result"]["value"], json!([]));
    let strict = error(query(&root, source, &["--json", "--strict"]), 1, "encoding");
    assert_eq!(strict["path"], expected);
    assert_eq!(partial["skipped"], json!([strict]));
    Ok(())
}

#[test]
#[cfg(unix)]
fn failed_stdout_write_reports_one_diagnostic() -> TestResult {
    let fixture = Reference::new()?;
    let file = tempfile::NamedTempFile::new()?;
    for size in [4, 32768] {
        let output = xfsq()
            .arg("--json")
            .arg(&fixture.root)
            .arg(format!("'{}'", "a".repeat(size)))
            .stdout(fs::File::open(file.path())?)
            .output()?;
        assert_eq!(error(output, 1, "output")["operation"], "write stdout");
    }
    assert_eq!(file.as_file().metadata()?.len(), 0);
    Ok(())
}

#[test]
#[cfg(unix)]
fn denied_root_listing_is_fatal_only_when_requested() -> TestResult {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::write(root.join("item"), [])?;
    fs::set_permissions(root, fs::Permissions::from_mode(0o000))?;
    let control = fs::read_dir(root);
    let outputs = [&["--json"][..], &["--json", "--strict"]].map(|args| {
        (
            query(root, "count(/directory)", args),
            query(root, "count(//file)", args),
        )
    });
    fs::set_permissions(root, fs::Permissions::from_mode(0o700))?;
    let Err(denial) = control else {
        eprintln!("Privileged runner bypassed mode 000 on the query root");
        return Ok(());
    };
    assert_eq!(denial.kind(), std::io::ErrorKind::PermissionDenied);
    for (root_only, recursive) in outputs {
        assert_eq!(decode(root_only, 0, "ok")["result"]["value"], 1.0);
        let diagnostic = error(recursive, 1, "io");
        assert_eq!(diagnostic["operation"], "read directory");
        assert_eq!(diagnostic["path"], ".");
    }
    Ok(())
}

#[test]
fn documented_responses_validate_against_the_published_schema() {
    for doc in [
        include_str!("../../docs/json.md"),
        include_str!("../../docs/cli.md"),
        include_str!("../../docs/PRD.md"),
    ] {
        let lf = doc.replace("\r\n", "\n");
        for source in [&lf, &lf.replace('\n', "\r\n")] {
            let normalized = source.replace("\r\n", "\n");
            let examples = normalized.split("```json\n").skip(1);
            assert!(examples.clone().next().is_some());
            for block in examples {
                let (example, _) = block.split_once("\n```").unwrap();
                let response = serde_json::from_str(example).unwrap();
                SCHEMA.validate(&response).unwrap();
            }
        }
    }
}
