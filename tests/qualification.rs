//! Runtime contract checks for the first library release.
mod common;

use common::Reference;
use std::fs;
use std::path::Path;
use xpath_over_fs::{
    CompileErrorKind as Kind, CompiledQuery, EvaluationStats, QueryLimits, QueryValue, ResultNode,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn check(root: &Path, source: &str, expected: QueryValue) {
    let query = CompiledQuery::compile(source).unwrap_or_else(|e| panic!("{source}: {e}"));
    let actual = query
        .evaluate(root)
        .unwrap_or_else(|e| panic!("{source}: {e}"));
    assert_eq!(actual, expected, "{source}");
}

#[test]
fn runtime_navigation_and_axis_direction() -> TestResult {
    let fixture = Reference::new()?;
    for (source, count) in [
        ("./directory/child::node()", 5),
        ("//file/self::file", 7),
        ("//file/parent::directory", 4),
        ("//file/attribute::name", 7),
        ("/directory/descendant::directory", 4),
        ("/directory/descendant-or-self::directory", 5),
        ("//file[@name='example.rs']/ancestor::directory", 3),
        ("//file[@name='example.rs']/ancestor-or-self::*", 4),
        ("//file[@name='Cargo.toml']/following-sibling::file", 2),
        ("//file[@name='main.rs']/preceding-sibling::file", 1),
        ("//file/../file", 7),
        ("(//file | //directory)[position() <= 3]", 3),
        ("//file[@depth=2][position()=last()]", 2),
    ] {
        check(
            &fixture.root,
            &format!("count({source})"),
            QueryValue::Number(count.into()),
        );
    }
    Ok(())
}

#[test]
fn runtime_functions_conversions_and_operators() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    for (source, expected) in [
        ("name()", ""),
        ("name(//file)", "file"),
        ("string()", ""),
        ("string(sum(//file/@size))", "5"),
        ("concat('files=', count(//file), '!')", "files=7!"),
        ("substring('abc', 2)", "bc"),
        ("substring('café', 3, 2)", "fé"),
        ("substring-before(//file/@name, '.')", "Cargo"),
        ("substring-after(//file/@name, '.')", "toml"),
        ("normalize-space()", ""),
        ("normalize-space(' a  b ')", "a b"),
        ("translate('a-b', 'ab-', 'AB')", "AB"),
        ("string(//file[@name='main.rs']/@size[number() = 5])", "5"),
    ] {
        check(root, source, QueryValue::String(expected.into()));
    }
    for (source, expected) in [
        ("position()", 1.0),
        ("last()", 1.0),
        ("number(//file[@name='main.rs']/@size)", 5.0),
        ("string-length()", 0.0),
        ("string-length('café')", 4.0),
        ("floor(-1.2)", -2.0),
        ("ceiling(-1.2)", -1.0),
        ("round(-1.5)", -1.0),
        ("2 + 5 * 4 div 2 - 7 mod 3", 11.0),
        ("count(//file[contains(@name, '.rs')])", 4.0),
        ("count(//file[starts-with(@name, 'Cargo')])", 2.0),
    ] {
        check(root, source, QueryValue::Number(expected));
    }
    for (source, expected) in [
        ("boolean(//file)", true),
        ("boolean(//symlink)", false),
        ("true() and not(false())", true),
        ("false() or (2 > 1 and 2 >= 2 and 1 < 2 and 2 <= 2)", true),
        ("//file/@size = 5 and //file/@size != 5", true),
        ("number() = number()", false),
    ] {
        check(root, source, QueryValue::Boolean(expected));
    }
    Ok(())
}

#[test]
fn each_rejection_precedes_access_to_a_missing_root() -> TestResult {
    let fixture = Reference::new()?;
    let missing = fixture.root.join("missing");
    assert!(!missing.exists());
    for (source, kind) in [
        ("//file[", Kind::Syntax),
        ("//folder", Kind::UnknownEntryKind),
        ("//file/@owner", Kind::UnknownAttribute),
        ("//file/preceding::file", Kind::UnsupportedAxis),
        ("//file/text()", Kind::UnsupportedNodeTest),
        ("//ns:file", Kind::UnsupportedNamespace),
        ("$root", Kind::UnsupportedVariable),
        ("true() or matches('a','a')", Kind::UnsupportedFunction),
        ("count()", Kind::InvalidArity),
        ("count(42)", Kind::ExpectedNodeSet),
    ] {
        let rejected = CompiledQuery::compile(source).map(|query| query.evaluate(&missing));
        assert_eq!(rejected.unwrap_err().kind(), kind, "{source}");
    }
    Ok(())
}

#[test]
fn reference_stats_and_results_agree_in_one_evaluation() -> TestResult {
    let fixture = Reference::new()?;
    for (source, paths, dirs, metadata, entries) in [
        (
            "/directory/directory[@name='src']/file",
            &["src/lib.rs", "src/main.rs"][..],
            2,
            0,
            8,
        ),
        (
            "//file[@extension='rs']",
            &[
                "src/lib.rs",
                "src/main.rs",
                "tests/foo.rs",
                "vendor/dep/example.rs",
            ],
            5,
            0,
            12,
        ),
        (
            "//file[@extension='rs'][@size > 0]",
            &["src/main.rs"],
            5,
            4,
            12,
        ),
    ] {
        let (value, stats) = CompiledQuery::compile(source)?
            .evaluate_with_stats(&fixture.root, QueryLimits::default())?;
        assert_eq!(
            stats,
            EvaluationStats {
                directory_reads: dirs,
                metadata_reads: metadata,
                peak_retained_entries: entries,
            }
        );
        let QueryValue::Nodes(nodes) = value else {
            panic!("{source}")
        };
        let actual: Vec<_> = nodes
            .into_iter()
            .map(|node| match node {
                ResultNode::Entry(entry) => entry.path,
                _ => panic!("expected an entry for {source}"),
            })
            .collect();
        assert_eq!(
            actual,
            paths
                .iter()
                .map(|p| fixture.root.join(p))
                .collect::<Vec<_>>()
        );
    }
    Ok(())
}

#[test]
fn threshold_and_ignored_entries_match_the_reference_contract() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::File::create(root.join("a.rs"))?.set_len(1_048_576)?;
    fs::File::create(root.join("b.rs"))?.set_len(1_048_577)?;
    fs::write(root.join(".gitignore"), "*.rs\n")?;
    fs::write(root.join(".env"), [])?;
    check(root, "count(//file)", QueryValue::Number(4.0));
    check(
        root,
        "count(//file[not(@extension)])",
        QueryValue::Number(2.0),
    );
    check(
        root,
        "string(//file[@extension='rs'][@size > 1048576]/@name)",
        QueryValue::String("b.rs".into()),
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn evaluation_leaves_file_access_time_untouched_and_works_without_read_access() -> TestResult {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, UNIX_EPOCH};

    let fixture = Reference::new()?;
    let root = &fixture.root;
    let path = root.join("src/main.rs");
    let sentinel = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let times = fs::FileTimes::new().set_accessed(sentinel);
    fs::File::options()
        .write(true)
        .open(&path)?
        .set_times(times)?;
    let before = fs::metadata(&path)?.accessed()?;
    assert_eq!(before, sentinel);

    let exercise = || {
        check(root, "sum(//file/@size)", QueryValue::Number(5.0));
        check(
            root,
            "string(//file[@size>0])",
            QueryValue::String(String::new()),
        );
        check(
            root,
            "count(//file[contains(., 'hello')])",
            QueryValue::Number(0.0),
        );
        check(
            root,
            "boolean(//file[@name='main.rs']/@*)",
            QueryValue::Boolean(true),
        );
    };
    exercise();
    assert_eq!(fs::metadata(&path)?.accessed()?, before);
    // Positive control outside the evaluator. Some mounts disable atime updates.
    assert_eq!(fs::read(&path)?, b"hello");
    let observed_read = fs::metadata(&path)?.accessed()? != before;
    eprintln!("Control read changed atime: {observed_read}");

    fs::set_permissions(&path, fs::Permissions::from_mode(0o000))?;
    let denied = match fs::File::open(&path) {
        Ok(_) => false, // Privileged test runners can bypass mode bits.
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => true,
        Err(e) => return Err(e.into()),
    };
    eprintln!("Mode 000 blocked control open: {denied}");
    exercise();
    Ok(())
}

#[cfg(unix)]
#[test]
fn an_external_link_does_not_read_or_retain_its_target() -> TestResult {
    let fixture = Reference::new()?;
    let outside = tempfile::tempdir()?;
    fs::write(outside.path().join("outside.rs"), "never visited")?;
    std::os::unix::fs::symlink(outside.path(), fixture.root.join("external"))?;
    let query = CompiledQuery::compile("count(//file)")?;
    let (value, stats) = query.evaluate_with_stats(&fixture.root, QueryLimits::default())?;
    let (baseline, reference) =
        query.evaluate_reference_with_stats(&fixture.root, QueryLimits::default())?;
    assert_eq!(baseline, value);
    assert_eq!(reference.directory_reads, stats.directory_reads);
    assert_eq!(reference.peak_retained_entries, 13);
    assert_eq!(value, QueryValue::Number(7.0));
    assert_eq!(stats.directory_reads, 5);
    assert_eq!(stats.peak_retained_entries, 4);
    Ok(())
}

#[cfg(unix)]
#[test]
fn socket_is_an_opaque_other_node() -> TestResult {
    let temp = tempfile::tempdir()?;
    let _socket = std::os::unix::net::UnixListener::bind(temp.path().join("sock"))?;
    check(
        temp.path(),
        "string(//other/@name)",
        QueryValue::String("sock".into()),
    );
    check(
        temp.path(),
        "count(//other/* | //other/@size)",
        QueryValue::Number(0.0),
    );
    Ok(())
}
