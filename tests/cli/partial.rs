//! Exclusions and results that omit unreadable entries.
use super::*;

#[test]
fn exclude_repeats_and_prunes_before_the_entry_budget() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let src = root.join("src");
    let expected = format!(
        "{}\n{}\n",
        ordinary_path(&src.join("lib.rs")),
        ordinary_path(&src.join("main.rs"))
    );
    // The root, two top-level files, src and its two files.
    for args in [
        &["--exclude", "tests", "--exclude=vendor", "--max-entries=6"][..],
        &["--strict", "--exclude=vendor", "--exclude", "tests"],
    ] {
        let output = query(root, "//file[@extension='rs']", args);
        assert_eq!(success(output), expected.as_bytes(), "{args:?}");
    }
    Ok(())
}

#[test]
fn exclude_rejects_values_that_could_never_match() -> TestResult {
    let fixture = Reference::new()?;
    for args in [
        &["--exclude="][..],
        &["--exclude", ""],
        &["--exclude", "src/main.rs"],
        &["--exclude=target/"],
        &["--exclude=."],
        &["--exclude=.."],
    ] {
        failure(
            query(&fixture.root, "//file", args),
            2,
            "--exclude requires one entry name",
        );
    }
    failure(
        xfsq().arg("--exclude").output()?,
        2,
        "--exclude requires one entry name",
    );
    failure(xfsq().args(["--strict=1", "/"]).output()?, 2, "--strict");
    Ok(())
}

#[cfg(unix)]
#[test]
fn unreadable_directories_are_reported_after_the_remaining_results() -> TestResult {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let denied = [root.join("src"), root.join("vendor/dep")];
    let set_mode = |mode| {
        denied
            .iter()
            .try_for_each(|path| fs::set_permissions(path, fs::Permissions::from_mode(mode)))
    };
    set_mode(0o000)?;
    let privileged = fs::read_dir(&denied[0]).is_ok();
    let lines = query(root, "//file[@extension='rs']", &[]);
    let null = query(root, "//file[@extension='rs']", &["-0"]);
    let count = query(root, "count(//file)", &[]);
    let empty = query(root, "//file[@name='main.rs']", &[]);
    let zero = query(root, "count(//file[@name='main.rs'])", &[]);
    let absent = query(root, "boolean(//file[@name='main.rs'])", &[]);
    let strict = query(root, "//file[@extension='rs']", &["--strict"]);
    let excluded = query(root, "count(//file)", &["--exclude=src", "--exclude=dep"]);
    let clean_zero = query(
        root,
        "count(//file[@name='main.rs'])",
        &["--exclude=src", "--exclude=dep"],
    );
    set_mode(0o700)?;
    if privileged {
        eprintln!("Privileged runner bypassed mode 000");
        return Ok(());
    }

    let found = ordinary_path(&root.join("tests/foo.rs"));
    let reports: String = denied
        .iter()
        .map(|path| {
            format!("xfsq: skipped: read directory {path:?}: Permission denied (os error 13)\n")
        })
        .collect();
    for (output, stdout) in [
        (lines, format!("{found}\n")),
        (null, format!("{found}\0")),
        (count, "3\n".to_owned()),
        (empty, String::new()),
        (zero, "0\n".to_owned()),
        (absent, "false\n".to_owned()),
    ] {
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert_eq!(output.stdout, stdout.as_bytes());
        assert_eq!(String::from_utf8(output.stderr)?, reports);
    }
    failure(strict, 1, "read directory");
    assert_eq!(success(excluded), b"3\n");
    assert_eq!(success(clean_zero), b"0\n");
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn native_exclusions_work_in_either_form_and_keep_json_framing() -> TestResult {
    use std::ffi::OsString;
    #[cfg(unix)]
    let native = {
        use std::os::unix::ffi::OsStringExt;
        OsString::from_vec(vec![0xff])
    };
    #[cfg(windows)]
    let native = {
        use std::os::windows::ffi::OsStringExt;
        OsString::from_wide(&[0xd800])
    };
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::write(root.join("visible"), [])?;
    #[cfg(all(unix, not(target_vendor = "apple")))]
    fs::write(root.join(&native), [])?;
    let mut inline = OsString::from("--exclude=");
    inline.push(&native);
    let json = OsString::from("--json");
    let separate = OsString::from("--exclude");
    for flags in [
        vec![&separate, &native, &json],
        vec![&inline, &json],
        vec![&json, &inline],
    ] {
        let run = |expr: &std::ffi::OsStr| {
            xfsq()
                .args(&flags)
                .arg("--max-entries=2")
                .arg(root)
                .arg(expr)
                .output()
        };
        let data: serde_json::Value =
            serde_json::from_slice(&success(run("count(//file)".as_ref())?))?;
        assert_eq!(data["result"]["value"], 1.0);
        let output = run(&native)?;
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let error: serde_json::Value = serde_json::from_slice(&output.stderr)?;
        assert_eq!(error["error"]["code"], "usage");
    }
    assert_eq!(
        success(
            xfsq()
                .arg(&inline)
                .arg(root)
                .arg("count(//file)")
                .output()?
        ),
        b"1\n"
    );
    inline.push("/child");
    let bad = xfsq().arg(inline).args(["--json", "true()"]).output()?;
    assert_eq!(bad.status.code(), Some(2));
    assert!(bad.stdout.is_empty());
    let error: serde_json::Value = serde_json::from_slice(&bad.stderr)?;
    assert_eq!(error["error"]["code"], "usage");
    Ok(())
}
