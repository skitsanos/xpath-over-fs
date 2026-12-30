//! Independent stdio client exercising the installed protocol shape.
#![cfg(feature = "mcp")]
#[path = "mcp/bounds.rs"]
mod bounds;
mod common;
#[path = "mcp/contract.rs"]
mod contract;
#[path = "mcp/host.rs"]
mod host;
#[path = "mcp/requests.rs"]
mod requests;

use common::Reference;
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use xpath_over_fs::{CompiledQuery, QueryOptions, structured};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn real(root: &Path) -> PathBuf {
    if cfg!(windows) {
        std::path::absolute(root).unwrap()
    } else {
        fs::canonicalize(root).unwrap()
    }
}

fn launch(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_xfsq-mcp"));
    cmd.args(["--workspace", "data"]).arg(root);
    cmd
}

fn frame(id: u32, method: &str, mut params: Value) -> Value {
    params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28",
        "io.modelcontextprotocol/clientInfo":{"name":"fixture","version":"1"},
        "io.modelcontextprotocol/clientCapabilities":{}});
    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
}

struct Client {
    child: Child,
    reader: BufReader<ChildStdout>,
    id: u32,
    root: PathBuf,
}

impl Client {
    fn new(root: &Path, limits: &[&str]) -> Self {
        let args: Vec<_> = limits.iter().flat_map(|l| ["--limit", l]).collect();
        Self::with_args(root, &args)
    }

    fn with_args(root: &Path, args: &[&str]) -> Self {
        let root = real(root);
        let mut child = launch(&root)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        Self {
            child,
            reader,
            id: 10,
            root,
        }
    }

    fn send(&mut self, frame: Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{frame}").unwrap();
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        assert!(line.ends_with('\n'), "{line}");
        assert!(!line.contains(self.root.to_str().unwrap()), "{line}");
        let msg: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(msg["jsonrpc"], "2.0");
        msg
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        self.send(frame(self.id, method, params));
        let result = self.read();
        assert_eq!(result["id"], self.id, "{result}");
        result
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        let msg = self.rpc("tools/call", json!({"name":name,"arguments":args}));
        let body = &msg["result"];
        assert_eq!(body["resultType"], "complete", "{msg}");
        let data = &body["structuredContent"];
        let text: Value =
            serde_json::from_str(body["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(data, &text);
        assert_eq!(body["isError"], data.get("error").is_some());
        if data.get("error").is_some() {
            assert!(data.get("result").is_none() && data.get("cursor").is_none());
        }
        data.clone()
    }

    fn query(&mut self, source: &str) -> Value {
        self.call("fs_query", json!({"workspace":"data","xpath":source}))
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.child.stdin.take();
        let status = self.child.wait().unwrap();
        if !std::thread::panicking() {
            assert!(status.success(), "{status}");
            use std::io::Read;
            let mut errors = String::new();
            self.child
                .stderr
                .take()
                .unwrap()
                .read_to_string(&mut errors)
                .unwrap();
            assert!(errors.is_empty(), "{errors}");
        }
    }
}

#[test]
fn discovery_and_schema_validated_tools() -> TestResult {
    let fixture = Reference::new()?;
    let mut c = Client::new(&fixture.root, &[]);
    let discovery = c.rpc("server/discover", json!({}));
    assert_eq!(
        discovery["result"]["supportedVersions"],
        json!(["2026-07-28"])
    );
    let listing = c.rpc("tools/list", json!({}));
    let tools = listing["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 3);
    for (tool, (name, args)) in tools.iter().zip([
        ("fs_describe", json!({})),
        ("fs_validate", json!({"xpath":"count(//file)"})),
        (
            "fs_query",
            json!({"xpath":"/ | //file | //file/@size","workspace":"data"}),
        ),
    ]) {
        assert_eq!(tool["name"], name);
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        let input = jsonschema::validator_for(&tool["inputSchema"]).unwrap();
        assert!(input.is_valid(&args));
        let output = jsonschema::validator_for(&tool["outputSchema"]).unwrap();
        let answer = c.call(name, args);
        assert!(answer.get("error").is_none(), "{answer}");
        output.validate(&answer).unwrap();
        output.validate(&c.call(name, json!({"root":"/"}))).unwrap();
    }
    let profile = c.call("fs_describe", json!({}));
    assert_eq!(profile["workspaces"], json!(["data"]));
    assert_eq!(profile["attributes"], json!(xpath_over_fs::ATTRIBUTE_NAMES));
    for axis in profile["axes"].as_array().unwrap() {
        CompiledQuery::compile(&format!("{}::*", axis.as_str().unwrap()))?;
    }
    Ok(())
}

#[test]
fn protocol_errors_are_distinct_and_recoverable() -> TestResult {
    let fixture = Reference::new()?;
    let mut c = Client::new(&fixture.root, &["request_bytes=512"]);
    let mut version = frame(1, "server/discover", json!({}));
    version["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"] = json!("1900-01-01");
    c.send(version);
    assert_eq!(c.read()["error"]["code"], -32022);
    c.send(json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}));
    assert_eq!(c.read()["error"]["code"], -32602);
    for (line, code) in [("{".to_string(), -32700), ("X".repeat(512), -32600)] {
        writeln!(c.child.stdin.as_mut().unwrap(), "{line}")?;
        assert_eq!(c.read()["error"]["code"], code);
    }
    assert_eq!(
        c.rpc("tools/call", json!({"name":"shell"}))["error"]["code"],
        -32602
    );
    assert_eq!(c.rpc("unknown", json!({}))["error"]["code"], -32601);
    for args in [
        json!({"workspace":"missing","xpath":"/"}),
        json!({"workspace":"data","xpath":"/","skip":true}),
        json!({"workspace":"data","xpath":"/","path":"/"}),
        json!({"workspace":"data","xpath":"//file[fs:contains(., 'secret')]"}),
        json!({"workspace":"data","xpath":"//file","page_size":0}),
        json!({"workspace":"data","xpath":"/","cursor":"abc"}),
    ] {
        assert!(c.call("fs_query", args).get("error").is_some());
    }
    let source = "'é' + //unknown";
    let invalid = c.call("fs_validate", json!({"xpath":source}));
    assert_eq!(invalid["error"]["offset"], source.find("unknown").unwrap());
    assert_eq!(c.query("count(//file)")["result"]["value"], 7.0);
    Ok(())
}

#[test]
fn parity_and_continuations_survive_tree_changes() -> TestResult {
    let fixture = Reference::new()?;
    let mut c = Client::new(&fixture.root, &[]);
    for source in [
        "//directory[not(*)]",
        "sum(//file/@size)",
        "//file/@path",
        "/ | //file | //file/@size",
        "false()",
        "-0",
        "0 div 0",
        "1 div 0",
        "''",
    ] {
        let query = CompiledQuery::compile(source)?;
        let report = structured::evaluate(&query, &fixture.root, &QueryOptions::default()).unwrap();
        let response = c.query(source);
        assert_eq!(response["result"], json!(report.result()));
        assert_eq!(response["complete"], true);
        assert!(response.get("cursor").is_none());
    }
    let original = c.query("//file");
    let mut page = c.call(
        "fs_query",
        json!({"workspace":"data","xpath":"//file","page_size":2}),
    );
    let cursor = page["cursor"].clone();
    assert!(cursor.is_string());
    let mut foreign = Client::new(&fixture.root, &[]);
    assert_eq!(
        foreign.call("fs_query", json!({"cursor":cursor}))["error"]["code"],
        "cursor"
    );
    fs::rename(&fixture.root, fixture.root.with_file_name("moved"))?;
    fs::create_dir(&fixture.root)?;
    assert_eq!(c.call("fs_validate", json!({"xpath":"/"}))["valid"], true);
    assert!(c.call("fs_describe", json!({})).get("limits").is_some());
    let mut nodes = vec![];
    loop {
        let items = page["result"]["value"].as_array().unwrap();
        assert!(items.len() <= 2);
        nodes.extend_from_slice(items);
        if page["complete"] == true {
            break;
        }
        page = c.call("fs_query", json!({"cursor":page["cursor"]}));
    }
    assert_eq!(original["result"]["value"], json!(nodes));
    assert_eq!(
        c.call("fs_query", json!({"cursor":cursor}))["error"]["code"],
        "cursor"
    );
    assert_eq!(c.query("/")["error"]["code"], "workspace");
    Ok(())
}
