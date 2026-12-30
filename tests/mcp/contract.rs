use super::*;

#[cfg(unix)]
#[test]
fn escaped_continuations_on_both_sides_of_pipe_limit() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut leaf = dir.path().to_owned();
    for letter in ["a", "b", "c"] {
        leaf.push(format!("{letter}{}", "\t".repeat(170)));
        fs::create_dir(&leaf)?;
    }
    for i in 0..8000 {
        fs::write(leaf.join(format!("f{i:05}.pdf")), [])?;
    }
    let mut c = Client::new(dir.path(), &["page_size=1", "timeout_ms=60000"]);
    for n in [7500, 8000] {
        let answer = c.query(&format!("//file[position()<={n}]/@path"));
        assert_eq!(answer["error"]["code"], "retention_limit");
    }
    assert_eq!(c.query("count(//file)")["result"]["value"], 8000.0);
    Ok(())
}

#[test]
fn integral_arguments_match_advertised_schema_and_host_limits() -> TestResult {
    let dir = tempfile::tempdir()?;
    for file in ["a", "b"] {
        fs::write(dir.path().join(file), [])?;
    }
    let mut c = Client::new(
        dir.path(),
        &[
            "max_entries=3",
            "max_depth=1",
            "page_size=2",
            "query_bytes=12",
        ],
    );
    let list = c.rpc("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let schema = |name| &tools.iter().find(|t| t["name"] == name).unwrap()["inputSchema"];
    let check = jsonschema::validator_for(schema("fs_query")).unwrap();
    let query = json!({"workspace":"data","xpath":"true()"});
    for (field, max) in [("max_entries", 3), ("max_depth", 1), ("page_size", 2)] {
        for raw in [
            "1",
            "1.0",
            "1e0",
            "1.1",
            "-1",
            "0.0",
            &format!("{max}.0"),
            &format!("{}.0", max + 1),
        ] {
            let mut args = query.clone();
            args[field] = serde_json::from_str(raw)?;
            let valid = check.is_valid(&args);
            // Preserve exponent spelling over the wire.
            let request = frame(5, "tools/call", json!({"name":"fs_query","arguments":args}));
            let line = request.to_string().replace(
                &format!("\"{field}\":{}", args[field]),
                &format!("\"{field}\":{raw}"),
            );
            writeln!(c.child.stdin.as_mut().unwrap(), "{line}")?;
            let reply = c.read();
            let data = &reply["result"]["structuredContent"];
            if field == "max_entries" && raw == "0.0" {
                assert!(valid);
                assert_eq!(data["error"]["code"], "entry_limit");
            } else if valid {
                assert_eq!(data["result"]["value"], true, "{line} {reply}");
            } else {
                assert_eq!(data["error"]["code"], "input", "{line} {reply}");
            }
        }
    }
    let mut args = json!({"workspace":"data","xpath":"//file","max_entries":3.0,"max_depth":1.0,"page_size":1.0});
    let first = c.call("fs_query", args.clone());
    assert_eq!(first["complete"], false);
    assert_eq!(
        c.call("fs_query", json!({"cursor":first["cursor"]}))["complete"],
        true
    );
    for (field, code) in [("max_entries", "entry_limit"), ("max_depth", "depth_limit")] {
        args[field] = json!(0.0);
        assert_eq!(c.call("fs_query", args.clone())["error"]["code"], code);
        args.as_object_mut().unwrap().remove(field);
    }
    for name in ["fs_query", "fs_validate"] {
        let input = schema(name);
        assert!(
            input["properties"]["xpath"]["description"]
                .as_str()
                .unwrap()
                .contains("UTF-8")
        );
        let mut args = json!({"xpath":"'éééééé'"});
        if name == "fs_query" {
            args["workspace"] = json!("data");
        }
        assert!(jsonschema::validator_for(input).unwrap().is_valid(&args));
        assert_eq!(c.call(name, args.clone())["error"]["code"], "query_limit");
        args["xpath"] = json!("'ééééé'");
        assert!(c.call(name, args).get("error").is_none());
    }
    Ok(())
}

#[test]
fn compilation_errors_fit_with_largest_id_and_keep_offsets() -> TestResult {
    let dir = tempfile::tempdir()?;
    for limit in [16384, 65536] {
        let mut c = Client::new(dir.path(), &[&format!("response_bytes={limit}")]);
        for name in ["fs_validate", "fs_query"] {
            for (expr, code, offset) in [
                (format!("//{}", "x".repeat(8190)), "unsupported", Some(2)),
                (format!("//{}", "é".repeat(4095)), "unsupported", Some(2)),
                (format!("1 {}", "x".repeat(8190)), "syntax", Some(2)),
                (format!("//{}", "x".repeat(8191)), "query_limit", None),
            ] {
                let mut args = json!({"xpath":expr});
                if name == "fs_query" {
                    args["workspace"] = json!("data");
                }
                let mut request = frame(1, "tools/call", json!({"name":name,"arguments":args}));
                let id = json!("\\".repeat(63));
                assert_eq!(id.to_string().len(), 128);
                request["id"] = id.clone();
                c.send(request);
                let mut line = String::new();
                let bytes = c.reader.read_line(&mut line)?;
                assert!(bytes <= limit && line.ends_with('\n'));
                let body: Value = serde_json::from_str(&line)?;
                assert_eq!(body["id"], id);
                let body = &body["result"];
                assert_eq!(body["isError"], true);
                let data = &body["structuredContent"];
                let text: Value =
                    serde_json::from_str(body["content"][0]["text"].as_str().unwrap())?;
                assert_eq!(data, &text);
                assert!(data.get("cursor").is_none() && data.get("result").is_none());
                assert_eq!(data["error"]["code"], code);
                assert_eq!(data["error"]["offset"], json!(offset));
                if limit == 65536 && code == "unsupported" {
                    assert!(data["error"]["message"].as_str().unwrap().len() > 8190);
                }
            }
        }
        assert_eq!(c.query("true()")["result"]["value"], true);
    }
    Ok(())
}

#[test]
fn malformed_client_info_cannot_consume_an_anonymous_cursor() -> TestResult {
    const INFO: &str = "io.modelcontextprotocol/clientInfo";
    let dir = tempfile::tempdir()?;
    for name in ["a", "b"] {
        fs::write(dir.path().join(name), [])?;
    }
    let mut c = Client::new(dir.path(), &["page_size=1"]);
    let anonymous = |args| {
        let mut req = frame(1, "tools/call", json!({"name":"fs_query","arguments":args}));
        req["params"]["_meta"].as_object_mut().unwrap().remove(INFO);
        req
    };
    let fresh = anonymous(json!({"workspace":"data","xpath":"//file"}));
    c.send(fresh.clone());
    let first = c.read();
    let token = &first["result"]["structuredContent"]["cursor"];
    assert!(token.is_string());
    let resume = anonymous(json!({"cursor":token}));
    for invalid in [
        Value::Null,
        json!("bad"),
        json!(1),
        json!([]),
        json!(["a", null, "1", null, null, null]),
        json!({}),
        json!({"name":"missing-version"}),
        json!({"version":"1"}),
        json!({"name":"client","version":1}),
    ] {
        for mut call in [fresh.clone(), resume.clone()] {
            call["params"]["_meta"][INFO] = invalid.clone();
            c.send(call);
            let error = c.read();
            assert_eq!(error["error"]["code"], -32602, "{invalid} {error}");
            assert!(error.get("result").is_none());
        }
    }
    assert_eq!(
        c.call("fs_query", json!({"cursor":token}))["error"]["code"],
        "cursor"
    );
    c.send(resume);
    assert_eq!(c.read()["result"]["structuredContent"]["complete"], true);
    assert_eq!(c.query("true()")["result"]["value"], true);
    Ok(())
}
