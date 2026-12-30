# Review of XPath over Filesystem v0.6.1

**2026-12-30 UTC · [Release commit 32c199c](https://github.com/skitsanos/xpath-over-fs/commit/32c199cae48f898148ff6571490ae6060caa08b1) · [PRD](PRD.md)**

The existing qualification checks passed. Additional cases exposed one violation of the boolean traversal rule, two sibling queries that exceed default MCP budgets, and six smaller gaps. The [previous qualification report](qualification-0.6.1.md) describes the fixes that shipped. Its measurements and closed ledger records remain historical evidence.

## Findings

| Priority | Issue | Observable effect |
|---|---|---|
| High | [XFS-040 · Grouped starting paths](issues/XFS-040.md) | Parentheses can cause a matching directory to be listed and turn a clean boolean into a partial answer, access error or depth failure. |
| High | [XFS-041 · Reversed equality](issues/XFS-041.md) | Writing the literal first disables file plans. A sibling count that normally returns 9,999 fails under the default worker budget. |
| High | [XFS-042 · Filtered sibling step](issues/XFS-042.md) | A predicate on the selected sibling can exhaust the heap or time out, even with one distinct match. |
| Medium | [XFS-043 · Continuation storage](issues/XFS-043.md) | A large page set can reach the private transfer ceiling before the supervisor can report the storage limit. |
| Medium | [XFS-044 · Filtered sums](issues/XFS-044.md) | The PRD photo and source-file totals retain every discovered entry even for sparse matches. |
| Medium | [XFS-045 · Numeric arguments](issues/XFS-045.md) | The advertised schema accepts integral values such as `1.0` that the server refuses. |
| Medium | [XFS-046 · Native option values](issues/XFS-046.md) | An inline non-Unicode exclusion fails and can suppress JSON error framing. |
| Medium | [XFS-047 · Compilation diagnostics](issues/XFS-047.md) | A long unknown name can replace a useful XPath category and offset with a reply size error. |
| Low | [XFS-048 · Client metadata](issues/XFS-048.md) | Malformed supplied client information is accepted as if absent. |

Start with XFS-040. It changes which filesystem failures callers observe. XFS-041 and XFS-042 need separate tests because exchanging equality operands preserves meaning, while moving a filter to the sibling step can change the selected files.

## Coverage and limits

| Area | Evidence |
|---|---|
| Native model and attributes | Reviewed [classification and listings](../src/native.rs), [tree identity and ordering](../src/tree.rs), [lazy attributes](../src/tree/attributes.rs), exclusion and skip handling. Ran the fixture, permission and rollback tests. |
| XPath compilation and evaluation | Reviewed [profile validation](../src/query/profile.rs), [adapter](../src/query/adapter.rs), [evaluator](../vendor/xpath-eval/eval.rs), streaming and relationship plans. Checked expected I/O independently where both execution modes share code. |
| Experimental content | Reviewed terminal predicate extraction, handle revalidation, byte limits and the binary probe. All-feature tests included actual denied reads. Content remains confined to the opt-in library API. |
| CLI, JSON and agents | Reviewed argument parsing, text and NUL output, relative paths, partial results, schema and cookbook. Exercised both error policies, native argument bytes and the installed-client checks. |
| MCP | Reviewed root binding, discovery, deadlines, cancellation, queueing, strict evaluation, page storage and protocol responses. Tested live stdio calls on disposable folders, including lowered limits and recovery. |
| Distribution | Reviewed the [workflow](../.github/workflows/release.yml), package contents and publication checks. Confirmed [native CI](https://github.com/skitsanos/xpath-over-fs/actions/runs/52704066034) and [release CI](https://github.com/skitsanos/xpath-over-fs/actions/runs/52705700451) succeeded on the reviewed commit. |

Local checks ran on macOS 27.3.1, Apple M4 Pro, Rust 1.101.0. Debug and release each passed 139 default and 169 all-feature tests with none ignored. Formatting, both all-target Clippy runs with warnings denied and seven packaging tests passed. Python MCP 2.4.1 checked the release builds against 24 CLI recipes, 41 reference expressions, exact numbers and recovery. One agent benchmark sample produced 42 rows. The new cases have only been exercised locally. The earlier hosted runs cover the existing tests on Linux, macOS and Windows.

## Measurements

Built both binaries with `cargo build --locked --release --bins --features mcp`. For each width, create a flat directory of empty files starting at `f00000.pdf`, increasing the five-digit index. Use one persistent local stdio server with `--metrics` and default limits unless specified. Times below are medians of three timed calls after one warm-up, including worker launch through parsing the reply. Heap figures are worker allocator peaks in bytes. Timings depend on the host.

| PDFs | Starting files filtered, ms | Selected siblings filtered, ms | Selected siblings filtered, peak bytes | Nearest qualifying sibling, ms |
|---:|---:|---:|---:|---:|
| 512 | 2.758 | 32.721 | 10,651,980 | 25.473 |
| 1,024 | 2.522 | 124.146 | 31,789,391 | 98.074 |
| 2,048 | 2.590 | 496.902 | 126,480,719 | 376.302 |

The first query was `count(//file[@extension='pdf']/preceding-sibling::file)`. The second was `count(//file/preceding-sibling::file[@extension='pdf'])`. The last column adds `[1]` after that extension predicate. On this all-PDF fixture each returned width minus one with a single directory read and zero metadata reads. The differing costs arise during evaluation. At 10,000 files the first completed in 8.00 ms in this series and 10.66 ms in the separate operand-order comparison. The second returned `worker`.

For the photo case, change the first ten filenames to alternating `.jpg` and `.JPG` extensions and give each three bytes. The [documented sum](PRD.md#documents-photos-and-archives) returned 30 in 14.52 ms, read metadata only ten times and retained 10,001 entries. It failed when the worker budget was lowered to 1 MiB. The individual records give the remaining fixtures, controls and acceptance checks.

The [PRD](PRD.md#4-architecture) permits generic intermediate collections and limits discovery independently of heap and output. XFS-041, XFS-042 and XFS-044 are targeted performance work. The observed budget refusals returned errors without a truncated answer.
