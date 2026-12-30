# Local qualification of 0.6.3

The [v0.6.2 review](review-0.6.2.md) identified XFS-049 through XFS-057. This report covers the local 0.6.3 checkout and compares it with v0.6.2 at `e4ec871`. The release rehearsal used the original tag in a separate checkout.

## Verification

The following totals apply to each of the debug and release profiles with Rust 1.101.0 and `cargo test --locked`. The second column of tests adds `--all-features`. All passed, with zero ignored.

| Platform | Default | All features |
|---|---:|---:|
| macOS 27.3.1 ARM64 | 148 | 188 |
| Linux ARM64, offline Rust slim container, UID 1000 | 159 | 199 |
| Windows 11 x64, native MSVC | 119 | 155 |

- Formatting, `cargo clippy --all-targets -- -D warnings`, all-feature Clippy and all-feature rustdoc with warnings denied passed. All-feature Clippy also passed for `x86_64-pc-windows-gnu`.
- Nine release tests and Ruff passed. The local Apple Silicon archive passed extraction and [installed-client checks](../scripts/agent_check.py) with Python 3.15.2 and MCP 2.4.1, including 24 CLI recipes and 41 reference expressions. [Three benchmark samples](benchmarks/0.6.3-agents-macos-arm64.csv) cover CLI, MCP, equivalent listings and recovery.
- Python jsonschema 4.26.0 and the MCP client verified LF-containing filenames, including two dots followed by LF. The CLI and MCP preserved paths and owners. Parent components remain invalid. A diagnostic with a newline path passed validation. The path pattern avoids lookahead and Unicode escapes. It compiled with Go 1.24.3 and Node and classified 32 sample paths correctly.
- [Wire tests](../tests/mcp/requests.rs) checked exact decimal limits and a 512-byte input ceiling. A minimum continuation of 513 bytes returned `request_limit` without using the only slot. A 512-byte continuation succeeded after an oversized retry. The tests sent raw fractions, exponent underflow and overflow and exact whole decimals for all three request limits.

## Query plans

The [sibling plans](../src/query/relations/siblings.rs) retain the discovered tree. They deduplicate file owners before a single named attribute projection and cache the truth of sibling ranges consulted by an existence predicate. The latter handles either axis, literal file name or extension tests, and direct, boolean or negated predicates. Each new range stops at the first qualifying file or previously resolved range. Other expressions, including a positional filter inside the existence test, retain generic evaluation.

The [streaming plans](../src/query/plan.rs) select one first or last file per parent, optionally after a literal name or extension equality. The scan still checks every directory. Positional predicates resolve errors by parent order, then sibling order. Two alternative literal extensions in a count share a single extension check. Discovery limits remain independent of filtering.

Use `cargo bench --locked --bench relationships` and `cargo bench --locked --bench traversal`. Both check results and I/O counters against expectations. The [relationship benchmark](benchmarks/0.6.3-relationships-macos-arm64.tsv) uses three timed evaluations per mode. At 1,024 PDFs the projected preceding count took 0.582 ms versus 38.075 ms in the reference evaluator. The missing preceding sibling took 0.689 ms versus 112.330 ms.

The [traversal benchmark](benchmarks/0.6.3-traversal-macos-arm64.tsv) uses 4,096 files, three warm-ups and 21 samples. On the 128-directory chain, the extension count retained two entries and the filtered last-file query retained three. The reference retained 4,224 for each. On the flat fixture the same plans retained one and two entries respectively.

## Paired MCP measurements

Build both versions with `cargo build --locked --release --bins --features mcp`. Use a flat directory of empty PDFs named from `f00000.pdf` upward. For each width start one persistent stdio server per version with `--metrics`. Alternate which version runs first. Successful times are medians of three calls after a warm-up, including worker launch through parsing the first response. Refusals are single observations. Worker heap is the final successful call's allocator peak through page preparation. The [100 measurements](benchmarks/0.6.3-mcp-macos-arm64.tsv) include widths 512, 1,024, 2,048 and 10,000, default limits and selected repeats at 1 MiB. Timings depend on machine load.

| At 10,000 PDFs, default limits | 0.6.2 | 0.6.3 | Answer |
|---|---:|---:|---|
| Count preceding files | 8.134 ms | 8.123 ms | 9,999 |
| Count preceding file names | worker failure | 8.207 ms | 9,999 |
| Return following file paths | worker failure | 34.694 ms | 256 on first page |
| Count files with a following file | 340.518 ms | 8.263 ms | 9,999 |
| Count files with a missing preceding name | timeout at 5,006 ms | 12.686 ms | 0 |
| Count PDF or uppercase PDF | 14.911 ms | 8.145 ms | 10,000 |
| Last matching PDF per directory | 11.752 ms | 6.613 ms | 1 |

Every successful call in the table listed one directory and made zero metadata requests. At 2,048 files the projected preceding count used 646,597 worker bytes, down from 126,471,645. At 10,000 files, separate complete drains of both directions with `/@name` and `/@path` verified all 9,999 owners and values across 40 pages each. Matching one sibling named `f05000.pdf` selected 4,999 origins on the preceding axis and 5,000 on the following axis.

At 1 MiB, the two extension counts (all or no matches), filtered first, filtered last (all or no matches) and unfiltered last all failed on 0.6.2. All six completed on 0.6.3 with at most 15,083 worker bytes. These bounds describe the flat test tree. Other tree shapes can retain pending directories and output.

## Continuations

Set `page_size=1` and query `//file`. For each width run four persistent servers, one per version with zero or five additional cursors left on page one. Rotate the first server each round, check every returned filename and confirm all parked cursors can resume. [Full results](benchmarks/0.6.3-cursors-macos-arm64.tsv) include median round trip and summed continuation time excluding the first page.

| 10,000 files | 0.6.2 median | 0.6.3 median | 0.6.2 drain | 0.6.3 drain |
|---|---:|---:|---:|---:|
| No parked cursors | 23.54 µs | 22.08 µs | 253.09 ms | 239.24 ms |
| Five parked cursors | 34.88 µs | 22.67 µs | 364.62 ms | 242.79 ms |

The [store test](../src/bin/xfsq-mcp/pages.rs) independently recomputes retained bytes across queue shrink, refusal, expiry and exhaustion. It counts one string capacity read per resume. Publication still sums the new queue once, and each resume checks a bounded number of cursor totals.

## Release recovery

Rehearsed the [runner shortage procedure](release-recovery.md) against [v0.6.2](https://github.com/skitsanos/xpath-over-fs/releases/tag/v0.6.2). From [run 52713530438](https://github.com/skitsanos/xpath-over-fs/actions/runs/52713530438), verified the Actions ZIP digests and staged Linux ARM64 artifact 18225173388, Linux x64 18224094623, Intel macOS 18225647914 and Windows 18225955490. The staging tests also refused wrong origins, altered digests, unexpected members and overwrites.

A fresh detached checkout at `e4ec87194fdfdf627bb35953ad82824ed1b27322` passed 143 default and 179 all-feature Apple Silicon target tests and the extracted-package checks. The first local build used a different replacement prefix and produced different executables. Rebuilding with Rust 1.101.0 and `--remap-path-prefix=$HOME=/build` reproduced the published Apple Silicon archive. The five reassembled archives and regenerated manifest matched the six public downloads byte for byte. The manifest SHA-256 was `d55dad03acd98d1672deaaa39e631b1f1546ad7d1d2a6a3cd5faf2ce5d9123af`.

The delayed [third attempt](https://github.com/skitsanos/xpath-over-fs/actions/runs/52713530438/attempts/3) eventually built and assembled all five targets. Its [publisher](https://github.com/skitsanos/xpath-over-fs/actions/runs/52713530438/job/163177632456) refused the existing release. This rehearsal made no GitHub changes.
