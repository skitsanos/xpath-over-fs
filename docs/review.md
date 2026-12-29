# Implementation review against the PRD

**2026-12-29 UTC · macOS arm64 · [PRD](PRD.md) · [Follow-up ledger](PRD.md#review-follow-ups)**

The nine completed issues have working implementations or qualification evidence. The review found an XPath rounding defect, two expensive relationship queries, a remaining aggregation cost, an intermittent test failure and gaps in platform coverage and diagnostics. The original CLI shorthand was `xfsq`. This review changes documentation and ledger records only.

For the subsequent fixes, measurements and current platform status, see [phase 6](phase-6.md).

## Coverage

| Area | Evidence and remaining work |
|---|---|
| Product and reference contract | [Fixture tests](../tests/evaluation.rs) cover the five product questions. [CLI tests](../tests/cli.rs) compare all 41 expected expressions and 12 rejection cases against the library. Those comparisons share the same engine, so they cannot detect every XPath error. |
| Native model and attributes | The [tree](../src/tree.rs) caches listings, preserves entry identity and native order, and owns metadata per evaluation. [Attributes](../src/tree/attributes.rs) cover the nine names, conditional timestamps and Unicode errors. Native Linux and Windows cases remain open in [XFS-014](issues/XFS-014.md). |
| Compilation and XPath | [Validation](../src/query/profile.rs) checks nested expressions and rejected branches before loading the root. The [adapter](../src/query/adapter.rs) delegates arithmetic and conversion to the generic evaluator. The rounding failure affects positions and substring boundaries. See [XFS-010](issues/XFS-010.md). |
| Errors, limits and owned results | The session records its first failure. Conversion produces owned results only after evaluation. [Differential tests](../tests/optimization.rs) check inclusive limits. Entry budgets count discovered nodes. Intermediate XPath collections have no equivalent bound. |
| Optimized traversal | Both benchmark modes reproduced the expected counters. A global first-file query still checks later directories to preserve failure behavior. Relationship queries and size aggregation merit separate work in [XFS-011](issues/XFS-011.md), [XFS-012](issues/XFS-012.md) and [XFS-016](issues/XFS-016.md). |
| Content | The [opt-in API](../src/query/content.rs) validates metadata selectors before opening regular-file candidates. The cap applies per file. Candidate sets can still grow with the tree. The first-8-KiB binary heuristic and the lack of isolation from concurrent ancestor replacement remain documented limits. |
| CLI | Ordered output, path escaping, NUL mode and exit codes passed on rerun. Investigate the intermittent stdout test in [XFS-013](issues/XFS-013.md), add the short command in [XFS-015](issues/XFS-015.md) and address diagnostic handling in [XFS-017](issues/XFS-017.md). |
| Packaging | The checkout has no committed revision. Cargo's local package listing warns about missing license and project URL metadata. License selection remains a maintainer decision before publication. No publication was attempted. |

## Numeric results

The release CLI reproduced these results on the [reference tree](reference-tree.md). Expected values follow the XPath 1.0 rules for [rounding](https://www.w3.org/TR/1999/REC-xpath-19991116/#function-round), [numeric predicates](https://www.w3.org/TR/1999/REC-xpath-19991116/#predicates) and [substring positions](https://www.w3.org/TR/1999/REC-xpath-19991116/#function-substring).

| Expression | Observed | Expected |
|---|---|---|
| `round(0.49999999999999994)` | 1 | 0 |
| `count(//file[round(0.49999999999999994)])` | 4 | 0 |
| `round(4503599627370497)` | 4503599627370498 | 4503599627370497 |
| `1 div round(-0)` | Infinity | −Infinity |
| `substring('abc', 1, 0.49999999999999994)` | `a` | Empty string |

The exact 0.5 control selected four files. The 0.49 control selected none. In the locked dependency, `xpath-eval` 0.4.1, `src/functions.rs:121–145` implements both rounding and substring boundaries. The [planner](../src/query/plan.rs) leaves these expressions on that path.

A separate presentation difference appeared for `sum(//other/@size)`. The CLI printed `-0`, while wrapping the sum in `string()` printed `0`. The current CLI uses Rust's number display. Decide how to display signed zero separately from preserving its arithmetic meaning.

## Relationship queries

The [traversal benchmark](../benches/traversal.rs) measures counts, positions and size predicates. It omits two cases where a single cached directory listing can still be processed many times.

Each row used a fresh flat directory of empty `f0000.rs` through `fNNNN.rs` files, numbered from zero. The first two columns of times use the exact nearest-project expression from the PRD. The last two measurements use `count(//file/preceding-sibling::file)` without a manifest.

| Rust files | No manifest, ms | With Cargo.toml, ms | Sibling count, ms | Sibling peak RSS, MiB |
|---:|---:|---:|---:|---:|
| 256 | 19.49 | 4.65 | 26.87 | 4.12 |
| 512 | 65.20 | 6.41 | 82.55 | 11.16 |
| 1,024 | 241.92 | 5.55 | 338.54 | 33.84 |
| 2,048 | 918.66 | 6.38 | — | — |

These are medians of five warm release CLI invocations after a separate run under `/usr/bin/time -l`. Elapsed time includes process startup and output collection. RSS is the peak for that separate process. Each run checked the answer. The sibling sweep stopped at 1,024 files. These measurements have a different scope from the in-process benchmark times below.

- **Nearest project.** `//file[@extension='rs']/ancestor::directory[file[@name='Cargo.toml']][1]` returned no entries without a manifest and one root after adding it. Every file has the same parent. The generic predicate rescans children on a miss. An early filename match lets the existence test stop. The no-manifest time grew close to fourfold for each doubling.
- **Sibling axes.** At 1,024 files the count was 1,023. The generic evaluator can accumulate 523,776 references before sorting and removing duplicates. In the pinned dependency, see `src/axes.rs:121–162` and `src/eval.rs:867–907`. A separate check with a manifest and exactly 1,026 allowed entries returned 1,024 for both sibling directions at about 34 MiB each. Plain file count used about 1.86 MiB. The library's retained-entry counter excludes intermediate XPath node sets.

## Benchmark reruns

- [Traversal results](benchmarks/review-traversal-macos-arm64.tsv) cover both 4,096-file fixtures. On the deep tree, `(//file)[1]` retained 3 entries versus 4,224 on the reference path and listed the same 128 directories. Median time was 5.722 versus 7.593 ms. The two size-based controls retained 4,224 entries each.
- [Content results](benchmarks/review-content-macos-arm64.tsv) reproduced the same ordered matches across eight cases. Extension filtering reduced opens from 256 to 64 and bytes from 524,288 to 131,072. For long unterminated lines the bounded reader consumed 131,072 bytes versus 4,194,304 for the line reader. For complete misses the line reader finished in 0.461 versus 0.670 ms. The [method](content-xfs-008.md#method-and-verification) excludes metadata selection and revalidation.

## Verification

The review used Rust 1.101.0 on an Apple M4 Pro running macOS 27.3.1 with APFS. All build output and disposable fixtures were isolated from the checkout.

| Check | Result |
|---|---|
| Default debug and release | 87 passed in each on the completed runs. The first release run failed the stdout test described below. |
| All features, debug and release | 100 passed in each |
| Formatting, default and all-feature all-target Clippy | Passed with Clippy warnings denied |
| All-feature rustdoc | Passed with warnings denied |
| Windows GNU x86-64 | All-feature, all-target Clippy passed. No runtime execution. |
| Traversal and content release benchmarks | All value and counter assertions passed |

The initial release failure was the exit-code assertion in `failed_stdout_write_is_reported_without_panicking`. The focused test, full rerun, 20 further release CLI suites via Cargo and 30 direct release CLI test-binary runs passed. The first log did not distinguish the closed pipe from the read-only redirect. No cause was established. No production or test code was changed.
