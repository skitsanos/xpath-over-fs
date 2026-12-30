# XPath over Filesystem

Query an existing directory tree from Rust using a [subset of XPath 1.0](docs/PRD.md#3-supported-xpath-expressions). By default the library reads directory listings and metadata without opening file contents. There is no import, XML serialization or persistent index.

The [0.6.2 source tree](docs/qualification-0.6.2.md) short-circuits grouped existence tests, avoids repeated work on filtered siblings and retains only candidate files for extension-based size totals. The [optional local MCP server](docs/mcp.md) checks continuation storage before transfer and preserves XPath errors under tight reply limits. The server shares the CLI’s [opt-in JSON output](docs/json.md) with a [versioned schema](docs/xfsq-v1.schema.json) for results, skipped entries and errors. See the [implementation ledger](docs/PRD.md#5-implementation-phases-and-issue-ledger) for earlier releases. For local development, use a Cargo path dependency pointing to this checkout.

Download [prebuilt binaries and SHA-256 checksums](https://github.com/skitsanos/xpath-over-fs/releases/latest) for Linux, macOS and Windows. Extract the archive and add its directory to `PATH` to use `xfsq`. See the [release guide](docs/releases.md) for verification, rehearsals and publishing.

## Run from the shell

Install `xfsq` from the checkout. With one argument, it searches the current directory.

```sh
cargo install --locked --path .
xfsq "//file[@extension='rs']"
xfsq src 'sum(//file/@size)'
xfsq --exclude target --exclude .git "//file[@size=0]"
xfsq --json --strict src 'count(//file)'
```

To run it without installing, use Cargo.

```sh
cargo run --quiet --locked -- . "//file[@extension='rs'][@size > 0]"
cargo run --quiet --locked -- --max-depth 1 . 'count(/directory/file)'
```

The command accepts an optional root and a quoted XPath expression. It prints absolute entry paths by default. Use `-0` for NUL-terminated paths or `--json` for typed results and relative paths. Skipped entries cause exit 1. Text and NUL modes report them on stderr. JSON includes them with the partial result on stdout. Use `--strict` to fail without results in that case. The CLI always uses the metadata-only API. See the [command guide](docs/cli.md) for installation, limits, output formats and exit codes.

## Query folders with an agent

Find folders with annual reports, add up the sizes of photos or locate empty archive folders. The [agent guide](docs/agent-guide.md) walks through one query and shows how to handle partial answers. The [query cookbook](skills/xfsq/references/cookbook.md) includes expected results for everyday folders and software projects. The [reusable xfsq skill](skills/xfsq/SKILL.md) works with the installed command and bundles the cookbook.

For a compatible local MCP host, install both binaries with `cargo install --locked --features mcp --path .`. Configure approved folders with [workspace IDs and limits](docs/mcp.md#workspaces-and-isolation). See the [agent benchmarks](docs/agent-qualification.md) for when a query saves calls or reduces output.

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
