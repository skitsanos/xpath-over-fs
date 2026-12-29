# XPath over Filesystem

Query an existing directory tree from Rust using a [subset of XPath 1.0](docs/PRD.md#3-supported-xpath-expressions). By default the library reads directory listings and metadata without opening file contents. There is no import, XML serialization or persistent index.

Version 0.3.1 fixes [misleading reports from interrupted directory listings](docs/issues/XFS-028.md). Version 0.3.0 added partial results, name exclusions and support for a link supplied as the root, and installs only `xfsq`. See the [records](docs/PRD.md#review-follow-ups). [Phase 6](docs/phase-6.md) covers 0.2.2. Version 0.1.0 passed [local qualification on Apple Silicon macOS](docs/qualification-0.1.0.md). For local development, use a Cargo path dependency pointing to this checkout.

## Run from the shell

Install `xfsq` from the checkout. With one argument, it searches the current directory.

```sh
cargo install --locked --path .
xfsq "//file[@extension='rs']"
xfsq src 'sum(//file/@size)'
xfsq --exclude target --exclude .git "//file[@size=0]"
```

To run it without installing, use Cargo.

```sh
cargo run --quiet --locked -- . "//file[@extension='rs'][@size > 0]"
cargo run --quiet --locked -- --max-depth 1 . 'count(/directory/file)'
```

The command accepts an optional root and a quoted XPath expression. It prints absolute entry paths by default. Entries it cannot read are reported on standard error and the remaining results are printed with exit code 1. Use `--strict` to print nothing in that case. Use `-0` for NUL-terminated paths in pipelines. The CLI always uses the metadata-only API. See the [command guide](docs/cli.md) for installation, limits, output formats and exit codes.

## Use the Rust library

```rust
use xpath_over_fs::{CompiledQuery, QueryLimits, QueryValue, ResultNode};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let query = CompiledQuery::compile("//file[@extension='rs'][@size > 0]")?;
    let limits = QueryLimits {
        max_depth: Some(32),
        max_entries: Some(100_000),
    };
    let (result, stats) = query.evaluate_with_stats(".", limits)?;
    if let QueryValue::Nodes(nodes) = result {
        for node in nodes {
            if let ResultNode::Entry(entry) = node {
                println!("{}", entry.path.display());
            }
        }
    }
    eprintln!("{} directory listings", stats.directory_reads);
    Ok(())
}
```

Compile once and reuse the expression across roots. Each evaluation starts with a fresh view of the root. Use `evaluate(root)` for unlimited traversal, `evaluate_with_limits(root, limits)` to bound discovery, or `evaluate_with_stats(root, limits)` to also receive traversal counters. Use `evaluate_with_options(root, &options)` to exclude names or continue past unreadable entries. Owned results outlive the query and its traversal state.

## Reading a query

- `/` selects the synthetic document. `/directory` is the supplied root. Its `@path` is `.` and its depth is zero.
- `/directory/*` selects immediate entries. `//directory` includes the root. The other entry kinds are `file`, `symlink` and `other`. Hidden and ignored entries participate.
- `//directory[file[@name='Cargo.toml']]` finds directories containing a manifest. `//file[1]` selects the first file per parent. `(//file)[1]` returns one file across the full tree.
- Entry results hold native absolute paths. `@path` is root-relative with slash separators. See the [nine filesystem attributes](docs/PRD.md#filesystem-attributes). Use `@name` for a filename. The string value of an entry or the document is empty.
- `sum(//file/@size)` returns a number. Other queries can return a string, boolean or ordered node collection. Attribute nodes retain the owner, name and value.

## Experimental content search

Enable the Cargo feature `content` and use `ContentQuery` with an explicit per-file byte limit for queries such as `//file[@extension='rs'][fs:contains(., 'TODO')]`. The content predicate must come last. Metadata filters narrow the candidates before any content is opened. `CompiledQuery` remains metadata-only even with this feature enabled.

See the [example, binary policy and reader comparison](docs/content-xfs-008.md).

## Boundaries and errors

Invalid syntax and unsupported features fail during compilation, before root access. An empty node collection is a successful result. Limit and XPath evaluation errors return no partial results. By default, neither do I/O and encoding errors. With `ErrorPolicy::Skip`, the default in `xfsq`, those below the root are listed in `Evaluation::skipped` instead. A skipped directory then has no children and a skipped attribute is absent, so `//directory[not(*)]` also selects unreadable directories. A missing optional timestamp contributes no attribute.

Document order follows native filename order among siblings. The generic evaluator caches listings and metadata for one evaluation. It follows a link supplied as the root and no others. Concurrent filesystem changes can affect unvisited entries. The root provides a navigation boundary with no protection against concurrent path replacement.

Every child in a listing counts toward discovery limits, including entries that fail a predicate. Excluded names do not. Limits are inclusive and count the root once. A query that needs another entry beyond a limit fails. The generic evaluator can retain the whole tree. Discovery limits do not bound intermediate XPath collections or process memory. [Specialized plans](docs/phase-6.md#query-plans) reduce work for selected ancestor, sibling and size expressions.

Selected file counts, first-file queries and existence tests use [streaming traversal](docs/optimization-xfs-007.md). Use `boolean(//file)` when you only need to know whether a file exists. It can stop after the first match in document order. Both positional queries still check later directories for errors. To compare behavior and costs, call `evaluate_reference_with_stats(root, limits)` to force generic evaluation.

See the [reference tree](docs/reference-tree.md), [benchmark comparison](docs/optimization-xfs-007.md#benchmark-comparison) and [implementation ledger](docs/PRD.md#5-implementation-phases-and-issue-ledger).
