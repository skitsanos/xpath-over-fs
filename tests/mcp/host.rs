//! Startup options, their errors and what they change for callers.
use super::*;

#[test]
fn host_raises_ceilings_and_excludes_names() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    for name in [
        "docs/a.txt",
        "node_modules/b.txt",
        "docs/node_modules/c.txt",
    ] {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, [])?;
    }
    let args = ["max_entries=200000", "timeout_ms=30000", "queue=1"].map(|l| ["--limit", l]);
    let mut args = args.concat();
    args.extend(["--exclude", "node_modules", "--exclude", "private"]);
    let mut c = Client::with_args(root, &args);
    let profile = c.call("fs_describe", json!({}));
    assert_eq!(profile["limits"]["max_entries"], 200_000);
    assert_eq!(profile["limits"]["timeout_ms"], 30_000);
    assert_eq!(
        profile["excluded_names"],
        json!(["node_modules", "private"])
    );
    let mut call = |limit: usize| {
        let args = json!({"workspace":"data","xpath":"count(//*)","max_entries":limit});
        c.call("fs_query", args)
    };
    // The root, docs and a.txt. Excluded entries cost nothing.
    assert_eq!(call(3)["result"]["value"], 3.0);
    assert_eq!(call(2)["error"]["code"], "entry_limit");
    assert_eq!(call(200_000)["result"]["value"], 3.0);
    assert_eq!(call(200_001)["error"]["code"], "input");
    let listing = c.rpc("tools/list", json!({}));
    let query = &listing["result"]["tools"][2];
    assert_eq!(
        query["inputSchema"]["properties"]["max_entries"]["maximum"],
        200_000
    );
    assert!(
        query["description"]
            .as_str()
            .unwrap()
            .contains("excluded_names")
    );

    let mut plain = Client::new(root, &[]);
    let profile = plain.call("fs_describe", json!({}));
    assert_eq!(profile["limits"]["max_entries"], 50_000);
    assert_eq!(profile["excluded_names"], json!([]));
    assert_eq!(plain.query("count(//file)")["result"]["value"], 3.0);
    Ok(())
}

#[test]
#[cfg(unix)]
fn excluding_an_unreadable_folder_keeps_the_rest_usable() -> TestResult {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir()?;
    let denied = temp.path().join("private");
    fs::create_dir(&denied)?;
    fs::write(temp.path().join("a.txt"), [])?;
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000))?;
    let mut c = Client::with_args(temp.path(), &["--exclude", "private"]);
    let answer = c.query("count(//file)");
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700))?;
    assert_eq!(answer["result"]["value"], 1.0, "{answer}");
    Ok(())
}

#[test]
fn startup_errors_name_the_problem_without_host_paths() -> TestResult {
    let temp = tempfile::tempdir()?;
    let base = real(temp.path());
    fs::write(base.join("file"), [])?;
    let dir = base.to_str().unwrap();
    let missing = base.join("unplugged");
    let missing = missing.to_str().unwrap();
    let file = base.join("file");
    let file = file.to_str().unwrap();
    let parent = base.join("..");
    let parent = parent.to_str().unwrap();
    let long = "x".repeat(65);
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_xfsq-mcp"))
            .args(args)
            .stdin(Stdio::null())
            .output()
    };
    let cases: &[(&[&str], &str)] = &[
        (&[], "no workspace"),
        (
            &["--workspace", "ok", dir, "--workspace", "usb", missing],
            "workspace \"usb\": folder not found",
        ),
        (&["--workspace", "w", file], "workspace \"w\": not a folder"),
        (
            &["--workspace", "w", "docs"],
            "workspace \"w\": use an absolute path",
        ),
        (
            &["--workspace", "w", parent],
            "workspace \"w\": remove \"..\"",
        ),
        (
            &["--workspace", "w"],
            "--workspace needs an ID and a folder",
        ),
        (
            &["--workspace", "my docs", dir],
            "workspace 1: use 1 to 64 ASCII",
        ),
        (
            &["--workspace", &long, dir],
            "workspace 1: use 1 to 64 ASCII",
        ),
        (
            &["--workspace", "w", dir, "--workspace", "w", dir],
            "workspace \"w\": ID used twice",
        ),
        (&["--limit", "nope=3"], "unknown limit \"nope\""),
        (&["--limit", "cursors"], "--limit needs NAME=NUMBER"),
        (&["--limit", "cursors=many"], "--limit needs NAME=NUMBER"),
        (&["--limit", "cursors=17"], "cursors must be from 1 to 16"),
        (
            &["--limit", "max_entries=0"],
            "max_entries must be from 1 to",
        ),
        (&["--exclude", "a/b"], "--exclude needs one entry name"),
        (&["--exclude"], "--exclude needs one entry name"),
        (&["--verbose"], "unknown option \"--verbose\""),
        (&[dir], "expected an option"),
    ];
    for (args, expected) in cases {
        let out = run(args)?;
        let stderr = String::from_utf8(out.stderr)?;
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty());
        assert!(stderr.contains(expected), "{args:?} gave {stderr}");
        assert!(!stderr.contains(dir), "{stderr}");
        assert_eq!(stderr.lines().count(), 2, "{stderr}");
    }
    for (flag, expected) in [
        ("--help", "--workspace ID FOLDER"),
        ("-h", "max_entries"),
        ("--version", concat!("xfsq-mcp ", env!("CARGO_PKG_VERSION"))),
        ("-V", concat!("xfsq-mcp ", env!("CARGO_PKG_VERSION"))),
    ] {
        let out = run(&[flag])?;
        assert!(out.status.success() && out.stderr.is_empty(), "{flag}");
        assert!(String::from_utf8(out.stdout)?.contains(expected), "{flag}");
    }
    Ok(())
}

#[test]
fn malformed_startup_options_redact_values_and_unsafe_names() -> TestResult {
    let cases: &[(&[&str], &str)] = &[
        (&["--workspace=/example/private"], "--workspace ID FOLDER"),
        (&[r"--exclude=C:\example\private"], "--exclude NAME"),
        (&["--limit=/example/private"], "--limit NAME=NUMBER"),
        (
            &["--verbose=/example/private"],
            "unknown option \"--verbose\"",
        ),
        (&["--limit", "/example/private=1"], "--limit needs"),
        (&["--limit", r"C:\example\private=1"], "--limit needs"),
        (&["--limit", "private\nkey=1"], "--limit needs"),
        (&["--private\u{1b}"], "invalid option"),
        (&[r"--\\server\private"], "invalid option"),
    ];
    for (args, hint) in cases {
        let out = Command::new(env!("CARGO_BIN_EXE_xfsq-mcp"))
            .args(*args)
            .stdin(Stdio::null())
            .output()?;
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let err = String::from_utf8(out.stderr)?;
        assert!(err.contains(hint), "{err}");
        assert!(!err.contains("private") && !err.contains("example") && !err.contains('\u{1b}'));
        assert_eq!(err.lines().count(), 2);
    }
    Ok(())
}

#[test]
fn discovery_budget_includes_escaping_and_longest_id() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let root = real(tmp.path());
    let mut args = Vec::<String>::new();
    for i in 0..15 {
        args.extend([
            "--workspace".into(),
            format!("{i:064}"),
            root.to_str().unwrap().into(),
        ]);
    }
    let hidden: Vec<_> = (0..4)
        .map(|i| format!("{i}{}", "\u{1}".repeat(249)))
        .collect();
    for name in &hidden {
        args.extend(["--exclude".into(), name.clone()]);
    }
    let cap = ["--limit", "response_bytes=16384"];
    for first in [true, false] {
        let mut cmd = launch(&root);
        if first {
            cmd.args(cap);
        }
        cmd.args(&args);
        if !first {
            cmd.args(cap);
        }
        let out = cmd.stdin(Stdio::null()).output()?;
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let err = String::from_utf8(out.stderr)?;
        assert!(err.contains("response_bytes") && !err.contains(root.to_str().unwrap()));
    }

    let check = |args: &[&str], excluded: Value, limit| {
        let mut c = Client::with_args(&root, args);
        for (i, method) in ["server/discover", "tools/list", "tools/call"]
            .iter()
            .enumerate()
        {
            let mut request = frame(
                0,
                method,
                if i == 2 {
                    json!({"name":"fs_describe"})
                } else {
                    json!({})
                },
            );
            request["id"] = json!(format!("{i:0126}"));
            c.send(request.clone());
            let response = c.read();
            assert_eq!(response["id"], request["id"]);
            assert!(response.to_string().len() < limit);
            let result = &response["result"];
            assert!(result.is_object(), "{response}");
            if i == 2 {
                let profile = &result["structuredContent"];
                assert_eq!(profile["excluded_names"], excluded);
                assert_eq!(
                    serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap())
                        .unwrap(),
                    *profile
                );
            }
        }
    };
    check(
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
        json!(hidden),
        65536,
    );
    check(
        &["--limit", "response_bytes=16384", "--exclude", "résumés"],
        json!(["résumés"]),
        16384,
    );
    Ok(())
}
