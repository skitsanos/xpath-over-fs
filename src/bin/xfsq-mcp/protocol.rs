//! Modern, per-request MCP over line-delimited JSON-RPC.
use crate::{Fault, fault, policy::Policy, tools, tools::Action};
use rmcp::model::{
    CallToolResult, DiscoverResult, Implementation, ProtocolVersion, RequestMetaObject,
    ServerCapabilities,
};
use serde_json::{Value, json};
use std::io::{self, BufRead, Write};

const MAX_ID_BYTES: usize = 128;

/// Smallest compact continuation for this binding, including the final LF.
/// Capabilities can be empty, but the client identity must round-trip.
pub fn continuation_bytes(client: &str) -> usize {
    let mut meta = json!({
        "io.modelcontextprotocol/protocolVersion":"2026-07-28",
        "io.modelcontextprotocol/clientCapabilities":{}
    });
    if client != "null" {
        meta["io.modelcontextprotocol/clientInfo"] =
            serde_json::from_str(client).expect("serialized client identity");
    }
    let request = json!({"jsonrpc":"2.0","id":0,"method":"tools/call",
        "params":{"name":"fs_query","_meta":meta,"arguments":{"cursor":"0".repeat(32)}}});
    request.to_string().len() + 1
}

pub enum Request<'a> {
    Ignore,
    Cancel(&'a Value),
    Reply(Value),
    Call {
        id: Value,
        client: String,
        action: Action<'a>,
    },
}

fn rpc_error(id: &Value, code: i32, message: &str) -> Value {
    let mut error = json!({"jsonrpc":"2.0","error":{"code":code,"message":message}});
    if !id.is_null() {
        error["id"] = id.clone()
    }
    error
}

fn result(id: &Value, mut body: Value) -> Value {
    body["resultType"] = json!("complete");
    json!({"jsonrpc":"2.0","id":id,"result":body})
}

pub fn tool_result(id: &Value, answer: Result<Value, Fault>) -> Value {
    let reply = match answer {
        Ok(data) => CallToolResult::structured(data),
        Err(error) => CallToolResult::structured_error(json!({"version":1,"error":error})),
    };
    result(id, json!(reply))
}

fn discover() -> Value {
    let info = Implementation::new("xfsq-mcp", env!("CARGO_PKG_VERSION"));
    let mut capabilities = ServerCapabilities::default();
    capabilities.tools = Some(Default::default());
    json!(
        DiscoverResult::new(vec![ProtocolVersion::V_2026_07_28], capabilities)
            .with_server_info(info)
    )
}

/// Size the actual replies, including the escaped copy in tool results and LF.
/// Any accepted ID occupies at most as many bytes as this quoted string.
pub fn check_discovery(policy: &Policy) -> Result<(), String> {
    let id = Value::String("x".repeat(MAX_ID_BYTES - 2));
    let replies = [
        result(&id, discover()),
        result(&id, tools::list(policy)),
        tool_result(&id, Ok(tools::describe(policy))),
    ];
    for reply in replies {
        let required = reply.to_string().len() + 1;
        if required > policy.limits.response_bytes {
            return Err(format!(
                "discovery needs response_bytes of at least {required}, raise the limit or reduce workspace IDs and exclusions"
            ));
        }
    }
    Ok(())
}

pub fn dispatch<'a>(request: &'a Value, policy: &Policy) -> Request<'a> {
    use Request::*;
    let invalid = || Reply(rpc_error(&Value::Null, -32600, "Invalid request"));
    let Some(method) = request["method"].as_str() else {
        return invalid();
    };
    if request["jsonrpc"] != "2.0"
        || request.get("result").is_some()
        || request.get("error").is_some()
    {
        return invalid();
    }
    let params = &request["params"];
    let Some(id) = request.get("id") else {
        return if method == "notifications/cancelled" {
            Cancel(&params["requestId"])
        } else {
            Ignore
        };
    };
    if !(id.is_i64() || id.is_string()) || id.to_string().len() > MAX_ID_BYTES {
        return invalid();
    }
    let bad_params = || Reply(rpc_error(id, -32602, "Invalid params"));
    let Ok(meta) = serde_json::from_value::<RequestMetaObject>(params["_meta"].clone()) else {
        return bad_params();
    };
    let Some(version) = meta.protocol_version() else {
        return bad_params();
    };
    if version != ProtocolVersion::V_2026_07_28 {
        let mut reply = rpc_error(id, -32022, "Unsupported protocol version");
        reply["error"]["data"] =
            json!({"supported":[ProtocolVersion::V_2026_07_28],"requested":version});
        return Reply(reply);
    }
    if !meta.missing_required_keys(&version).is_empty() {
        return bad_params();
    }
    // rmcp returns None for both omission and a failed decode. Only
    // omission belongs to the anonymous continuation scope.
    let info = meta.client_info();
    if let Some(raw) = params["_meta"].get("io.modelcontextprotocol/clientInfo")
        && (!raw.is_object() || info.is_none())
    {
        return bad_params();
    }
    let client = json!(info).to_string();
    match method {
        "server/discover" => Reply(result(id, discover())),
        "ping" => Reply(result(id, json!({}))),
        "tools/list" if params.get("cursor").is_some() => bad_params(),
        "tools/list" => Reply(result(id, tools::list(policy))),
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return bad_params();
            };
            if !matches!(name, "fs_query" | "fs_describe" | "fs_validate") {
                return Reply(rpc_error(id, -32602, "Unknown tool"));
            }
            if params
                .as_object()
                .unwrap()
                .keys()
                .any(|k| !matches!(k.as_str(), "name" | "arguments" | "_meta"))
            {
                return bad_params();
            }
            static EMPTY: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!({}));
            match tools::action(name, params.get("arguments").unwrap_or(&EMPTY), policy) {
                Ok(action) => Call {
                    id: id.clone(),
                    client,
                    action,
                },
                Err(error) => Reply(tool_result(id, Err(error))),
            }
        }
        _ => Reply(rpc_error(id, -32601, "Method not found")),
    }
}

// Read at most one bounded record. Drain an oversized line without allocating it.
pub fn read(reader: &mut impl BufRead, limit: usize) -> io::Result<Option<Result<Value, Value>>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    if reader
        .take(limit as u64 + 1)
        .read_until(b'\n', &mut bytes)?
        == 0
    {
        return Ok(None);
    }
    if bytes.len() > limit {
        if !bytes.ends_with(b"\n") {
            reader.skip_until(b'\n')?;
        }
        return Ok(Some(Err(rpc_error(
            &Value::Null,
            -32600,
            "Request too large",
        ))));
    }
    Ok(Some(crate::numbers::decode(&bytes).map_err(|_| {
        rpc_error(&Value::Null, -32700, "Parse error")
    })))
}

// Retain the category and position when the diagnostic (including its
// escaped text copy) exceeds the reply limit. Never slice UTF-8 bytes.
fn compact_fault(result: &Value) -> Fault {
    let diagnostic = &result["structuredContent"]["error"];
    let message = match diagnostic["code"].as_str() {
        Some("syntax") => "Invalid XPath syntax",
        Some("unsupported") => "Unsupported XPath expression",
        _ => return fault("response_limit"),
    };
    let mut error = diagnostic.clone();
    error["message"] = json!(message);
    error
}

fn encode(message: Value, limit: usize) -> io::Result<Vec<u8>> {
    let mut data = serde_json::to_vec(&message)?;
    if data.len() + 1 > limit {
        let error = if message["result"].get("isError").is_some() {
            tool_result(&message["id"], Err(compact_fault(&message["result"])))
        } else {
            rpc_error(&message["id"], -32603, "Response too large")
        };
        data = serde_json::to_vec(&error)?;
    }
    data.push(b'\n');
    Ok(data)
}

pub fn send(message: Value, policy: &Policy) -> io::Result<()> {
    let data = encode(message, policy.limits.response_bytes)?;
    let mut out = io::stdout().lock();
    out.write_all(&data)?;
    out.flush()
}

#[test]
fn escaped_diagnostics_can_use_the_last_byte_of_the_line() {
    let error = json!({"code":"syntax","message":"é\\\t\"".repeat(2200),"offset":7});
    let message = tool_result(&json!(1), Err(error));
    let bytes = message.to_string().len() + 1;
    assert_eq!(encode(message.clone(), bytes).unwrap().len(), bytes);
    let compact = encode(message, bytes - 1).unwrap();
    assert!(compact.len() < 16384);
    let reply: Value = serde_json::from_slice(&compact).unwrap();
    let data = &reply["result"]["structuredContent"];
    assert_eq!(data["error"]["code"], "syntax");
    assert_eq!(data["error"]["offset"], 7);
    let text: Value =
        serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(data, &text);
}
