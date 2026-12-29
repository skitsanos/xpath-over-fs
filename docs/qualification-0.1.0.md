# Local qualification of xpath-over-fs 0.1.0

**Passed on macOS arm64 · 2026-12-29 UTC · [XFS-006](issues/XFS-006.md)**

The working tree passed the [first release criteria](PRD.md#first-release-acceptance) on the host below. The package built locally and its unpacked sources passed the release suite. No release was tagged, uploaded or published.

## Evidence and limits

| Check | Result |
|---|---|
| Debug and optimized test suites | 68 passed in each, including 4 documentation examples. No failures or ignored tests on this target |
| Formatting, all-target Clippy and Rust documentation | Passed with warnings denied for Clippy and rustdoc |
| README usage example | Compiled and ran separately with rustdoc |
| Local Cargo package | Built and verified. All 68 tests passed again against the unpacked crate in release mode |
| Windows GNU x86-64 | All targets compiled with Cargo check and passed Clippy. No runtime tests |
| Other platforms | Linux, Windows runtime behavior including junctions, and other filesystems remain unverified |

This run used the local working tree, which had no committed revision. Cargo packaging used `--allow-dirty` and warned about missing license and project URL metadata. The manifest needs a maintainer-selected license or license file before a crates.io release. No license was inferred.

The [usage guide](../README.md) describes the API and failure behavior. The [PRD](PRD.md#3-supported-xpath-expressions) defines the language profile. This run covers that subset only.

### Contract checks

- [Compiler tests](../tests/query_profile.rs) and [runtime checks](../tests/qualification.rs) cover the ten supported axes, four entry kinds, nine attributes, 23 functions, arithmetic, comparisons, booleans, filters and unions. Each compile error category was checked before a missing root could be accessed. An unsupported function also failed behind a true `or` branch.
- [Evaluation tests](../tests/evaluation.rs) checked order, deduplication, reverse-axis proximity, positional filters, attribute ownership, scalar values, reuse across roots and result lifetime. A full reference walk succeeds at depth 3 and 12 entries. Lowering either bound by one fails. The synthetic document and attributes consume no entry budget.
- [Failure injection](../src/tree/evaluation_tests.rs) covered denied directory listings and a disappearing file during predicate evaluation, aggregation and result conversion. The first failure stopped subsequent reads and discarded provisional results. The native iterator test also injected an error after a successful entry.
- Symlink cycles, dangling links and a link to a separate directory remained leaves. The external-link case retained the 12 reference entries and the link itself, with five directory listings. A Unix socket exercised `other`. A separate FIFO was not exercised.
- Unsupported timestamps were simulated. APFS rejects invalid UTF-8 filenames, so encoding failures used native bytes inserted into the in-memory tree. The non-Apple Unix disk tests were excluded by platform configuration.

### File-content access

The production filesystem calls in [native.rs](../src/native.rs) classify paths, validate the root, enumerate directories and read link-aware metadata. The evaluator supplies an empty string for entry and document string values. Source review found no file-content open or read path.

On the [reference fixture](reference-tree.md), the nonempty file's access time stayed at a deliberately old timestamp during size aggregation, string conversion, content-like predicates and wildcard attribute selection. A separate control read changed that timestamp. With permissions set to mode `000`, a control open failed with permission denied and the same queries still passed. These checks support zero file-content reads in the tested queries. They do not measure system calls.

### Reference traversal

The following results and counters were checked together on a fresh tree per query.

| XPath | Results in order | Listings | Metadata reads | Peak entries |
|---|---|---:|---:|---:|
| `/directory/directory[@name='src']/file` | `src/lib.rs`, `src/main.rs` | 2 | 0 | 8 |
| `//file[@extension='rs']` | `src/lib.rs`, `src/main.rs`, `tests/foo.rs`, `vendor/dep/example.rs` | 5 | 0 | 12 |
| `//file[@extension='rs'][@size > 0]` | `src/main.rs` | 5 | 4 | 12 |

## Traversal benchmark

The [harness](../benches/traversal.rs) creates disposable trees with 4,096 regular files each. It checks every result and all three counters on every run. The [recorded TSV](benchmarks/0.1.0-macos-arm64.tsv) includes minimum, median and maximum times in milliseconds.

| Environment | Value |
|---|---|
| Host | Apple M4 Pro, 12 logical CPUs, 24 GiB RAM, APFS on SSD |
| System | macOS 27.3.1 build 26C91, aarch64-apple-darwin |
| Toolchain | rustc 1.101.0 (4fe83d837), Cargo 1.101.0, optimized bench profile |
| Dependencies | xpath-eval 0.4.1 and development dependency tempfile 3.27.0, locked |

**Wide** has 4,096 files directly under one directory. **Deep** has 128 directories in a single chain including the root, each with 32 files. Child directories are named `z`, sorting after the files. Both trees have their first matching file at depth 1. Deep reaches file depth 128.

Files are numbered from zero in each directory. Every fourth index has extension `.rs`, the rest `.txt`. Every eighth index holds one byte. All other files are empty. Each shape therefore contains 1,024 Rust files, 512 nonempty files and 512 logical bytes.

| Shape | Query | Result | Listings | Metadata reads | Peak entries | Median ms |
|---|---|---:|---:|---:|---:|---:|
| Wide | `count(/directory/file)` | 4,096 | 1 | 0 | 4,097 | 2.511 |
| Wide | `count(//file[@extension='rs'])` | 1,024 | 1 | 0 | 4,097 | 3.113 |
| Wide | `count(//file[@extension='rs'][@size > 0])` | 512 | 1 | 1,024 | 4,097 | 5.153 |
| Wide | `sum(//file/@size)` | 512 | 1 | 4,096 | 4,097 | 9.715 |
| Wide | `(//file)[1]` | `f0000.rs` | 1 | 0 | 4,097 | 2.783 |
| Deep | `count(/directory/file)` | 32 | 1 | 0 | 34 | 0.038 |
| Deep | `count(//file[@extension='rs'])` | 1,024 | 128 | 0 | 4,224 | 6.075 |
| Deep | `count(//file[@extension='rs'][@size > 0])` | 512 | 128 | 1,024 | 4,224 | 9.101 |
| Deep | `sum(//file/@size)` | 512 | 128 | 4,096 | 4,224 | 17.022 |
| Deep | `(//file)[1]` | `f0000.rs` | 128 | 0 | 4,224 | 6.294 |

A direct-child query on the deep tree retained only the root, 32 files and the next directory. Filtering by extension before checking size required metadata for just one quarter of the files. Selecting only the first file still traversed every directory. [XFS-007](issues/XFS-007.md) should compare any proposed early exit against the current behavior when a later directory is unreadable or a limit would be exceeded.

### Measurement method

Each expression was compiled once per shape. The harness ran three warm-up rounds and 21 measured rounds, rotating the order of the five queries. Each timed call created a fresh tree and included validation of the root, evaluation, owned result construction and tree teardown. Fixture creation, compilation, result assertions and disposal of the returned value were outside the timer. OS caches were left warm. These are local observations without a latency threshold or a cold-cache guarantee.

Listings and metadata reads count adapter requests that missed the cache. Metadata counts exclude root checks, directory revalidation and entry classification. The entry arena only grows during evaluation, so its final length excluding the synthetic document gives peak retained native entries. This excludes temporary directory buffers, attributes, evaluator node sets and owned result copies. No process memory or syscall counts were measured.

## Reproduction

Run from the checkout with the locked dependencies. The Windows checks require the installed GNU target. The commands use a separate temporary directory for the build and unpacked local package.

```sh
work_dir="$(mktemp -d)" || exit 1
export CARGO_TARGET_DIR="$work_dir/target"
cargo fmt --check
cargo test
cargo test --locked --release
cargo test --locked --test qualification -- --nocapture
cargo clippy --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps
cargo check --locked --target x86_64-pc-windows-gnu --all-targets
cargo clippy --target x86_64-pc-windows-gnu --all-targets -- -D warnings
cargo bench --locked --bench traversal
cargo package --locked --allow-dirty
cargo test --locked --release --manifest-path "$CARGO_TARGET_DIR/package/xpath-over-fs-0.1.0/Cargo.toml"
cargo clean --target-dir "$CARGO_TARGET_DIR"
rmdir "$work_dir"
unset CARGO_TARGET_DIR
```

## Module review

Native I/O, tree caching, attributes, compilation, profile validation, XPath adaptation and owned results have separate modules. The benchmark and qualification cases live outside production modules. All 18 hand-written Rust files were within the 400-line soft cap. The largest was [tests/evaluation.rs](../tests/evaluation.rs) at 395 lines. The largest production module was [src/tree.rs](../src/tree.rs) at 251 lines. No exceptions were needed.
