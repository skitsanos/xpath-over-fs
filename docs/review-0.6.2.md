# Review of XPath over Filesystem v0.6.2

**30 December 2026 UTC · [Tagged commit e4ec871](https://github.com/skitsanos/xpath-over-fs/commit/e4ec87194fdfdf627bb35953ad82824ed1b27322) · [PRD](PRD.md)**

The existing suites passed. Additional checks found three contract defects, five performance problems and one gap in release recovery. Start with the shared path schema and continuation sizing. Both can prevent a client from receiving a complete answer after successful evaluation. Two sibling workloads also failed under the default MCP limits.

## Findings

| Priority | Issue | Observable effect |
|---|---|---|
| High | [XFS-049 · Newline in a filename](issues/XFS-049.md) | The supported Python client rejects a successful response for a legal Unix name. |
| High | [XFS-050 · Continuation request size](issues/XFS-050.md) | A client can receive a cursor that it cannot send back. The stored pages occupy a slot until expiry or shutdown. |
| Medium | [XFS-051 · Numeric input precision](issues/XFS-051.md) | Rounding can turn a fractional request into an accepted whole limit. |
| High | [XFS-052 · Sibling attributes](issues/XFS-052.md) | Adding `/@name` to a sibling count exhausts the default worker budget on a flat folder of 10,000 files. |
| High | [XFS-053 · Sibling predicates](issues/XFS-053.md) | Checking for a missing sibling times out on the same folder. |
| Medium | [XFS-054 · First and last files](issues/XFS-054.md) | The last matching file per parent can require retaining every entry. |
| Medium | [XFS-055 · Extension counts](issues/XFS-055.md) | Counting two extension alternatives uses much more memory than summing their sizes. |
| Low | [XFS-056 · Cursor accounting](issues/XFS-056.md) | Every nonfinal page scans all remaining page allocations, including those of idle cursors. |
| Medium | [XFS-057 · Release recovery](issues/XFS-057.md) | The published Apple Silicon package required an exception beyond the documented retry procedure. |

## Coverage and verification

| PRD area | Review evidence |
|---|---|
| Native model and attributes | Checked [native enumeration](../src/native.rs), [identity and ordering](../src/tree.rs), [attribute resolution](../src/tree/attributes.rs), root and child links, exclusion, permission failures and rollback against the fixture and tests. |
| Compilation and evaluation | Reviewed [validation](../src/query/profile.rs), [native adapter](../src/query/adapter.rs), [vendored evaluator](../vendor/xpath-eval/eval.rs), [streaming](../src/query/scan.rs) and [relationship selection](../src/query/relations.rs). Exercised grouping, position, sibling direction, predicates and projections. |
| Experimental content | Reviewed [opt-in content evaluation](../src/query/content.rs), candidate selection, handle checks and read limits. Ran the all-feature tests. Content remains outside CLI and MCP queries. |
| CLI and agents | Checked native arguments, text, NUL and [structured output](../src/structured.rs), partial and fatal outcomes, cookbook and fixture expectations. Validated actual CLI and MCP output independently. |
| MCP | Checked [workspace policy](../src/bin/xfsq-mcp/policy.rs), discovery, validation, [worker isolation](../src/bin/xfsq-mcp/worker.rs), cancellation, deadlines and [page storage](../src/bin/xfsq-mcp/pages.rs). Sent raw stdio requests and used the supported client. |
| Distribution | Reviewed the [tag workflow](../.github/workflows/release.yml), [packaging and publication](../scripts/release/) and published build provenance. |

On macOS 27.3.1 ARM64 with Rust 1.101.0, locked debug and release runs each passed 143 default and 179 all-feature tests, with none ignored. Formatting, `cargo clippy --all-targets -- -D warnings`, all-feature Clippy with warnings denied and seven packaging tests passed. Python MCP 2.4.1 checked the release binaries against 24 CLI recipes, 41 reference expressions, mixed nodes, exact numbers and recovery. One [agent benchmark](../scripts/agent_bench.py) sample produced 42 rows.

[Native CI 52712064025](https://github.com/skitsanos/xpath-over-fs/actions/runs/52712064025) passed on Linux, macOS and Windows at the reviewed commit. This extends the [local qualification record](qualification-0.6.2.md). The additional probes below ran locally. They are outside the hosted suite. The review found no further discrepancy in the reference answers. Filesystem replacement during a scan remains a [documented limitation](PRD.md#root-and-navigation).

## Contract checks

**Path validation.** Create one file whose basename consists of two dots and LF. For `//file`, the CLI and server emitted the exact name. Python jsonschema 4.26.0 with Draft 2020-12 rejected both the CLI document and the live tool response against their respective schemas. The Python MCP client also failed with output validation enabled. Its regular expression engine lets the final `$` in the forbidden-component pattern match just before LF. The filename contains three characters and has no parent-navigation meaning.

**Pagination.** Bind workspace `test` to a directory with `a.pdf` and `sub/b.png`. Set `request_bytes=512`, `page_size=1` and `cursors=1`. Send compact UTF-8 JSON-RPC 2.0 `tools/call` requests with one-digit IDs and LF. Use `fs_query` with protocol version `2026-07-28`, empty client capabilities and client information containing only a name of 213 ASCII x characters and version `"1"`. Use the metadata keys in the [MCP guide](mcp.md).

| ID | Arguments and client | Bytes including LF | Outcome |
|---|---|---:|---|
| 1 | `{"workspace":"test","xpath":"//*"}` | 512 | Root and 32-character cursor, incomplete |
| 2 | Only the returned cursor, same client | 523 | JSON-RPC `-32600` |
| 3 | Same cursor, name shortened to 201 characters | 511 | `cursor` because identity changed |
| 4 | Original query, four-character client name | 303 | `retention_limit` |
| 5 | `true()`, four-character client name | 306 | Complete true |

**Numeric input.** Insert the decimal tokens from [XFS-051](issues/XFS-051.md) directly on the wire. On the same two-file tree with default policy, a page size just below two returned both files and a depth just below one admitted both immediate children. The handler checks integrality after conversion to a double. Host integer ceilings still held in these probes.

## Wide directory measurements

Build with `cargo build --locked --release --bins --features mcp`. For each width create a flat directory of empty files named from `f00000.pdf` upward with a five-digit index. Use one persistent local stdio server with `--metrics` and default limits unless stated. Successful timings are medians of three sequential calls after one warm-up, from sending the request through parsing the first response, including worker launch. Worker bytes are the final successful call's allocator peak through page preparation. Refusals are single observations. Timing varies with machine load.

| Files | Sibling count, ms | Count projected names, ms | Projected count peak, bytes | Missing sibling test, ms |
|---:|---:|---:|---:|---:|
| 512 | 3.30 | 14.79 | 10,655,212 | 32.81 |
| 1,024 | 3.25 | 48.16 | 31,796,719 | 117.99 |
| 2,048 | 7.58 | 200.99 | 126,496,239 | 481.32 |
| 10,000 | 11.38 | `worker` | unavailable | `timeout` at 5,003 ms |

- `count(//file/preceding-sibling::file)` returned width minus one. At 2,048 files it peaked at 671,173 bytes.
- `count(//file/preceding-sibling::file/@name)` returned the same count where it completed. Appending a step bypasses the relationship plan. The generic step combines up to N × (N − 1) / 2 handles before deduplication. Returning the projected nodes also failed at 10,000.
- `count(//file[preceding-sibling::file[@name='no-match']])` returned zero where it completed. The predicate scans overlapping lists repeatedly. With 2,048 files it peaked at only 934,868 bytes. Its main cost is time.
- As a related positional control, `count(//file/preceding-sibling::file[last()])` returned one in 58.19 ms at 2,048 and 1,214.72 ms at 10,000. It selects the farthest earlier file. Preserve reverse-axis position when comparing optimizations.

Successful calls in the table read one directory and zero metadata records. The [PRD](PRD.md#4-architecture) permits generic intermediate collections. The failures were explicit resource errors. No truncated count was returned.

## Small answers

On the same 10,000 PDFs, each successful default call below listed one directory and requested no metadata. The last column repeats the query at `worker_bytes=1048576`.

| Query | Answer | Peak entries | Worker bytes | 1 MiB |
|---|---:|---:|---:|---|
| `//file[1]` | 1 file | 2 | 14,716 | pass |
| `//file[@extension='pdf'][1]` | 1 file | 10,001 | 4,643,428 | `worker` |
| `//file[@extension='pdf'][last()]` | 1 file | 10,001 | 4,643,437 | `worker` |
| `count(//file[@extension='pdf'])` | 10,000 | 1 | 13,030 | pass |
| `count(//file[@extension='jpg' or @extension='JPG'])` | 0 | 10,001 | 3,989,277 | `worker` |
| `sum(//file[@extension='jpg' or @extension='JPG']/@size)` | 0 | 1 | 14,692 | pass |

## Continuation cost

Use two local servers with `page_size=1` and the same 10,000 files. Leave five extra `//file` queries at page one on the second server. Start one more `//file` on each server and alternate which server goes first for each of the 9,999 continuation pairs. The median round trip was 32.04 µs alone and 44.92 µs with five idle cursors. Both completed and all five parked cursors resumed. The [store](../src/bin/xfsq-mcp/pages.rs) sums remaining string capacities on every nonfinal page. The measurements include client and transport overhead.

## Distribution

The [public release](https://github.com/skitsanos/xpath-over-fs/releases/tag/v0.6.2) lists five native archives and `SHA256SUMS`. Its notes identify four hosted packages and a locally qualified Apple Silicon build. GitHub reported runner allocation failures on the first two Apple Silicon attempts in [release run 52713530438](https://github.com/skitsanos/xpath-over-fs/actions/runs/52713530438). At 09:43 UTC on 30 December, attempt three was queued for that platform. The [recovery guide](releases.md#publication-and-recovery) covers reruns but leaves the manual exception undocumented. This review checked run status and publication metadata. It did not rebuild or replace the public packages.
