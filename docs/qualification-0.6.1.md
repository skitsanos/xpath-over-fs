# Local qualification of 0.6.1

This checkout addresses [XFS-033 through XFS-039](PRD.md#5-implementation-phases-and-issue-ledger). The baseline was tag `v0.6.0` at `776630e`. Benchmark comparisons ran locally on an Apple M4 Pro with macOS 27.3.1 and Rust 1.101.0.

## Verification

- On macOS `cargo test --locked` passed 139 tests with defaults and 169 with `--all-features`. The same counts passed with `--release`. No tests were ignored. The mode-000 controls denied access.
- In a Linux ARM64 container using `rust:1.101.0-slim` as UID 1000, the same suites passed 147 tests with defaults and 177 with all features in both debug and release. No tests were ignored. This includes invalid filenames, error ordering and actual listing denials.
- Formatting, `cargo clippy --all-targets -- -D warnings`, all-feature Clippy and all-feature rustdoc with warnings denied passed. All-feature Clippy also passed for `x86_64-pc-windows-gnu`. Windows runtime behavior, including the ACL assertions, remains unverified for this checkout.
- Seven packaging tests passed. Ruff passed on the updated client check script. The [packager](../scripts/release/package.py) verified the local Apple Silicon archive, then ran the [client checks](../scripts/agent_check.py) against both extracted binaries with Python MCP 2.4.1. Checks covered 24 recipes, 41 reference expressions, mixed nodes, ten numeric cases, concurrent requests and recovery. No release was published.

## MCP measurements

Build each revision with `cargo build --locked --release --bins --features mcp`. Create one directory per width with empty files starting at `f00000.pdf`, incrementing the five-digit index. Start a persistent `xfsq-mcp` with `--metrics` and one workspace per run. Use the host and request limits in the [paired measurements](benchmarks/0.6.1-mcp-macos-arm64.tsv). Other limits use defaults.

For each query, warm up once and take the median of three sequential calls from sending the request through parsing the first reply. This includes worker launch. Heap columns show the last call's allocator peaks in bytes through evaluation and through page preparation. A dash means no counter was emitted. Failed calls measure time to refusal. Timings vary with system load.

### Filtered file siblings

For `count(//file[@extension='pdf']/preceding-sibling::file)`, each successful call returned the width minus one. Every successful call read one directory and no file metadata.

| Files | 0.6.0 median ms | 0.6.1 median ms | 0.6.0 peak bytes | 0.6.1 peak bytes |
|---:|---:|---:|---:|---:|
| 512 | 12.600 | 2.220 | 10,653,007 | 173,367 |
| 1,024 | 43.334 | 2.720 | 31,791,442 | 336,186 |
| 2,048 | 183.545 | 3.392 | 126,484,818 | 659,770 |
| 10,000 | Worker failed | 9.274 | Unavailable | 3,396,893 |

At 10,000 files, both directions with and without `[1]` returned 9,999 in 9.27–9.39 ms on 0.6.1. For the preceding axis, `[1]` alone previously avoided the large union but still took 1,070 ms. The new plan scans each sibling group once after checking starting files in document order.

### Result limits and directory access

With a 1,000-result cap and page size one, both versions accepted 999 and 1,000 entries or name attributes. Accepted projections still pay for JSON conversion. At 1,001 both returned `result_limit`. On 0.6.1 the worker peaks stayed at the evaluation peaks of 511,365 and 521,393 bytes respectively.

At 10,000 files, `//file/@*` previously failed in the default 128 MiB worker. It now reports `result_limit` in 33.05 ms at 29,719,763 bytes. A subsequent count returned 10,000. With an 8 MiB worker and a one-result cap, `//file` also changed from `worker` to `result_limit`.

On that same tree, `boolean(//directory)` dropped from 8.68 to 1.80 ms and from 10,001 retained entries to one. The root matches without a listing. A zero depth budget now suffices.

## Other benchmark runs

Ran `cargo bench --locked --features content --bench NAME` for [relationships](benchmarks/0.6.1-relationships-macos-arm64.tsv), [traversal](benchmarks/0.6.1-traversal-macos-arm64.tsv) and [content](benchmarks/0.6.1-content-macos-arm64.tsv). For 1,024 PDFs the filtered preceding count took 0.610 ms in the library and 48.912 ms with forced reference evaluation. Both returned 1,023. The [agent benchmark](benchmarks/0.6.1-agents-macos-arm64.csv) recorded 126 rows with `python scripts/agent_bench.py --samples 3`. Recovery rows include an intentional failed request.
