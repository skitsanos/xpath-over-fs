# Phase 7 agent qualification · xfsq 0.5.0

A query saves the most calls when the answer spans many directories. It can also reduce the amount of data an agent must read even when the number of calls stays the same. For a small directory where names are useful, listing was faster on this host. The [agent guide](agent-guide.md#choosing-a-tool) and [MCP transcripts](mcp.md#personal-document-folders) show how to choose and use each interface.

## Reproduce

From the checkout on a machine with Rust and Python 3.12, use an isolated installation. Both scripts create temporary trees. Run Python with assertions enabled.

```sh
work=$(mktemp -d)
cargo install --locked --features mcp --root "$work/install" --path .
python3.12 -m venv "$work/venv"
export PATH="$work/install/bin:$work/venv/bin:$PATH"
python -m pip install mcp==2.4.1
python -B scripts/agent_check.py
python -B scripts/agent_bench.py --samples 5 > "$work/agents.csv"
```

[Client checks](../scripts/agent_check.py) use the independent Python MCP 2.4.1 client. They run all 24 [cookbook](../skills/xfsq/references/cookbook.md) commands with the installed CLI and exercise their questions over MCP. CLI-only NUL formatting and name pruning have no direct MCP equivalent. The client compares the scalar without NUL formatting and uses an XPath filter with a full traversal budget for the exclusion example. It also compares 41 [reference expressions](reference-tree.md), mixed nodes, special numbers, invalid input and recovery. Rust [recipe](../tests/agent_recipes.rs), [JSON](../tests/cli/json.rs) and [MCP](../tests/mcp.rs) tests check independent expectations, library parity, schemas, order, identity and offsets.

## Cost per question

[Raw CSV](benchmarks/0.5.0-agents-macos-arm64.csv) · Apple Silicon macOS 27.3.1, Rust 1.101.0, Python 3.12.9, installed release binaries. Five samples per scenario, six questions, seven measurements each, 210 records. The [harness](../scripts/agent_bench.py) asserts the same expected answer for every timed workflow.

Each cell gives **host-visible calls / returned bytes**. The first two workflows have the same counts for both phases. Recovery starts with an unauthorized workspace request and then runs the successful query in the same session.

| Question and answer | List and stat | CLI | MCP cold | MCP warm | MCP recovery |
|---|---:|---:|---:|---:|---:|
| Direct PDF parents · two years | 7 / 230 | 1 / 213 | 6 / 14,337 | 2 / 948 | 3 / 1,268 |
| Nearest projects · root and vendor/dep | 5 / 232 | 1 / 200 | 6 / 14,311 | 2 / 922 | 3 / 1,242 |
| Projects with src but no tests · none | 5 / 232 | 1 / 78 | 5 / 13,668 | 1 / 279 | 2 / 599 |
| Sum of file sizes · 5 bytes | 12 / 302 | 1 / 80 | 5 / 13,672 | 1 / 283 | 2 / 603 |
| Distinct following siblings · 4,095 | 1 / 84,993 | 1 / 83 | 5 / 13,678 | 1 / 289 | 2 / 609 |
| Rust files in deep tree · 1,024 | 128 / 87,406 | 1 / 83 | 5 / 13,678 | 1 / 289 | 2 / 609 |

The first question uses the [document collection](PRD.md#documents-photos-and-archives). The next three use the reference project. The wide tree has 4,096 files in one directory. The deep tree has 128 directories with 32 files each. Both mark every fourth file with `.rs`.

### Median elapsed milliseconds

| Question | List cold / warm | CLI cold / warm | MCP cold / warm | MCP recovery |
|---|---:|---:|---:|---:|
| PDF | 0.178 / 0.255 | 2.359 / 2.284 | 4.659 / 1.619 | 1.572 |
| Nearest | 0.133 / 0.189 | 2.140 / 2.198 | 4.106 / 1.638 | 1.526 |
| Missing tests | 0.087 / 0.153 | 2.182 / 2.231 | 4.113 / 1.547 | 1.595 |
| Size | 0.133 / 0.212 | 2.365 / 2.202 | 4.211 / 1.585 | 1.652 |
| Siblings | 2.785 / 2.912 | 5.102 / 5.527 | 7.106 / 4.219 | 4.315 |
| Deep | 7.236 / 7.268 | 6.648 / 6.519 | 8.738 / 5.858 | 5.712 |

- Listing simulates one local tool call per sorted directory, returning compact JSON pairs of name and kind. Size needs a separate metadata reply per file. Times include Python traversal and encoding. There is no transport or model round trip for this control.
- CLI starts a new process for each strict JSON query. Bytes count stdout. The benchmark does not instrument reads inside the CLI.
- MCP measures actual stdio response lines, including both structured and text copies, through a small JSON-RPC driver. Cold includes launch, discovery, tool listing, description and validation. Those four calls added 13,389 bytes. Warm reuses the server and starts a fresh query worker. One node per page forces exactly one continuation for PDF and nearest. Each recovery adds a 320-byte tool error.
- Cold means the first timed iteration, with no attempt to clear OS caches. A separate listing memory pass touches the tree first. Fixed ordering and five samples limit timing comparisons. No tokens, remote calls or model latency were measured.

### Traversal and memory

MCP worker counters for directory reads / metadata reads were 7 / 0, 5 / 0, 5 / 0, 5 / 7, 1 / 0 and 128 / 0 in table order. These count library operations, excluding workspace checks and underlying system calls. A single agent request still required 128 directory reads for the deep tree.

Median warm peaks in bytes show different parts of each workflow. Listing uses Python `tracemalloc` in the separate pass. CLI uses process peak RSS via `wait4` where available (blank on Windows). MCP uses the worker allocator high-water mark before writing its reply, excluding the supervisor, stack and retained pages. Do not compare these numbers as equivalent process memory measurements.

| Shape | Listing traced allocations | CLI RSS | MCP worker heap |
|---|---:|---:|---:|
| Wide | 525,000 | 3,457,024 | 1,232,289 |
| Deep | 9,622 | 2,326,528 | 13,920 |

The wide sibling query cut the response to 289 bytes in a warm session but still used more worker memory than the deep count. Cold MCP was slowest in all six scenarios. Its setup even cost more calls than listing for the nearest-project question. Reusing the server was useful for repeated aggregates. The CLI returned the smallest payload for every question.

## Native verification

[Workflow 52590785854](https://github.com/skitsanos/xpath-over-fs/actions/runs/52590785854) tested [1965c77](https://github.com/skitsanos/xpath-over-fs/commit/1965c77108ab0032e86e1ad2c61d162ab0d9731d) on x86-64. Counts include doctests and apply separately to debug and release.

| Runner | Rust | Python | Default | All features |
|---|---|---|---:|---:|
| [Linux](https://github.com/skitsanos/xpath-over-fs/actions/runs/52590785854/job/162731439833) | 1.100.1 | 3.12.16 | 142 | 163 |
| [Windows Server 2025](https://github.com/skitsanos/xpath-over-fs/actions/runs/52590785854/job/162731440702) | 1.100.1 | 3.12.10 | 108 | 127 |
| [macOS 26.7.3](https://github.com/skitsanos/xpath-over-fs/actions/runs/52590785854/job/162731440521) | 1.100.1 | 3.12.10 | 135 | 156 |

Each native job ran formatting, default and all-feature Clippy with warnings denied, four locked test suites with zero ignored, installation, the Python MCP client and a one-sample benchmark with 42 verified rows. The [workflow](../.github/workflows/native.yml) reproduces these checks. On local Apple Silicon, debug and release each passed 135 default and 156 all-feature tests with zero ignored. Rustdoc with warnings denied and Windows GNU cross-target Clippy passed locally.

Linux exercised invalid filename bytes. Unix mode 000 and Windows ACL denial exercised partial CLI results and matching strict CLI and MCP errors. Windows also covered junctions, symlinks and unpaired UTF-16 conversion. No privilege bypass was reported. Unknown Windows reparse tags and concurrent hostile directory swaps were not simulated. The [resource tests](../tests/mcp/bounds.rs) exercised cancellation, a one-millisecond deadline, heap pressure, oversized inputs and output, expiry and recovery.

Earlier runs exposed two Windows test assumptions. Documentation examples now run with both CRLF and LF. The junction test checks the actual leaf identity and verifies the target child occurs only once, regardless of whether Rust reports a symlink or another opaque entry. An intermittent local closed-pipe assertion led to [separate subprocess tests](issues/XFS-013.md). Superseded runs were cancelled.

## Release decision

Keep the CLI and library independent of MCP. Offer the 0.5.0 server as an opt-in feature for one trusted local client supporting MCP 2026-07-28. Require host isolation when other processes may replace paths. The worker heap ceiling does not bound total process RSS. No network service, legacy handshake or content search is exposed. These results qualify a source installation. They do not establish compatibility with every host.
