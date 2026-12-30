use super::*;

fn request(id: u32, name: &str, args: Value) -> Value {
    let mut m = frame(
        id,
        "tools/call",
        json!({"name":"fs_query","arguments":args}),
    );
    m["params"]["_meta"]["io.modelcontextprotocol/clientInfo"]["name"] = json!(name);
    m
}

#[test]
fn continuation_must_fit_before_publishing() -> TestResult {
    let dir = tempfile::tempdir()?;
    fs::write(dir.path().join("a"), [])?;
    let mut c = Client::new(
        dir.path(),
        &["page_size=1", "request_bytes=512", "cursors=1"],
    );
    let args = json!({"workspace":"data","xpath":"//*"});
    let name = "x".repeat(213);
    let first = request(1, &name, args.clone());
    assert_eq!(first.to_string().len() + 1, 512);
    c.send(first);
    let reply = c.read();
    let data = &reply["result"]["structuredContent"];
    assert_eq!(data["error"]["code"], "request_limit");
    assert!(data.get("cursor").is_none() && data.get("result").is_none());
    let list = c.rpc("tools/list", json!({}));
    jsonschema::validator_for(&list["result"]["tools"][2]["outputSchema"])?
        .validate(data)
        .unwrap();
    c.send(request(2, &name, json!({"workspace":"data","xpath":"/"})));
    assert_eq!(c.read()["result"]["structuredContent"]["complete"], true);
    // Escaped quote and two-byte character each occupy two bytes on the wire.
    let exact = format!("{}\"é", "x".repeat(198));
    c.send(request(3, &format!("{exact}x"), args.clone()));
    assert_eq!(
        c.read()["result"]["structuredContent"]["error"]["code"],
        "request_limit"
    );
    c.send(request(4, &exact, args));
    let first = c.read();
    let resume = request(
        5,
        &exact,
        json!({"cursor":first["result"]["structuredContent"]["cursor"]}),
    );
    assert_eq!(resume.to_string().len() + 1, 512);
    writeln!(c.child.stdin.as_mut().unwrap(), " {resume}")?;
    assert_eq!(c.read()["error"]["code"], -32600);
    c.send(resume);
    assert_eq!(c.read()["result"]["structuredContent"]["complete"], true);
    assert_eq!(c.query("true()")["result"]["value"], true);
    Ok(())
}

#[test]
fn numeric_limits_use_exact_wire_values() -> TestResult {
    let dir = tempfile::tempdir()?;
    let mut c = Client::new(dir.path(), &[]);
    let mut id = 0;
    for (field, above) in [
        ("max_entries", "50000.000000000001"),
        ("max_depth", "256.00000000000001"),
        ("page_size", "256.00000000000001"),
    ] {
        let args = json!({"workspace":"data","xpath":"true()",field:"VAL"});
        for raw in [
            "0.99999999999999999",
            "1.99999999999999999",
            above,
            "-1e-500",
            "1e500",
            "1e-99999999999999999999",
            "10.00e-1",
            "0.00100e+3",
            "1.00000000000000000001",
        ] {
            id += 1;
            let line = request(id, "test", args.clone())
                .to_string()
                .replace("\"VAL\"", raw);
            writeln!(c.child.stdin.as_mut().unwrap(), "{line}")?;
            let r = c.read();
            assert_eq!(r["id"], id, "{r}");
            let data = &r["result"]["structuredContent"];
            if matches!(raw, "10.00e-1" | "0.00100e+3") {
                assert_eq!(data["result"]["value"], true, "{field} {raw}");
            } else {
                assert_eq!(data["error"]["code"], "input", "{field} {raw}");
            }
        }
    }
    Ok(())
}
