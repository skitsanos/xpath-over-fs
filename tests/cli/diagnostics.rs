use super::*;

#[test]
fn syntax_errors_escape_controls_and_keep_original_offsets() -> TestResult {
    let fixture = Reference::new()?;
    let missing = fixture.root.join("missing");
    let prefix = "'é' + ";
    for control in ['\x1b', '\x07', '\u{85}', '\u{2028}', '\u{2029}'] {
        let source = format!("{prefix}{control}");
        let error = CompiledQuery::compile(&source).unwrap_err();
        assert_eq!(error.offset(), Some(prefix.len()));
        assert!(error.message().contains(control));
        let escaped = error
            .to_string()
            .replace(control, &control.escape_unicode().to_string());
        for root in [&fixture.root, &missing] {
            let output = query(root, &source, &[]);
            assert_eq!(
                output.stderr,
                format!("xpath-over-fs: invalid XPath: {escaped}\n").as_bytes()
            );
            failure(output, 2, &escaped);
        }
    }
    Ok(())
}

#[test]
fn printable_paths_and_existing_escapes_remain_readable() -> TestResult {
    let temp = tempfile::tempdir()?;
    let missing = temp.path().join("é 'report'");
    let error = CompiledQuery::compile("/")?.evaluate(&missing).unwrap_err();
    failure(query(&missing, "/", &[]), 1, &error.to_string());
    #[cfg(unix)]
    {
        let missing = temp.path().join("é\\a\n\t\"file");
        let error = CompiledQuery::compile("/")?.evaluate(&missing).unwrap_err();
        failure(query(&missing, "/", &[]), 1, &error.to_string());
    }
    Ok(())
}

#[test]
fn parser_budget_is_independent_of_discovery_limits() -> TestResult {
    let fixture = Reference::new()?;
    let nested = |n| format!("{}1{}", "(".repeat(n), ")".repeat(n));
    assert_eq!(
        success(query(&fixture.root, &nested(31), &["--max-depth=0"])),
        b"1\n"
    );
    failure(
        query(
            &fixture.root.join("missing"),
            &nested(32),
            &["--max-depth=999"],
        ),
        2,
        "limit 256",
    );
    Ok(())
}
