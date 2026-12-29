# Streaming filesystem queries

**[XFS-007](issues/XFS-007.md) · 2026-12-29 UTC · macOS arm64**

On the deep fixture, `(//file)[1]` returned the same path while peak retained traversal entries fell from 4,224 to 3. Its median time fell from 6.294 ms in the [original qualification](qualification-0.1.0.md#traversal-benchmark) to 5.459 ms. Both evaluators listed all 128 directories. When only existence matters, `boolean(//file)` finished after the first listing on this fixture.

## Applicability

The [planner](../src/query/plan.rs) checks the entire validated syntax tree. The following absolute paths and top-level calls qualify, including equivalent explicit axes and whitespace that parse to the same tree. The position must be a numeric literal equal to one. The two attribute tests accept a single relative attribute step, equality and a string literal on the right.

| Expression | Work performed |
|---|---|
| `count(/directory/file)` | Classify the root's children and count regular files. Queue no descendants. |
| `count(//file)` | Count files during each listing and queue only directories. |
| `count(//file[@name='Cargo.toml'])` | Compare native filenames with the exact literal. Keep hard links distinct. |
| `count(//file[@extension='rs'])` | Convert only the extension to Unicode. An absent extension never matches, even for an empty literal. |
| `//file[1]` | Keep the lowest native filename among regular files per parent. Return these entries in document order. |
| `(//file)[1]` | Select one file globally. On finding it, discard pending file candidates and stop selecting files. Continue validating directories. |
| `boolean(//file)`, `not(//file)` | Stop at the first file in document order after classifying the complete sibling group and visiting any earlier subtrees. |

At XFS-007 all other expressions used the generic XPath evaluator, including nested calls, added predicates, unions, attribute projections, size tests and exclusions such as `//file[not(ancestor::directory[@name='vendor'])]`. [Phase 6](phase-6.md#query-plans) later added specific relationship and size plans. Call `CompiledQuery::evaluate_reference_with_stats` to force this evaluator for any compiled query.

### Why some walks continue

The [streaming evaluator](../src/query/scan.rs) uses an iterative stack. It sorts pending siblings in reverse native order so that an earlier directory's subtree precedes a later file. Only directories and first-file candidates enter the stack. A wide directory full of subdirectories can still require many pending entries. Each result owns its path.

Both paths use the [same listing code](../src/native.rs) for root checks, directory revalidation, entry classification, link handling and inclusive discovery budgets. Nonmatches consume budget. The evaluator compares names from listings directly, preserving case on a case-insensitive mount. It never uses a case-folding lookup to infer a match.

The reference evaluator checks all descendants before applying either positional filter or a literal count predicate. Skipping later directories or pruning an excluded subtree could hide an I/O or limit failure. For literal counts, the streaming evaluator defers a possible encoding error until traversal succeeds and reports the first offending path in document order. A failure discards all provisional results, as in the reference evaluator.

## Benchmark comparison

Each timing is a median in milliseconds. **Original** is the [XFS-006 baseline](benchmarks/0.1.0-macos-arm64.tsv). **Before** is a [fresh run before edits](benchmarks/xfs-007-before-macos-arm64.tsv). **Reference** and **Auto** are [paired runs](benchmarks/xfs-007-macos-arm64.tsv) from the final build. Dashes indicate queries added in XFS-007. The last column compares the two paired medians. Negative changes mean less elapsed time.

| Tree | Query | Original | Before | Reference | Auto | Peak entries, reference → auto | Time change |
|---|---|---:|---:|---:|---:|---:|---:|
| wide | `count(/directory/file)` | 2.511 | 2.998 | 3.135 | 1.478 | 4,097 → 1 | -52.9% |
| wide | `count(//file[@extension='rs'])` | 3.113 | 3.841 | 3.997 | 1.667 | 4,097 → 1 | -58.3% |
| wide | `count(//file[@extension='rs'][@size > 0])` | 5.153 | 6.346 | 6.471 | 6.541 | 4,097 → 4,097 | +1.1% |
| wide | `sum(//file/@size)` | 9.715 | 11.592 | 12.427 | 12.439 | 4,097 → 4,097 | +0.1% |
| wide | `(//file)[1]` | 2.783 | 3.347 | 3.474 | 1.725 | 4,097 → 2 | -50.3% |
| wide | `//file[1]` | — | — | 3.361 | 1.679 | 4,097 → 2 | -50.0% |
| wide | `boolean(//file)` | — | — | 2.872 | 1.620 | 4,097 → 2 | -43.6% |
| deep | `count(/directory/file)` | 0.038 | 0.051 | 0.040 | 0.029 | 34 → 1 | -27.5% |
| deep | `count(//file[@extension='rs'])` | 6.075 | 7.465 | 7.604 | 5.504 | 4,224 → 2 | -27.6% |
| deep | `count(//file[@extension='rs'][@size > 0])` | 9.101 | 11.097 | 11.388 | 11.633 | 4,224 → 4,224 | +2.2% |
| deep | `sum(//file/@size)` | 17.022 | 19.636 | 20.884 | 20.814 | 4,224 → 4,224 | -0.3% |
| deep | `(//file)[1]` | 6.294 | 7.342 | 7.438 | 5.459 | 4,224 → 3 | -26.6% |
| deep | `//file[1]` | — | — | 7.142 | 5.792 | 4,224 → 3 | -18.9% |
| deep | `boolean(//file)` | — | — | 0.044 | 0.036 | 34 → 3 | -18.2% |

The original and fresh pre-change runs differ even on unchanged queries. For example, the deep size sum took 17.022 ms originally, 19.636 ms before edits and 20.814 ms under automatic dispatch. The same-build reference took 20.884 ms. The two metadata-heavy queries served as fallback controls. Their paired medians changed by −0.3% to +2.2% with identical counters. Use the paired measurements to judge dispatch and the historical numbers to track run-to-run variation. These local samples establish no latency threshold.

**Listings and metadata requests were identical for each pair.** Wide cases listed one directory. Deep cases listed 128 except the direct count and boolean, which listed one. The chained size predicate requested metadata 1,024 times, the sum 4,096 times and all other queries zero times. Root validation, directory rechecks and classification are excluded from attribute metadata counts. The gains come from avoiding tree construction, sorting fewer entries and discarding candidates earlier.

Peak entries count the reference tree's native entries or the streaming walk's active directory and pending entries including file candidates. The metric excludes the synthetic document, temporary buffers, attributes and owned results. For example, the deep `//file[1]` returned 128 owned entries while retaining at most three traversal entries. These are logical counts. The harness does not measure process memory or system calls.

### Method

The [harness](../benches/traversal.rs) used the original 4,096-file fixtures on an Apple M4 Pro, macOS 27.3.1, case-insensitive APFS, Rust 1.101.0, locked dependencies. The wide tree has one directory. The deep tree has 128 directories in a chain with 32 files each. The next directory sorts after the files. Every fourth file has the `rs` extension and every eighth contains one byte.

The harness compiles each query once per tree, rotates query order and alternates which evaluator runs first on the same tree. Each evaluator gets three warm-ups and 21 timed evaluations per case with warm filesystem caches. Timing includes root checks, evaluation, owned result construction and traversal teardown. Fixture setup, compilation, result and counter assertions, and returned value disposal are outside the timer. The paired TSV includes minima and maxima.

## Verification

All 75 tests including four documentation examples passed in debug and release on macOS. The unpacked local Cargo package passed the same 75 release tests. Formatting, Clippy, rustdoc and the README example passed. Cargo warned about missing license and project URL metadata. No publication occurred. Windows GNU x86-64 passed compile and Clippy checks only. Linux and Windows runtime behavior remain unverified.

- [Differential tests](../tests/optimization.rs) compared all eight forms across 448 combinations of depth and entry limits on the [reference tree](reference-tree.md). They check ordered paths, kinds, depths, scalar values, first errors, listing counts and metadata requests. Each form reduced peak retention on the unlimited fixture.
- The host resolved a lowercase lookup of `ReadMe.RS`, while the lowercase XPath name test correctly counted zero. The tests also exercised missing roots, empty directories, hard links and a subtree sorting before a parent file.
- A mode-000 directory blocked a control listing. Both positional queries, a matching count and a query excluding that subtree surfaced permission denial. Existence queries succeeded with an earlier file and failed when the file moved after the directory in document order.
- Invalid filename bytes were tested in memory because the APFS fixture rejects them. The on-disk encoding and error precedence test is gated to non-Apple Unix.

Run from the checkout with the Windows target installed for the last two checks.

```sh
cargo fmt --check
cargo test
cargo test --locked --release
cargo test --locked --test optimization -- --nocapture
cargo clippy --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps
cargo bench --locked --bench traversal
cargo check --locked --all-targets --target x86_64-pc-windows-gnu
cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings
```
