# Phase 6 qualification

Version **0.2.2** passed local qualification on macOS and Linux and [native Windows and Linux CI](issues/XFS-014.md). The [original review](review.md) records the starting point. The versions below are local Cargo manifest and lockfile updates.

| Version | Ticket | Change and focused verification |
|---|---|---|
| 0.1.1 | [XFS-010](issues/XFS-010.md) | Corrected XPath rounding and zero handling. Checked independent numeric expectations through the API, forced reference path and command. |
| 0.1.2 | [XFS-011](issues/XFS-011.md) | Cached ancestor manifest matches and misses. Measured four project layouts and tested error ordering. |
| 0.1.3 | [XFS-012](issues/XFS-012.md) | Computed sibling unions by parent. Checked both directions, literal position one and budget boundaries. |
| 0.1.4 | [XFS-013](issues/XFS-013.md) | Isolated closed pipes and read-only descriptors. Exercised buffered writes and flushes repeatedly. |
| 0.1.5 | [XFS-014](issues/XFS-014.md) | Ran the Linux matrix and added Windows filesystem tests and a manual native workflow. |
| 0.2.0 | [XFS-015](issues/XFS-015.md) | Added `xfsq` with an optional root. Verified both executables in a temporary installation. |
| 0.2.1 | [XFS-016](issues/XFS-016.md) | Deferred size reads using ordered candidate paths. Tested hard links, addition order and competing failures. |
| 0.2.2 | [XFS-017](issues/XFS-017.md) | Escaped controls in diagnostics. Verified original byte offsets, parser rejection and CLI status. |

## Query plans

Plans match complete validated syntax trees. Calls with a different context, extra filters or unsupported predicate shapes continue through the generic evaluator. The [earlier plans](optimization-xfs-007.md#applicability) remain available. Use `evaluate_reference_with_stats` to force generic evaluation. Both modes use the same [numeric correction](../vendor/xpath-eval/README.md).

- **Nearest project** uses the [PRD expression](PRD.md#1-product-and-scope) with literal extension and manifest names. All extension checks finish before ancestor tests. Each qualifying parent is considered in order of its first match. A directory's child-name test runs at most once per evaluation. More distant ancestors are checked for errors even after a nearer hit. A new evaluation sees a newly created manifest.
- **File siblings** supports `//file/preceding-sibling::file` and `//file/following-sibling::file`, optionally with a final `[1]`. In each parent the union omits just the last or first file, respectively. Every other file is the immediate file neighbor of some context. Node results use a mark per entry and a document-order walk. An enclosing `count()` needs no marks or intermediate sibling collection. Both relationship plans retain the native tree and support a standalone count.
- **Size aggregates** support `sum(//file/@size)` and `count(//file[@extension='rs'][@size > 0])` with any literal extension. Discovery queues directories and eligible files. Only after discovery and extension checks succeed does the evaluator request metadata, once per candidate in document order. This preserves first errors and floating-point order. Each hard link contributes separately.

### Extensions in 0.6.2

The [0.6.2 plans](qualification-0.6.2.md) recognize either operand order for literal name or extension equality. Each file step of the sibling forms above can have its own such test. The evaluator checks starting files in document order, then reachable siblings in axis order, stopping each scan at an already checked range. A final directional pass selects the union. With `file[@extension='pdf'][1]` it waits for the nearest qualifying file. The distinct `file[1][@extension='pdf']` form stays on the generic evaluator.

Size sums can select one literal extension or two joined by `or` in a single predicate. The scan queues each matching file once and defers all size reads until traversal succeeds.

The entry budget bounds discovery. It does not bound XPath intermediates, queued path bytes or results. Other sibling expressions can still build quadratic collections. Dense sums retain a path per file to preserve failure order. Peak entry counts include deferred size candidates and exclude temporary listings, attributes and returned values.

## Measurements

Apple M4 Pro, macOS 27.3.1, APFS, Rust 1.101.0, optimized builds. The [relationship harness](../benches/relationships.rs) warms both evaluators once per case and checks cardinality, exact results and counters on each run. The [recorded medians](benchmarks/relationships-macos-arm64.tsv) use three timed evaluations per mode in 0.1.3. The nested layout divides files evenly between two projects. Early and late describe native manifest sort order.

| Expression or layout | Files | Reference ms | Automatic ms | Results |
|---|---:|---:|---:|---:|
| Missing manifest | 2,048 | 906.164 | 1.414 | 0 |
| Early manifest | 2,048 | 2.749 | 1.368 | 1 |
| Late manifest | 2,048 | 905.796 | 1.427 | 1 |
| Nested projects | 2,048 | 2.954 | 1.445 | 2 |
| Preceding | 1,024 | 249.707 | 0.829 | 1,023 |
| Following | 1,024 | 248.658 | 0.599 | 1,023 |
| Preceding with `[1]` | 1,024 | 14.754 | 0.628 | 1,023 |
| Following with `[1]` | 1,024 | 14.544 | 0.619 | 1,023 |

Each flat case needed one listing and zero attribute metadata reads. The nested case needed two listings. The [instrumented test](../src/query/relations.rs) counts 256 name checks on 256 files with a missing manifest, one for an early hit and 258 for a last hit among 258 files. The generic missing case examines 256 × 256 candidates. The unfiltered reference sibling union at width 1,024 combines 523,776 handles before deduplication. Preceding count peak process RSS dropped from 33.84 to 2.28 MiB.

The [traversal benchmark](benchmarks/phase-6-traversal-macos-arm64.tsv) used 0.2.1 with three warmups and 21 alternating paired samples for each shape. Both shapes have 4,096 regular files. One quarter match the extension, half of those are nonempty. The deep tree has 128 directories. Both aggregates return 512. Arrows run from forced reference to automatic execution.

| Shape and operation | Median ms | Peak entries | Metadata reads | Peak RSS MiB |
|---|---:|---:|---:|---:|
| Wide filtered count | 5.922 → 3.570 | 4,097 → 1,025 | 1,024 | 3.83 → 2.22 |
| Wide sum | 11.327 → 9.801 | 4,097 → 4,097 | 4,096 | 4.27 → 2.78 |
| Deep filtered count | 10.552 → 8.406 | 4,224 → 1,025 | 1,024 | 5.50 → 2.67 |
| Deep sum | 19.515 → 17.408 | 4,224 → 4,097 | 4,096 | 5.94 → 3.98 |

[RSS measurements](benchmarks/phase-6-rss-macos-arm64.tsv) are medians of five separate release `xfsq` processes under macOS `/usr/bin/time -l` on equivalent fixtures. Use the exact scalar expression for automatic execution and enclose the entire expression in one extra pair of parentheses to bypass these plans. RSS includes process startup and allocator overhead. Compare timings on the same host and treat them as observations.

The 0.2.2 reruns of [relationships](benchmarks/0.2.2-relationships-macos-arm64.tsv) and [traversal](benchmarks/0.2.2-traversal-macos-arm64.tsv) reproduced every result and counter. The [content comparison](benchmarks/0.2.2-content-macos-arm64.tsv) also passed. In the final build the 2,048-file missing-manifest median was 1.846 ms against 902.338 ms for generic evaluation.

## Runtime verification

Locked debug and release suites passed with zero ignored tests in each configuration. Counts include doctests and both command targets.

| Host | Default per profile | All features per profile | Controls |
|---|---:|---:|---|
| macOS 27.3.1 arm64, APFS, ordinary account | 104 | 117 | Mode 000 and access-time controls worked. Invalid byte names tested in memory because the volume rejects them. |
| Ubuntu 26.04.1 arm64 VM, kernel 7.0.0-48, ext4, UID 501 | 109 | 122 | Mode 000 and access-time controls worked. Actual invalid bytes, NUL output, encoding precedence, links, sockets and FIFOs exercised. |

Both hosts used Rust 1.101.0. Default and all-feature Clippy and warning-denied rustdoc passed. Formatting passed on macOS. Each Unix host also passed both isolated sink cases in debug and release plus ten full concurrent CLI suites per profile at 0.1.4. The earlier intermittent failure could not be reproduced. Each individual failure now identifies its sink, payload size, status and captured streams.

Both commands installed into a clean temporary prefix. The unpacked local crate passed all 117 release tests with all features on macOS, including the private evaluator and its license in the archive. Cargo still warns about missing project license and URL metadata. No publication was attempted.

### Hosted native qualification

The [native workflow](../.github/workflows/native.yml) ran on [a8bb610](https://github.com/skitsanos/xpath-over-fs/commit/a8bb610e473605e5b8619277e32a1682b7d4f2c4). Both XFS-014 targets passed formatting, Clippy and all four locked suites on x86-64 with Rust 1.100.1. Counts include doctests and apply to both debug and release. Neither job ignored any tests.

| Host | Default | All features | Controls |
|---|---:|---:|---|
| [Windows Server 2025](https://github.com/skitsanos/xpath-over-fs/actions/runs/52484606021/job/162367376863), MSVC, NTFS, elevated administrator | 86 | 96 | Root and child junctions, file and directory symlinks, case-sensitive matching, volume roots, slash paths and both commands' unpaired-surrogate handling passed. |
| [Ubuntu 26.04.1](https://github.com/skitsanos/xpath-over-fs/actions/runs/52484606021/job/162367376911), ext4, UID 1001 | 109 | 122 | Mode 000 denied directory listing and control file access. Access-time and invalid filename controls passed. |

Windows listed the symlink privilege as disabled by default. Both link types were created successfully in each suite and there was no privilege skip. The suite did not exercise an unknown reparse tag. Unsupported timestamps were tested by injection on both hosts.

### Reproduction

Dispatch the native workflow on the revision to qualify. For a local run, use an ordinary Unix account or a Windows volume with junction support and symlink creation rights. Inspect the logs for skipped controls. Run benchmarks separately after the test matrix.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked -- --nocapture
cargo test --locked --release -- --nocapture
cargo test --locked --all-features -- --nocapture
cargo test --locked --release --all-features -- --nocapture
cargo bench --locked --bench relationships
cargo bench --locked --bench traversal
cargo bench --locked --bench content --features content
```
