# Opt-in content search

**[XFS-008](issues/XFS-008.md) · 2026-12-29 UTC · macOS arm64**

**Decision.** Keep the bounded literal reader behind an experimental opt-in. The [paired measurements](#reader-comparison) favored it for early hits on long lines and matches spanning buffers. The line-oriented library was faster on full scans. Keep it as a benchmark dependency and reconsider it for line numbers, context or regex search.

## Enable the experiment

Add `features = ["content"]` to the local Cargo dependency. For a checkout beside the consuming project, use the following entry.

```toml
[dependencies]
xpath-over-fs = { path = "../xpath-over-fs", features = ["content"] }
```

This example searches up to 1 MiB per selected file. Use an earlier size predicate if large files should be excluded before opening.

```rust
use xpath_over_fs::{ContentQuery, QueryLimits};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let query = ContentQuery::compile(
        "//file[@extension='rs'][@size <= 1048576][fs:contains(., 'TODO')]"
    )?;
    let limits = QueryLimits { max_depth: Some(32), max_entries: Some(100_000) };
    let (matches, stats) = query.evaluate_with_stats(".", limits, 1_048_576)?;
    println!("{matches:?}");
    eprintln!("{} opens, {} bytes", stats.content_opens, stats.bytes_read);
    Ok(())
}
```

## Experiment contract

The default build and `CompiledQuery` remain metadata-only. The experimental Cargo feature `content` makes a separate `ContentQuery` available. Callers must also choose that type and pass an explicit per-file byte limit at evaluation. Existing expressions keep their ordinary XPath meaning, including the empty string value of files. A metadata-only expression on either API opens zero files.

### Signature and evaluation order

`fs:contains(., 'literal') → boolean` tests the context file. The experimental profile reserves the case-sensitive prefix `fs` for this function only. It has no configurable namespace bindings or aliases. The literal is a nonempty string of at most 8,192 UTF-8 bytes with no NUL, CR or LF. Either XPath quote style works. The first argument must parse as the context step `self::node()`.

Exactly one call is allowed as the entire last predicate of a location path ending in a child or descendant `file` step. For example, `//file[@extension='rs'][fs:contains(., 'TODO')]` selects Rust files before reading content. Other placements, dynamic arguments, prefixed node tests and unknown functions fail at compilation. This restriction permits a two-stage implementation without changing XPath versions or exposing file data through attributes.

First evaluate the remaining path with normal discovery limits. Then test its distinct files in document order. Return the ordered subsequence of matching owned entries. Earlier traversal failures precede content access. Stop on the first content error and discard provisional matches. A positive match stops searching that file. Subsequent files still participate.

### Input and failure policy

- Only regular files qualify. Reject links and special files on revalidation, open without following a final link and verify the opened handle. Concurrent replacement of an ancestor remains outside the library's isolation guarantees.
- Compare the UTF-8 bytes of the literal exactly, without case folding, normalization, regex interpretation, BOM removal or transcoding. Invalid UTF-8 elsewhere is allowed. A NUL in the first 8,192 bytes marks a binary file and excludes it, even if a match precedes that NUL. Later NULs are ordinary bytes. This heuristic does not guarantee text input.
- Check the advertised size before opening and again on the handle. A size greater than the caller's limit is an error, never a truncated negative result. Zero permits only empty files. Bound reads by the approved handle length. Report premature EOF when encountered. No snapshot is promised. The cap applies independently per file. Use the entry limit to bound candidate count.
- Count successful content opens and bytes returned by file reads, including the binary probe and read-ahead. Replay the probe from memory. Count a binary skip once. Metadata probes are separate from content bytes. Permission denial, disappearance and read failures identify the operation and native path.

## Evaluator compatibility

The pinned `xpath-eval` 0.4.1 source reserves `EvaluationContext::functions` for XPath 2.0. Its XPath 1.0 dispatcher rejects prefixed functions. A [direct adapter test](../src/query/content.rs) confirms the unknown-function error independently of our profile validator. Switching the language version would require requalifying the profile.

The [syntax check](../src/query/content/syntax.rs) recognizes the terminal predicate in the parsed syntax tree and removes it before the standard validator checks every remaining branch. There is no expression rewriting by string substitution. The terminal restriction matters. Moving a content predicate past a subsequent `[1]`, for example, could change which file is selected. `//file[1][fs:contains(., 'TODO')]` is supported and searches only the first file per parent. The opposite order is rejected.

The [native opener](../src/native/content.rs) uses [O_NOFOLLOW](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/open.2.html) and nonblocking open on Unix, and [FILE_FLAG_OPEN_REPARSE_POINT](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew) on Windows. Other targets report unsupported content opens. The limit covers regular files with a meaningful reported size. Virtual files reporting zero length are treated as empty. A file can change between checks or during a read. Use a trusted tree. Hard links have separate identities and separate opens.

A successful evaluation returns `(QueryValue, ContentStats)`. The traversal counters exclude content revalidation. Oversized files produce `EvaluationError::ContentLimit` with the path, size and limit. Other content failures use `EvaluationError::Io`. Errors return neither results nor counters. The [bounded reader](../src/query/content/reader.rs) uses an 8 KiB probe and a 16 KiB search buffer with up to 8,191 bytes of overlap. Its buffer size is independent of line length. The metadata stage can still materialize the full candidate set.

## Reader comparison

The [harness](../benches/content.rs) compared the same reader used by `ContentQuery` with [grep-searcher 0.1.18](https://docs.rs/grep-searcher/0.1.18/grep_searcher/struct.Searcher.html#method.search_reader) and `grep-regex` 0.1.15 in fixed-string mode. Both searched for `TODO` and stopped on the first match per file. The line search used a byte sink, disabled line counting and BOM sniffing, and reused the compiled matcher and searcher. Both engines used the same probe and byte cap.

Results below give totals per pass across all files in each case. Each time is the median in milliseconds. Opens and ordered matches agreed in every pair. The [raw TSV](benchmarks/xfs-008-macos-arm64.tsv) also records file size, binary skips, minima and maxima.

| Workload | Opens | Matches | Bounded bytes | Line bytes | Bounded ms | Line ms |
|---|---:|---:|---:|---:|---:|---:|
| Small | 256 | 128 | 524,288 | 524,288 | 2.310 | 2.303 |
| Filtered | 64 | 32 | 131,072 | 131,072 | 0.575 | 0.571 |
| Early | 16 | 16 | 131,072 | 131,072 | 0.150 | 0.150 |
| Boundary | 16 | 16 | 262,144 | 1,179,136 | 0.163 | 0.192 |
| Late | 16 | 16 | 4,194,304 | 4,194,304 | 0.515 | 0.361 |
| Miss | 16 | 0 | 4,194,304 | 4,194,304 | 0.515 | 0.360 |
| LongLine | 16 | 16 | 131,072 | 4,194,304 | 0.151 | 0.332 |
| Binary | 16 | 0 | 131,072 | 131,072 | 0.139 | 0.140 |

- **Small and Filtered** used 256 files of 2 KiB each. Every fourth file had extension `rs`, and half the files of each group matched. Filtering by extension reduced opens and bytes by 75%. On the [reference fixture](reference-tree.md), filtering reduced opens from seven to four. Both queries read five bytes and found only `src/main.rs` because the other files were empty.
- **Early, Boundary, Late and Miss** used 16 files of 256 KiB with line breaks every 80 bytes. Hits started at byte offsets 4, 8,190 or 262,140. Miss had none. The bounded reader used about 22% of the line reader's bytes on the boundary case. The line reader took about 30% less time for both full scans.
- **LongLine** placed the early hit in a single unterminated line per 256 KiB file. The bounded reader consumed 8 KiB per file while the line reader consumed the full 256 KiB. **Binary** placed a NUL at offset 200 after the early hit. Both skipped all 16 files after probing.

### Method and verification

Apple M4 Pro, macOS 27.3.1, APFS, Rust 1.101.0. Each case used three warm-ups and 21 measured passes per engine, alternating execution order on warm caches. The timer covered opening known fixture files, probing, searching, collecting match indexes and closing. It excluded fixture creation, metadata selection, candidate revalidation, matcher setup and assertions. The harness independently ran the public API outside the timer, checked expected paths, opens and binary skips, and compared its measured bytes to the bounded benchmark. Byte counts describe data delivered by file reads. Timings are local reader comparisons and exclude end-to-end XPath costs.

Default builds passed 75 tests and content builds passed 88, each in debug and release. All 88 tests also passed against the unpacked local package in release mode. The usage example passed rustdoc testing. Cargo warned about missing license and project URL metadata. No publication occurred. The [integration tests](../tests/content.rs) cover opt-in behavior, regular-file selection, literals, limits, identities, order, split matches and binary detection. The host denied both a control open and the query on a mode-000 file. A FIFO, socket and links produced zero opens. Unit tests cover disappearance, final-link replacement, a short file and injected read failure. Formatting, Clippy and rustdoc passed. Windows GNU x86-64 passed compile and Clippy checks only. Linux and Windows runtime behavior remains unverified.

```sh
cargo fmt --check
cargo test --locked
cargo test --locked --release
cargo test --locked --all-features
cargo test --locked --release --all-features
cargo clippy --all-targets -- -D warnings
cargo clippy --all-targets --all-features -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --locked --all-features --no-deps
cargo bench --locked --features content --bench content
```
