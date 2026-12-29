//! Run the published cookbook commands against disposable trees without a shell.
mod common;

use common::Reference;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const COOKBOOK: &str = include_str!("../skills/xfsq/references/cookbook.md");
const GUIDE: &str = include_str!("../docs/agent-guide.md");

fn collection(root: &Path) -> io::Result<()> {
    for name in ["reports/2025", "reports/2026", "photos", "archive/unfiled"] {
        fs::create_dir_all(root.join(name))?;
    }
    for (name, bytes) in [
        ("reports/2025/annual.pdf", "hello"),
        ("reports/2026/annual.pdf", "welcome"),
        ("photos/beach.JPG", "abc"),
        ("photos/lake.jpg", ""),
    ] {
        fs::write(root.join(name), bytes)?;
    }
    Ok(())
}

// The shell examples have simple option and root tokens and one quoted XPath.
// Never evaluate Markdown as a script or use a command selected by the document.
fn run(cwd: &Path, command: &str) -> Output {
    let args = command.strip_prefix("xfsq ").unwrap();
    let (prefix, quoted) = args.split_once('"').unwrap();
    let expression = quoted.strip_suffix('"').unwrap();
    assert!(!expression.contains('"'));
    Command::new(env!("CARGO_BIN_EXE_xfsq"))
        .current_dir(cwd)
        .args(prefix.split_ascii_whitespace())
        .arg(expression)
        .output()
        .unwrap()
}

// Resolving the working directory on Unix can expand /var to /private/var.
// Windows canonicalization would introduce a verbatim path prefix.
fn working_directory(path: &Path) -> io::Result<PathBuf> {
    if cfg!(windows) {
        std::path::absolute(path)
    } else {
        fs::canonicalize(path)
    }
}

fn expected_record(root: &Path, record: &str) -> String {
    if record == "[]" {
        return String::new();
    }
    if matches!(record, "true" | "false") || record.parse::<u64>().is_ok() {
        return format!("{record}\n");
    }
    let (name, fields) = record.split_once("<TAB>").unwrap_or((record, ""));
    let relative = name.trim_end_matches("<NUL>");
    let mut path = root.to_owned();
    if relative != "." {
        path.extend(relative.split('/'));
    }
    let absolute = path.to_str().unwrap();
    if name.ends_with("<NUL>") {
        return format!("{absolute}\0");
    }
    let escaped = absolute.replace('\\', r"\\");
    if fields.is_empty() {
        format!("{escaped}\n")
    } else {
        format!("{escaped}\t{}\n", fields.replace("<TAB>", "\t"))
    }
}

fn check_table(section: &str, cwd: &Path, root: &Path, count: usize) {
    let rows = section
        .lines()
        .filter(|line| line.starts_with("| ") && line.contains("`xfsq "));
    let mut checked = 0;
    for row in rows {
        let mut cells = row.split(" | ").skip(1);
        let command = cells.next().unwrap().trim_matches('`');
        let expected = cells.next().unwrap();
        let output = run(cwd, command);
        if expected.starts_with('`') {
            let stdout: String = expected
                .split(", ")
                .map(|s| expected_record(root, s.trim_matches('`')))
                .collect();
            assert!(output.status.success(), "{command}: {output:?}");
            assert!(output.stderr.is_empty(), "{command}: {output:?}");
            assert_eq!(output.stdout, stdout.as_bytes(), "{command}");
        } else {
            let code = expected.parse::<i32>().unwrap();
            assert_eq!(output.status.code(), Some(code), "{command}: {output:?}");
            assert!(output.stdout.is_empty(), "{command}: {output:?}");
            let diagnostic = match code {
                1 => "xfsq: validate root",
                2 => "xfsq: --null requires entry paths",
                3 => "xfsq: entry limit",
                _ => panic!("unexpected exit {code}"),
            };
            assert!(
                output.stderr.starts_with(diagnostic.as_bytes()),
                "{command}: {output:?}"
            );
        }
        checked += 1;
    }
    assert_eq!(checked, count);
}

#[test]
fn document_photo_and_inbox_recipes() -> io::Result<()> {
    let temp = tempfile::tempdir()?;
    let cwd = working_directory(temp.path())?;
    let root = cwd.join("collection");
    collection(&root)?;
    let inbox = cwd.join("-inbox");
    fs::create_dir(&inbox)?;
    fs::write(inbox.join("June notes.txt"), [])?;
    fs::write(inbox.join(".keep"), [])?;

    let (general, _) = COOKBOOK.split_once("## Reference project").unwrap();
    let (documents, incoming) = general.split_once("## A dash-prefixed inbox").unwrap();
    check_table(documents, &cwd, &root, 6);
    check_table(incoming, &cwd, &inbox, 2);

    let walkthrough = GUIDE
        .lines()
        .find(|line| line.starts_with("xfsq "))
        .unwrap();
    let output = run(&cwd, walkthrough);
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let expected = ["reports/2025", "reports/2026"].map(|p| expected_record(&root, p));
    assert_eq!(output.stdout, expected.concat().as_bytes());
    Ok(())
}

#[test]
fn project_recipes_and_failures() -> io::Result<()> {
    let fixture = Reference::new()?;
    let data = working_directory(&fixture.root)?;
    let (_, project) = COOKBOOK.split_once("## Reference project").unwrap();
    check_table(project, &data, &data, 16);
    Ok(())
}
