use super::*;

// A nested, context-dependent workload outside the sibling existence plan.
const SLOW: &str = "//file[following-sibling::file[following-sibling::file[@name='no-match']]]";

#[test]
fn result_cap_precedes_conversion_and_advances_queue() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let mut c = Client::new(root, &["max_results=2", "page_size=1"]);
    assert_eq!(c.query("//other")["result"]["value"], json!([]));
    assert_eq!(c.query("count(//file)")["result"]["value"], 7.0);
    let first = c.query("/directory/file/@name");
    assert_eq!(first["complete"], false);
    let last = c.call("fs_query", json!({"cursor":first["cursor"]}));
    assert_eq!(last["complete"], true);
    let call = |id, xpath| {
        frame(
            id,
            "tools/call",
            json!({
                "name":"fs_query","arguments":{"workspace":"data","xpath":xpath}
            }),
        )
    };
    c.send(call(1, "//file/@name"));
    c.send(call(2, "true()"));
    let refused = c.read();
    assert_eq!(refused["id"], 1);
    let data = &refused["result"]["structuredContent"];
    assert_eq!(data["error"]["code"], "result_limit");
    assert!(data.get("cursor").is_none() && data.get("result").is_none());
    let next = c.read();
    assert_eq!(next["id"], 2);
    assert_eq!(next["result"]["structuredContent"]["result"]["value"], true);
    let args = json!({"workspace":"data","xpath":"//file","max_entries":11});
    assert_eq!(c.call("fs_query", args)["error"]["code"], "entry_limit");
    Ok(())
}

#[test]
fn refused_projection_avoids_a_second_json_tree() -> TestResult {
    let temp = tempfile::tempdir()?;
    for i in 0..512 {
        fs::write(temp.path().join(format!("f{i}.txt")), [])?;
    }
    let mut c = Client::with_args(temp.path(), &["--metrics", "--limit", "max_results=1"]);
    for source in ["//file", "//file/@name"] {
        assert_eq!(c.query(source)["error"]["code"], "result_limit");
    }
    // Close first so a missing metric fails the test instead of blocking it.
    c.child.stdin.take();
    c.child.wait()?;
    let mut metrics = BufReader::new(c.child.stderr.as_mut().unwrap());
    for _ in 0..2 {
        let mut line = String::new();
        metrics.read_line(&mut line)?;
        let stats: Value = serde_json::from_str(&line)?;
        let peak = stats["evaluation_peak_heap"].as_u64().unwrap();
        // Allow a small, fixed diagnostic, independent of the number of nodes.
        assert!(stats["worker_peak_heap"].as_u64().unwrap() <= peak + 4096);
    }
    Ok(())
}

#[test]
fn filtered_sibling_counts_fit_a_small_worker() -> TestResult {
    let temp = tempfile::tempdir()?;
    for i in 0..1024 {
        fs::write(temp.path().join(format!("f{i}.pdf")), [])?;
    }
    let mut c = Client::new(temp.path(), &["worker_bytes=8388608"]);
    for axis in ["preceding", "following"] {
        for suffix in ["", "[1]"] {
            let expr = format!("count(//file[@extension='pdf']/{axis}-sibling::file{suffix})");
            let reversed = expr.replace("@extension='pdf'", "'pdf'=@extension");
            let target = format!("count(//file/{axis}-sibling::file[@extension='pdf']{suffix})");
            for path in [expr, reversed, target] {
                let answer = c.query(&path);
                assert_eq!(answer["result"]["value"], 1023.0, "{path}: {answer}");
            }
        }
    }
    Ok(())
}

#[test]
fn discovery_and_retention_limits() -> TestResult {
    let fixture = Reference::new()?;
    let root = &fixture.root;
    let mut c = Client::new(
        root,
        &[
            "max_depth=3",
            "max_entries=12",
            "query_bytes=12",
            "max_results=7",
            "cursors=1",
        ],
    );
    assert_eq!(
        c.query("//file")["result"]["value"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    assert_eq!(c.query("//*")["error"]["code"], "result_limit");
    for (field, val, code) in [
        ("max_entries", 11, "entry_limit"),
        ("max_entries", 13, "input"),
        ("max_depth", 2, "depth_limit"),
        ("max_depth", 4, "input"),
        ("page_size", 257, "input"),
    ] {
        let mut args = json!({"workspace":"data","xpath":"//file"});
        args[field] = json!(val);
        assert_eq!(c.call("fs_query", args)["error"]["code"], code);
    }
    assert_eq!(c.query("'ééééé'")["result"]["value"], "ééééé");
    assert_eq!(c.query("'éééééx'")["error"]["code"], "query_limit");
    let args = json!({"workspace":"data","xpath":"//file","page_size":1});
    let token = c.call("fs_query", args.clone())["cursor"].clone();
    assert!(token.is_string());
    assert_eq!(
        c.call("fs_query", args.clone())["error"]["code"],
        "retention_limit"
    );
    assert_eq!(
        c.call("fs_query", json!({"cursor":format!("x{token}")}))["error"]["code"],
        "cursor"
    );
    assert_eq!(
        c.call("fs_query", json!({"cursor":token}))["complete"],
        false
    );
    let mut tiny = Client::new(root, &["retained_bytes=1"]);
    assert_eq!(
        tiny.call("fs_query", args.clone())["error"]["code"],
        "retention_limit"
    );
    assert_eq!(tiny.query("true()")["result"]["value"], true);
    assert_eq!(tiny.query("//file")["complete"], true);
    let mut short = Client::new(root, &["ttl_ms=1"]);
    let expiring = short.call("fs_query", args)["cursor"].clone();
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(
        short.call("fs_query", json!({"cursor":expiring}))["error"]["code"],
        "cursor"
    );
    Ok(())
}

#[test]
fn bounded_frames_and_oversized_results() -> TestResult {
    let fixture = Reference::new()?;
    let mut c = Client::new(&fixture.root, &["response_bytes=16384"]);
    let listing = c.rpc("tools/list", json!({}));
    assert!(listing["result"]["tools"].is_array(), "{listing}");
    let large = format!("'{}'", "a".repeat(8190));
    assert_eq!(c.query(&large)["error"]["code"], "response_limit");
    assert_eq!(c.query(&"(".repeat(8192))["error"]["code"], "syntax");
    assert_eq!(c.query("true()")["result"]["value"], true);
    Ok(())
}

#[test]
fn cancellation_timeout_and_memory_pressure_leave_the_server_usable() -> TestResult {
    let temp = tempfile::tempdir()?;
    for n in 0..1024 {
        fs::write(temp.path().join(format!("{n:04}.txt")), [])?;
    }
    let source = SLOW;
    let args = json!({"name":"fs_query","arguments":{"workspace":"data","xpath":source}});
    let mut c = Client::new(temp.path(), &["queue=0"]);
    c.send(frame(1, "tools/call", args.clone()));
    c.send(frame(2, "tools/call", args));
    c.send(json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}));
    let busy = c.read();
    assert_eq!(busy["id"], 2);
    assert_eq!(busy["result"]["structuredContent"]["error"]["code"], "busy");
    assert_eq!(c.query("count(//file)")["result"]["value"], 1024.0);
    let mut timed = Client::new(temp.path(), &["timeout_ms=1"]);
    assert_eq!(timed.query(source)["error"]["code"], "timeout");
    assert_eq!(
        timed.call("fs_validate", json!({"xpath":"/"}))["valid"],
        true
    );
    let mut small = Client::new(temp.path(), &["worker_bytes=1048576"]);
    assert_eq!(small.query("//file/@*")["error"]["code"], "worker");
    assert_eq!(small.query("true()")["result"]["value"], true);
    Ok(())
}

#[test]
fn simultaneous_queries_wait_their_turn() -> TestResult {
    let temp = tempfile::tempdir()?;
    for n in 0..1024 {
        fs::write(temp.path().join(format!("{n:04}.txt")), [])?;
    }
    let query = |id, source: &str| {
        let args = json!({"workspace":"data","xpath":source});
        frame(
            id,
            "tools/call",
            json!({"name":"fs_query","arguments":args}),
        )
    };
    let cancel = |id: u32| json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":id}});
    let mut c = Client::new(temp.path(), &["queue=3"]);
    // Hold the worker until the cancellation, even on a fast release build.
    c.send(query(1, SLOW));
    c.send(query(2, "count(//file)"));
    c.send(query(3, "'cancelled while waiting'"));
    c.send(query(4, "count(//directory)"));
    c.send(query(5, "'one too many'"));
    let refused = c.read();
    assert_eq!(refused["id"], 5);
    assert_eq!(
        refused["result"]["structuredContent"]["error"]["code"],
        "busy"
    );
    c.send(cancel(3));
    c.send(cancel(1));
    // The survivors run in arrival order. Cancelled requests get no reply.
    for (id, value) in [(2, 1024.0), (4, 1.0)] {
        let reply = c.read();
        assert_eq!(reply["id"], id, "{reply}");
        assert_eq!(
            reply["result"]["structuredContent"]["result"]["value"],
            value
        );
    }
    // A timeout must release the next query with its own full deadline.
    let mut timed = Client::new(temp.path(), &["timeout_ms=1"]);
    timed.send(query(1, SLOW));
    timed.send(query(2, SLOW));
    for id in [1, 2] {
        let reply = timed.read();
        assert_eq!(reply["id"], id);
        assert_eq!(
            reply["result"]["structuredContent"]["error"]["code"],
            "timeout"
        );
    }
    Ok(())
}

#[test]
#[cfg(unix)]
fn deny_redirected_components_and_compare_cli_access() -> TestResult {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = tempfile::tempdir()?;
    let base = real(temp.path());
    let root = base.join("direct");
    fs::create_dir_all(root.join("private"))?;
    let redirect = base.join("link");
    symlink(&root, &redirect)?;
    for path in [&redirect, &redirect.join("private")] {
        let out = launch(path).output()?;
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(!stderr.contains(base.to_str().unwrap()));
        assert!(stderr.contains("workspace \"data\": the path goes through a link"));
        assert!(
            Command::new(env!("CARGO_BIN_EXE_xfsq"))
                .arg(path)
                .arg("/")
                .output()?
                .status
                .success()
        );
    }
    symlink(&base, root.join("back"))?;
    let mut c = Client::new(&root, &[]);
    assert_eq!(c.query("count(//symlink)")["result"]["value"], 1.0);
    let denied = root.join("private");
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000))?;
    let bypass = fs::read_dir(&denied).is_ok();
    let cli = |opts: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_xfsq"))
            .args(opts)
            .arg(&root)
            .arg("count(//file)")
            .output()
    };
    let skip = cli(&["--json"])?;
    let strict = cli(&["--json", "--strict"])?;
    let response = c.query("count(//file)");
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700))?;
    if bypass {
        eprintln!("Privileged runner bypassed mode 000");
        return Ok(());
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&skip.stdout)?["status"],
        "partial"
    );
    assert_eq!(
        response["error"],
        serde_json::from_slice::<Value>(&strict.stderr)?["error"]
    );
    assert_eq!(response["error"]["path"], "private");
    Ok(())
}

#[cfg(windows)]
#[test]
fn junction_root_and_ancestor_are_refused() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("direct");
    let link = temp.path().join("junction");
    fs::create_dir_all(root.join("child"))?;
    assert!(
        Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&root)
            .output()?
            .status
            .success()
    );
    for path in [&link, &link.join("child")] {
        let out = launch(path).output()?;
        assert_eq!(out.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&out.stderr).contains("the path goes through a link"));
        assert!(
            Command::new(env!("CARGO_BIN_EXE_xfsq"))
                .arg(path)
                .arg("/")
                .output()?
                .status
                .success()
        );
    }
    let mut c = Client::new(temp.path(), &[]);
    // Rust can classify a junction as either kind. In both cases the
    // directory below its target must appear only through the direct path.
    let leaves = c.query("//symlink | //other");
    let nodes = leaves["result"]["value"].as_array().unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["path"], "junction");
    let children = c.query("//directory[@name='child']");
    let nodes = children["result"]["value"].as_array().unwrap();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0]["path"], "direct/child");
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_denial_matches_strict_cli() -> TestResult {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let denied = root.join("private");
    fs::create_dir(&denied)?;
    let mut c = Client::new(root, &[]);
    let acl = |args: [&str; 2]| Command::new("icacls").arg(&denied).args(args).output();
    assert!(acl(["/deny", "*S-1-1-0:(RD)"])?.status.success());
    if fs::read_dir(&denied).is_ok() {
        assert!(acl(["/remove:d", "*S-1-1-0"])?.status.success());
        eprintln!("Privileged runner bypassed the denied directory");
        return Ok(());
    }
    let cli = |opts: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_xfsq"))
            .args(opts)
            .arg(root)
            .arg("count(//file)")
            .output()
    };
    let partial = cli(&["--json"])?;
    let fatal = cli(&["--strict", "--json"])?;
    let answer = c.query("count(//file)");
    assert!(acl(["/remove:d", "*S-1-1-0"])?.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&partial.stdout)?["status"],
        "partial"
    );
    assert_eq!(
        answer["error"],
        serde_json::from_slice::<Value>(&fatal.stderr)?["error"]
    );
    assert_eq!(answer["error"]["path"], "private");
    Ok(())
}
