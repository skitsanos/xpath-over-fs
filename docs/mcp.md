# Using xfsq with a local MCP client

Install the optional server and the CLI from a trusted checkout. The default installation only builds the CLI.

```sh
cargo install --locked --features mcp --path .
xfsq-mcp --workspace collection /srv/collection --workspace projects /srv/data --limit page_size=50
```

The second command waits for a client on stdin. Run `xfsq-mcp --help` for the options and accepted limits. Usually the host starts a private process for one trusted local client. Adapt the executable and directory paths to the host. For hosts with an `mcpServers` configuration, an example entry is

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

Version 0.6.3 supports [MCP 2026-07-28](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning) only. Tested with Python `mcp==2.4.1` using [the installed binaries](../scripts/agent_check.py). Clients requiring the legacy `initialize` handshake cannot use this server. Version 0.6.0 introduced `--exclude`, `--help`, waiting queries and limits above the defaults. The [CLI skill](../skills/xfsq/SKILL.md) works independently.

The optional Rust SDK `rmcp` 3.17.1 supplies protocol models, metadata parsing, discovery and structured tool results. The adapter owns [stdio](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio) framing to bound reads before parsing and to control the lifetime of each evaluation. Send one UTF-8 JSON-RPC 2.0 message per line. Supply the version and client capabilities under `params._meta` on each request. The optional `io.modelcontextprotocol/clientInfo` must be an object with string `name` and `version` fields. Malformed values return `-32602` before evaluation or cursor consumption. If you omit the field, omit it again on continuation. This identifies a session within one trusted process and grants no permissions. Use unique signed integer or string IDs up to 128 serialized bytes. Stdout carries only protocol messages. Keep draining stdout. Optional `--metrics` writes query counters to stderr after evaluation, including when page preparation refuses a result. `evaluation_peak_heap` measures peak worker allocation through evaluation. `worker_peak_heap` includes page preparation. Both are in bytes.

Use `server/discover`, `ping` and `tools/list` for discovery and health checks. The [three tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools) advertise input and output schemas and read-only hints. Call a known query directly. For unfamiliar expressions, first use the following tools.

| Name | Arguments | Behavior |
|---|---|---|
| `fs_describe` | `{}` | Returns the profile, examples, exclusions, workspace IDs, host-excluded names and effective limits from memory. |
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

Configure 1–32 unique IDs of 1–64 ASCII letters, digits, underscores or hyphens. Use direct absolute directories. Avoid `..`, symlinked ancestors (including `/tmp` on some Macs), junctions, Windows reparse points, UNC and device paths. Invalid configuration exits with status 2 and names the workspace and the reason on stderr, without the absolute path. One unusable folder stops the server, so a missing drive cannot go unnoticed. The CLI and library still allow explicitly selected directory links.

At startup the server checks each component without following links and keeps a directory handle open. Before each fresh evaluation the worker repeats the component checks and compares the directory identity. Descendant links are opaque. Hidden and ignored entries remain visible. Successful paths are workspace-relative. Treat names as untrusted data.

**Exclude names.** Repeat `--exclude NAME` to hide entries with that exact name at every depth, with everything below them, in every workspace. Use it for bulky folders such as `node_modules` and for folders the server may not read, because one unreadable folder fails any query that reaches it. Excluded entries are never read or counted. Up to 32 names and 1,024 bytes are allowed. Callers cannot change the list. `fs_describe` reports it as `excluded_names`, since a hidden child can make a folder look empty.

```sh
xfsq-mcp --workspace projects /srv/data --exclude node_modules --exclude .git --limit max_entries=1000000 --limit timeout_ms=30000 --limit worker_bytes=1073741824
```

**Expose only approved trees.** Path checks cannot prevent replacement during a scan. Use host filesystem isolation and least privilege for mutable or untrusted trees. Client metadata is self-reported. Never share a process across trust boundaries. Stop the process to revoke access, discard all continuations or change roots and limits. Restart with the new policy. Changing files on disk alone does not revoke already computed answers.

## Budgets

At startup the server checks that discovery, tool listing and the complete `fs_describe` reply fit `response_bytes` with the longest allowed request ID. JSON escaping, the text copy and the final newline all count. If startup reports insufficient space, raise `response_bytes` or shorten workspace IDs and exclusions. Supply option values as separate arguments, for example `--workspace reports /srv/reports`.

The host sets each limit with `--limit NAME=N`. Three can go above their defaults for large folders. The rest can only be lowered. Minimum is one except where indicated. Callers may only reduce depth and entry budgets (both allow zero) and page size (minimum one). The tool accepts whole JSON numbers such as `1`, `1.0` and `1e0`. It rejects fractional values even when floating-point conversion would round them to an integer. A zero entry budget cannot accommodate the root. Both XPath tools enforce the UTF-8 byte budget in addition to the advertised character limit.

| Name | Default | Unit or meaning |
|---|---:|---|
| `request_bytes` | 65,536 | Incoming line including LF, minimum 512 |
| `query_bytes` | 8,192 | UTF-8 expression bytes |
| `max_depth` | 256 | Root depth zero, minimum zero |
| `max_entries` | 50,000 | Discovered entries including the root, up to 10,000,000 |
| `timeout_ms` | 5,000 | Deadline of a running query including worker launch, up to 600,000 |
| `concurrency` | 1 | Active fresh evaluations |
| `queue` | 8 | Queries waiting for their turn, minimum zero |
| `worker_bytes` | 134,217,728 | Live Rust heap in a worker, 1 MiB to 2 GiB |
| `max_results` | 10,000 | Nodes before paging |
| `page_size` | 256 | Nodes per page |
| `response_bytes` | 65,536 | Encoded reply including LF, minimum 16,384 |
| `retained_bytes` | 8,388,608 | Aggregate pending page storage, including queue and key accounting |
| `cursors` | 16 | Outstanding continuations |
| `ttl_ms` | 60,000 | Lifetime from first page, never extended |

Raise the three together. On Apple Silicon, `count(//file)` over one million files took 0.4 seconds and under 1 MiB of heap. Queries that keep every entry, such as finding folders by their children, needed 260 to 319 MiB and exceeded the default heap. Summing one million sizes took 7 seconds. Check the client's own tool timeout too.

A fresh query runs the library in an isolated child of the same executable. The heap budget covers intermediate evaluator allocations. It excludes stacks, process overhead and the supervisor. Apply host limits for a whole-process memory ceiling. A supervisor deadline and worker watchdog bound execution. [Cancel](https://modelcontextprotocol.io/specification/2026-07-28/basic/utilities/cancellation) an active or waiting request with `{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}`. The supervisor kills and reaps the worker or drops the waiting query without replying to the cancelled request. Simultaneous queries run one at a time in arrival order, each with its own full deadline. Close stdin for shutdown.

Only a successful strict evaluation can produce pages. The worker checks the completed node count against `max_results` before converting the result to JSON. Evaluation itself can still exhaust the heap first. The worker checks every item before returning anything, allowing for both typed and escaped copies and 1 KiB of framing. Before transfer, it checks that the serialized pages after the first and their queue slots fit the retention budget. The supervisor checks actual allocations across all cursors and the final encoded line. Append pages in order until `complete=true`. Single-use random cursors bind the remaining pages to the original client, workspace, query and process policy. Continuations check authorization in memory and never rescan. Empty sets, scalars and final pages have no cursor. Discard incomplete answers on failure.

## Diagnosing failures

Malformed requests, unsupported versions (`-32022`), unknown methods (`-32601`) and unknown tools (`-32602`) use JSON-RPC errors. Tool failures set `isError=true`, with only `version` and `error` in the structured payload. See [shared results and diagnostics](json.md). If a compilation diagnostic exceeds the reply limit, the server shortens the message and preserves `syntax` or `unsupported` and the available byte offset. MCP always fails on access errors. It never skips entries, accepts root paths, searches file contents or performs writes.

- Correct arguments or select an approved ID for `input`, `query_limit` or `workspace`.
- `request_limit` means even a compact continuation with the same client identity, empty capabilities and a one-digit ID cannot fit. No page or cursor was issued. Shorten the client information before starting again or ask the host to raise `request_bytes`. Extra whitespace and longer IDs also count toward the line limit.
- Restart a query after `cursor`. `busy` means the queue is full. Wait for an answer before retrying.
- For `entry_limit`, `timeout` or `worker` on a large folder, ask the host to exclude names or raise the limits. For `io` on an unreadable folder, ask the host to exclude it.
- Narrow the query for `timeout`, `worker` (including heap exhaustion), `result_limit`, `retention_limit` or `response_limit`. A smaller page cannot rescue an oversized item or an over-budget traversal.
