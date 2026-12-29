mod common;

use common::Reference;
use std::fs;
use std::path::Path;
use xpath_over_fs::{
    CompiledQuery, EvaluationError, NodeKind, QueryLimits, QueryValue, ResultEntry, ResultNode,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn run(root: &Path, source: &str) -> QueryValue {
    CompiledQuery::compile(source)
        .unwrap()
        .evaluate(root)
        .unwrap_or_else(|e| panic!("{source}: {e}"))
}

fn entry(root: &Path, relative: &str) -> ResultEntry {
    let path = if relative == "." {
        root.to_owned()
    } else {
        root.join(relative)
    };
    let kind = if matches!(relative, "." | "src" | "tests" | "vendor" | "vendor/dep") {
        NodeKind::Directory
    } else {
        NodeKind::File
    };
    let depth = path.strip_prefix(root).unwrap().components().count();
    ResultEntry { path, kind, depth }
}

fn attribute(root: &Path, relative: &str, name: &'static str, value: &str) -> ResultNode {
    ResultNode::Attribute {
        owner: entry(root, relative),
        name,
        value: value.to_owned(),
    }
}

fn check_entries(root: &Path, source: &str, paths: &[&str]) {
    let expected = paths
        .iter()
        .map(|p| ResultNode::Entry(entry(root, p)))
        .collect();
    assert_eq!(run(root, source), QueryValue::Nodes(expected), "{source}");
}

const FILES: [&str; 7] = [
    "Cargo.toml",
    "README.md",
    "src/lib.rs",
    "src/main.rs",
    "tests/foo.rs",
    "vendor/dep/Cargo.toml",
    "vendor/dep/example.rs",
];

#[test]
fn product_questions_and_nested_project_ancestors() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let projects = "//directory[file[@name='Cargo.toml'] and directory[@name='src'] and not(directory[@name='tests'])]";
    check_entries(root, projects, &[]);
    check_entries(root, "//file[@extension='rs'][@size > 1048576]", &[]);
    check_entries(root, "//directory[not(*)]", &[]);
    check_entries(
        root,
        "//file[@extension='rs']/ancestor::directory[file[@name='Cargo.toml']][1]",
        &[".", "vendor/dep"],
    );
    assert_eq!(run(root, "sum(//file/@size)"), QueryValue::Number(5.0));
    fs::remove_dir_all(root.join("tests"))?;
    check_entries(root, projects, &["."]);
    Ok(())
}

#[test]
fn document_and_native_entries_have_separate_identities() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    for source in ["/", ".", "/directory/.."] {
        assert_eq!(
            run(root, source),
            QueryValue::Nodes(vec![ResultNode::Document])
        );
    }
    for source in [
        "..",
        "/directory/../..",
        "//file[@name='cargo.toml']",
        "//symlink",
        "//other",
        "//directory/@size",
        "//file[not(@extension)]",
    ] {
        check_entries(root, source, &[]);
    }
    check_entries(root, "/directory", &["."]);
    for source in ["/directory/*", "directory/child::node()"] {
        check_entries(
            root,
            source,
            &["Cargo.toml", "README.md", "src", "tests", "vendor"],
        );
    }
    check_entries(
        root,
        "//directory",
        &[".", "src", "tests", "vendor", "vendor/dep"],
    );
    check_entries(root, "//file", &FILES);
    check_entries(
        root,
        "//directory[file[@name='Cargo.toml']]",
        &[".", "vendor/dep"],
    );
    check_entries(root, "//directory[not(file)]", &["vendor"]);
    Ok(())
}

#[test]
fn positional_filters_and_reverse_axes_preserve_context() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    check_entries(root, "//file[1]", &[FILES[0], FILES[2], FILES[4], FILES[5]]);
    check_entries(root, "(//file)[1]", &FILES[..1]);
    check_entries(
        root,
        "//file[@extension='rs'][last()]",
        &[FILES[3], FILES[4], FILES[6]],
    );
    check_entries(root, "//file[1][@extension='rs']", &[FILES[2], FILES[4]]);
    check_entries(
        root,
        "//file[@extension='rs'][1]",
        &[FILES[2], FILES[4], FILES[6]],
    );
    check_entries(
        root,
        "//file/ancestor::directory[1]",
        &[".", "src", "tests", "vendor/dep"],
    );
    check_entries(
        root,
        "//file[@name='main.rs']/preceding-sibling::file[1]",
        &[FILES[2]],
    );
    check_entries(
        root,
        "//directory[@name='vendor']/preceding-sibling::*[1]",
        &["tests"],
    );
    check_entries(
        root,
        "(//directory[@name='vendor']/preceding-sibling::*)[1]",
        &["Cargo.toml"],
    );
    check_entries(
        root,
        "//file[@name='main.rs'] | //file[@depth=2]",
        &FILES[2..5],
    );
    check_entries(root, "/directory/directory[@name='src']/file", &FILES[2..4]);
    check_entries(
        root,
        "//file[@extension='rs']",
        &[FILES[2], FILES[3], FILES[4], FILES[6]],
    );
    check_entries(root, "//file[@extension='rs'][@size > 0]", &["src/main.rs"]);
    check_entries(
        root,
        "//file[not(ancestor::directory[@name='vendor'])]",
        &FILES[..5],
    );
    Ok(())
}

#[test]
fn attributes_retain_owners_and_sort_between_parent_and_children() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let paths = FILES.map(|p| attribute(root, p, "path", p)).to_vec();
    assert_eq!(run(root, "//file/@path"), QueryValue::Nodes(paths));
    let union = "/directory/file[1] | /directory/@path | /directory | /directory/@name | / | /directory/@name";
    assert_eq!(
        run(root, union),
        QueryValue::Nodes(vec![
            ResultNode::Document,
            ResultNode::Entry(entry(root, ".")),
            attribute(root, ".", "name", "data"),
            attribute(root, ".", "path", "."),
            ResultNode::Entry(entry(root, "Cargo.toml")),
        ])
    );
    assert_eq!(
        run(root, "//file[@name='main.rs']/@size"),
        QueryValue::Nodes(vec![attribute(root, "src/main.rs", "size", "5")])
    );
    check_entries(root, "//file/@name/..", &FILES);
    check_entries(root, "//file/@path/child::node()", &[]);
    assert_eq!(
        run(root, "//file/@name[1]"),
        run(root, "//file/attribute::name")
    );
    Ok(())
}

#[test]
fn wildcard_drops_absent_attributes_before_positional_filters() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    fs::write(root.join(".env"), [])?;
    let wildcard = run(root, "//file[@name='.env']/@*");
    assert_eq!(
        wildcard,
        run(root, "//file[@name='.env']/attribute::node()")
    );
    let QueryValue::Nodes(nodes) = wildcard else {
        panic!("expected attributes")
    };
    let names = nodes
        .iter()
        .map(|n| match n {
            ResultNode::Attribute { name, .. } => *name,
            _ => panic!("unexpected {n:?}"),
        })
        .collect::<Vec<_>>();
    assert!(!names.contains(&"extension"));
    assert!(names.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(
        run(root, "//file[@name='.env']/@*[last()]"),
        QueryValue::Nodes(vec![attribute(root, ".env", "stem", ".env")])
    );
    assert_eq!(
        run(root, "/directory/@*[last()]"),
        run(root, "/directory/@readonly")
    );
    Ok(())
}

#[test]
fn scalars_and_empty_string_values_do_not_expose_file_contents() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    for (source, expected) in [
        ("count(//file)", QueryValue::Number(7.0)),
        ("boolean(//directory[not(*)])", QueryValue::Boolean(false)),
        ("boolean(//file[@size > 0])", QueryValue::Boolean(true)),
        ("string(.)", QueryValue::String(String::new())),
        (
            "string(//file[@name='main.rs'])",
            QueryValue::String(String::new()),
        ),
        (
            "string(//file[@name='main.rs']/@stem)",
            QueryValue::String("main".into()),
        ),
        ("name(//file)", QueryValue::String("file".into())),
        ("name(//file/@size)", QueryValue::String("size".into())),
        (
            "concat(name(/directory), '/', string(count(//file)))",
            QueryValue::String("directory/7".into()),
        ),
    ] {
        assert_eq!(run(root, source), expected, "{source}");
    }
    Ok(())
}

#[test]
fn one_compilation_two_roots_and_owned_results_after_teardown() -> TestResult {
    let query = CompiledQuery::compile("//file[@size > 0]/@path")?;
    let (result, expected) = {
        let fixture = Reference::new()?;
        (
            query.evaluate(&fixture.root)?,
            attribute(&fixture.root, "src/main.rs", "path", "src/main.rs"),
        )
    };
    let other = tempfile::tempdir()?;
    assert_eq!(query.evaluate(other.path())?, QueryValue::Nodes(vec![]));
    fs::write(other.path().join("fresh"), b"x")?;
    assert_eq!(
        query.evaluate(other.path())?,
        QueryValue::Nodes(vec![attribute(other.path(), "fresh", "path", "fresh")])
    );
    drop(query);
    assert_eq!(result, QueryValue::Nodes(vec![expected]));
    Ok(())
}

#[test]
fn exact_limits_succeed_and_lower_limits_fail_without_truncation() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let query = CompiledQuery::compile("//file | //file/@size | //file")?;
    let limited = |depth, entries| {
        query.evaluate_with_limits(
            root,
            QueryLimits {
                max_depth: Some(depth),
                max_entries: Some(entries),
            },
        )
    };
    let all = query.evaluate(root)?;
    assert_eq!(limited(3, 12)?, all);
    assert!(
        matches!(limited(2, 12), Err(EvaluationError::DepthLimit {max_depth: 2, path}) if path == root.join("vendor/dep"))
    );
    assert!(
        matches!(limited(3, 11), Err(EvaluationError::EntryLimit {max_entries: 11, path}) if path == root.join("vendor/dep"))
    );
    assert_eq!(limited(3, 12)?, all);
    Ok(())
}

#[test]
fn root_counts_once_and_empty_directories_are_valid_at_the_boundary() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let limits = QueryLimits {
        max_depth: Some(0),
        max_entries: Some(1),
    };
    let empty = CompiledQuery::compile("//directory[not(*)]")?;
    assert_eq!(
        empty.evaluate_with_limits(root, limits)?,
        empty.evaluate(root)?
    );
    fs::write(root.join("file"), [])?;
    assert!(matches!(
        empty.evaluate_with_limits(root, limits),
        Err(EvaluationError::DepthLimit { .. })
    ));
    let name = CompiledQuery::compile("/directory/@name")?;
    assert_eq!(
        name.evaluate_with_limits(root, limits)?,
        name.evaluate(root)?
    );
    let zero = QueryLimits {
        max_entries: Some(0),
        ..limits
    };
    assert!(matches!(
        name.evaluate_with_limits(root, zero),
        Err(EvaluationError::EntryLimit { max_entries: 0, .. })
    ));
    Ok(())
}

#[test]
fn unavailable_root_is_an_error_even_for_a_scalar_query() -> TestResult {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("gone");
    let result = CompiledQuery::compile("true()")?.evaluate(&path);
    assert!(matches!(result, Err(EvaluationError::Io(e)) if e.path() == path));
    Ok(())
}

#[cfg(unix)]
#[test]
fn links_are_queryable_leaves_unless_supplied_as_the_root() -> TestResult {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    fs::create_dir(root.join("d"))?;
    fs::write(root.join("d/f"), [0xff])?;
    symlink("..", root.join("d/back"))?;
    symlink("absent", root.join("missing"))?;
    let query = CompiledQuery::compile("//symlink/@path")?;
    let QueryValue::Nodes(links) = query.evaluate(root)? else {
        panic!()
    };
    assert_eq!(links.len(), 2);
    for (node, path) in links.iter().zip(["d/back", "missing"]) {
        assert!(
            matches!(node, ResultNode::Attribute { owner, name: "path", value }
            if owner.kind == NodeKind::Symlink && value == path)
        );
    }
    check_entries(root, "//file", &["d/f"]);
    check_entries(root, "//symlink/*", &[]);
    assert_eq!(
        run(root, "string(//file)"),
        QueryValue::String(String::new())
    );
    // The same link resolves only when the caller names it as the root.
    check_entries(&root.join("d/back"), "//file", &["d/f"]);
    Ok(())
}
