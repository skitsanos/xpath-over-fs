# Local qualification of 0.6.2

The [v0.6.1 review](review-0.6.1.md) identified nine issues. This checkout addresses [XFS-040 through XFS-048](PRD.md#5-implementation-phases-and-issue-ledger). The comparison build used tag `v0.6.1` at `32c199c`. Version 0.6.2 is a local Cargo version.

## Verification

Each row covers both debug and release builds using `cargo test --locked` with and without `--all-features`. Counts are per build. No tests were ignored. The permission controls confirmed actual denials.

| Platform | Default | All features |
|---|---:|---:|
| macOS 27.3.1, Apple M4 Pro | 143 | 179 |
| Linux ARM64, offline Rust 1.101.0 slim container, UID 1000 | 152 | 188 |

- Rust 1.101.0 passed formatting, `cargo clippy --all-targets -- -D warnings`, all-feature Clippy and all-feature rustdoc with warnings denied. All-feature Clippy also passed for `x86_64-pc-windows-gnu`. Native Windows execution remains unverified, including the unpaired UTF-16 argument case.
- Seven packaging tests passed. The local Apple Silicon archive passed extraction, version and [agent checks](../scripts/agent_check.py) with Python MCP 2.4.1. These cover 24 CLI recipes, 41 fixture expressions, mixed nodes, exact numbers and recovery.
- [CLI tests](../tests/cli/partial.rs) cover native exclusions and JSON framing. Linux stored the undecodable name and confirmed pruning before counting. [MCP tests](../tests/mcp/contract.rs) cover whole numbers including exponent notation, UTF-8 byte ceilings, maximum IDs, matching structured and text errors, optional metadata and cursor retry. Python jsonschema 4.26.0 independently checked 27 numeric arguments against the advertised schema and the running server.

## Measurements

[Paired MCP samples](benchmarks/0.6.2-mcp-macos-arm64.tsv) used release binaries built with `cargo build --locked --release --bins --features mcp` on macOS. Run a persistent local server per fixture with `--metrics`. Use default limits except as recorded. Successful scalar timings are medians of three sequential requests after one warm-up, including worker launch through parsing the reply. Refusals are single observations. Worker heap is the allocator peak through page preparation on the final call. Dashes indicate unavailable measurements. Timing varies with machine load.

### Grouped paths and siblings

The flat fixtures contain empty files named from `f00000.pdf` upwards. With a zero depth limit, `boolean((/)//directory)` now returns true with zero listings and one retained entry. Previously it failed at the root. On a separate [multiple-start tree](../tests/optimization/existence.rs), the first matching descendant needed four of seven directory listings.

At 10,000 files, `count(//file['pdf'=@extension])` retained one entry and used 13,001 worker bytes, down from 10,001 entries and 3,888,614 bytes. Both operand orders produced 9,999 matches for the preceding sibling count with filtered starting files, at 12.42 and 12.92 ms. The reversed spelling previously exhausted the worker.

For `count(//file/preceding-sibling::file[@extension='pdf'])`, the result was always width minus one on success. Each successful query read one directory and zero metadata records.

| Width | 0.6.1 ms | 0.6.2 ms | 0.6.1 heap bytes | 0.6.2 heap bytes |
|---:|---:|---:|---:|---:|
| 512 | 43.040 | 2.453 | 10,650,953 | 171,337 |
| 1,024 | 181.203 | 3.432 | 31,787,340 | 332,084 |
| 2,048 | 741.103 | 4.506 | 126,476,620 | 651,572 |
| 10,000 | Worker failed | 13.444 | — | 3,356,887 |

At 10,000 files both axes with a final `[1]` and both selecting the single name `f00001.pdf` previously timed out. All four completed in 11.63–12.16 ms. The plans still retain the native tree. Other predicate shapes can still collect large intermediate sets.

### Size totals

For the photo fixture, change the first ten of 10,000 files to alternating three-byte JPG and jpg files. For the wide and deep fixtures, use the [traversal benchmark](../benches/traversal.rs) layout with 4,096 files spread evenly across one or 128 directories. The table compares two-extension sums for photos and Rust sources and a single-extension sum for the dense PDF case.

| Fixture | Metadata reads in each build | Peak entries, old → new | Worker heap bytes, old → new | Median ms, old → new |
|---|---:|---:|---:|---:|
| Photos | 10 | 10,001 → 11 | 3,909,271 → 15,530 | 17.625 → 7.742 |
| Wide | 1,024 | 4,097 → 1,025 | 1,488,461 → 242,234 | 10.091 → 7.003 |
| Deep | 1,024 | 4,224 → 1,025 | 2,627,009 → 463,065 | 16.476 → 12.774 |
| Dense PDFs | 10,000 | 10,001 → 10,001 | 5,007,907 → 2,680,800 | 31.488 → 25.474 |

The photo sum returned 30 and the lowercase-only sum returned 15. Both now fit a 1 MiB worker. Dense inputs still need a path for every candidate to preserve discovery before metadata and document-order addition.

### Continuation storage

Use the [escaped-path fixture](issues/XFS-043.md) with one node per page. At 7,500, 8,000 and 10,000 projected paths the server now reports `retention_limit` without publishing a result or cursor. The last two previously failed as `worker`. The next count returned 10,000 in each run.

At 7,500 the worker peak fell from 40,336,211 to 33,820,847 bytes. At 8,000 the new worker peaked at 35,585,847 bytes. The old worker supplied no counters. The highest observed supervisor RSS for 8,000 dropped from 52,199,424 to 3,309,568 bytes. These RSS readings sample only the supervisor PID with `ps` during each request and can miss short peaks. The private channel remains capped at 24 MiB. The supervisor still checks actual storage across all live cursors.

## Benchmark files

Run `cargo bench --locked --features content --bench NAME` for [relationships](benchmarks/0.6.2-relationships-macos-arm64.tsv), [traversal](benchmarks/0.6.2-traversal-macos-arm64.tsv) and [content](benchmarks/0.6.2-content-macos-arm64.tsv). The library's dense preceding sibling count at 1,024 files took 0.656 ms versus 143.888 ms with forced reference evaluation. The [agent benchmark](benchmarks/0.6.2-agents-macos-arm64.csv) recorded 126 rows with `python scripts/agent_bench.py --samples 3`. Recovery rows include an intentional failed request.
