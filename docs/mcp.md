# Using xfsq with a local MCP client

Install the optional server and the CLI from a trusted checkout. The default installation only builds the CLI.

```sh
cargo install --locked --features mcp --path .
xfsq-mcp --workspace collection /srv/collection --workspace projects /srv/data --limit page_size=50
```

The second command waits for a client on stdin. Usually the host starts a private process for one trusted local client. Adapt the executable and directory paths to the host. For hosts with an `mcpServers` configuration, an example entry is

```json
{
  "mcpServers": {
    "folders": {
      "command": "/home/me/.cargo/bin/xfsq-mcp",
      "args": ["--workspace", "collection", "/srv/collection", "--workspace", "projects", "/srv/data", "--limit", "page_size=50"]
    }
  }
}
```

## Compatibility

Version 0.5.0 supports [MCP 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning) only. Tested with Python `mcp==2.4.1` using [the installed binaries](../scripts/agent_check.py). Clients requiring the legacy `initialize` handshake cannot use this server. The [CLI skill](../skills/xfsq/SKILL.md) works independently.

The optional Rust SDK `rmcp` 3.17.1 supplies protocol models, metadata parsing, discovery and structured tool results. The adapter owns [stdio](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio) framing to bound reads before parsing and to control the lifetime of each evaluation. Send one UTF-8 JSON-RPC 2.0 message per line. Supply the version, client info and capabilities under `params._meta` on each request. Use unique signed integer or string IDs up to 128 serialized bytes. Stdout carries only protocol messages. Keep draining stdout. Optional `--metrics` writes query counters to stderr.

Use `server/discover`, `ping` and `tools/list` for discovery and health checks. The [three tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools) advertise input and output schemas and read-only hints. Call a known query directly. For unfamiliar expressions, first use the following tools.

| Name | Arguments | Behavior |
|---|---|---|
| `fs_describe` | `{}` | Returns the profile, examples, exclusions, workspace IDs and effective limits from memory. |
| `fs_validate` | `{"xpath":"count(//file)"}` | Compiles the entire expression without touching a workspace. Success returns `{"valid":true,"version":1}`. |
| `fs_query` | `workspace` and `xpath`, optionally `max_depth`, `max_entries`, `page_size` | Evaluates against fresh state. Supply only `cursor` to fetch the next owned page. |

### Personal document folders

Given the [example collection](PRD.md#documents-photos-and-archives), the following request finds the folders directly containing a lowercase `.pdf` file. It requires no project files.

```json
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientInfo":{"name":"agent-bench","version":"1"},"io.modelcontextprotocol/clientCapabilities":{}},"name":"fs_query","arguments":{"workspace":"collection","xpath":"//directory[file[@extension='pdf']]","page_size":1}}}
```

The responses below show only `result.structuredContent`. The client also receives the same JSON as text. The protocol call finishes with `resultType="complete"` even when the answer needs another page.

```json
{"complete":false,"cursor":"5035225876bf2016e0e0928384f9d717","result":{"type":"nodes","value":[{"depth":2,"kind":"directory","path":"reports/2025","type":"entry"}]},"version":1}
```

Repeat the call with a new request ID, the same client metadata and only the returned cursor in `arguments`. The sample token has expired.

```json
{"cursor":"5035225876bf2016e0e0928384f9d717"}
```

```json
{"complete":true,"result":{"type":"nodes","value":[{"depth":2,"kind":"directory","path":"reports/2026","type":"entry"}]},"version":1}
```

### Software projects

Bind `projects` to the [reference tree](reference-tree.md). These `fs_query` arguments sum the logical sizes of all seven files.

```json
{"workspace":"projects","xpath":"sum(//file/@size)"}
```

```json
{"complete":true,"result":{"type":"number","value":5.0},"version":1}
```

Calling `fs_validate` with `{"xpath":"//file/text()"}` yields `isError=true` and an offset in the original UTF-8 bytes.

```json
{"error":{"code":"unsupported","message":"unsupported node test text()","offset":7},"version":1}
```

## Workspaces and isolation

Configure 1–32 unique IDs of 1–64 ASCII letters, digits, underscores or hyphens. Use direct absolute directories. Avoid `..`, symlinked ancestors (including `/tmp` on some Macs), junctions, Windows reparse points, UNC and device paths. Invalid configuration exits with status 2. The CLI and library still allow explicitly selected directory links.

At startup the server checks each component without following links and keeps a directory handle open. Before each fresh evaluation the worker repeats the component checks and compares the directory identity. Descendant links are opaque. Hidden and ignored entries remain visible. Successful paths are workspace-relative. Treat names as untrusted data.

**Expose only approved trees.** Path checks cannot prevent replacement during a scan. Use host filesystem isolation and least privilege for mutable or untrusted trees. Client metadata is self-reported. Never share a process across trust boundaries. Stop the process to revoke access, discard all continuations or change roots and limits. Restart with the new policy. Changing files on disk alone does not revoke already computed answers.

## Budgets

Each `--limit NAME=N` can lower a ceiling. Defaults equal the compiled ceilings. Minimum is one except where indicated. Callers may only reduce depth and entry budgets (both allow zero) and page size.

| Name | Ceiling | Unit or meaning |
|---|---:|---|
| `request_bytes` | 65,536 | Incoming line including LF, minimum 512 |
| `query_bytes` | 8,192 | UTF-8 expression bytes |
| `max_depth` | 256 | Root depth zero, minimum zero |
| `max_entries` | 50,000 | Discovered entries including the root |
| `timeout_ms` | 5,000 | Fresh query deadline including worker launch |
| `concurrency` | 1 | Active fresh evaluations |
| `worker_bytes` | 134,217,728 | Live Rust heap in a worker, minimum 1 MiB |
| `max_results` | 10,000 | Nodes before paging |
| `page_size` | 256 | Nodes per page |
| `response_bytes` | 65,536 | Encoded reply including LF, minimum 16,384 |
| `retained_bytes` | 8,388,608 | Aggregate pending page storage, including queue and key accounting |
| `cursors` | 16 | Outstanding continuations |
| `ttl_ms` | 60,000 | Lifetime from first page, never extended |

A fresh query runs the library in an isolated child of the same executable. The heap budget covers intermediate evaluator allocations. It excludes stacks, process overhead and the supervisor. Apply host limits for a whole-process memory ceiling. A supervisor deadline and worker watchdog bound execution. [Cancel](https://modelcontextprotocol.io/specification/2026-07-28/basic/utilities/cancellation) an active request with `{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}`. The supervisor kills and reaps the worker without replying to the cancelled request. Close stdin for shutdown.

Only a successful strict evaluation can produce pages. The worker checks every item before returning anything, allowing for both typed and escaped copies and 1 KiB of framing. The supervisor checks the final encoded line. Append pages in order until `complete=true`. Single-use random cursors bind the remaining pages to the original client, workspace, query and process policy. Continuations check authorization in memory and never rescan. Empty sets, scalars and final pages have no cursor. Discard incomplete answers on failure.

## Diagnosing failures

Malformed requests, unsupported versions (`-32022`), unknown methods (`-32601`) and unknown tools (`-32602`) use JSON-RPC errors. Tool failures set `isError=true`, with only `version` and `error` in the structured payload. See [shared results and diagnostics](json.md). MCP always fails on access errors. It never skips entries, accepts root paths, searches file contents or performs writes.

- Correct arguments or select an approved ID for `input`, `query_limit` or `workspace`.
- Restart a query after `cursor`. Wait for an active evaluation before retrying `busy`.
- Narrow the query for `timeout`, `worker` (including heap exhaustion), `result_limit`, `retention_limit` or `response_limit`. A smaller page cannot rescue an oversized item or an over-budget traversal.
