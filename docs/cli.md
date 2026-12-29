# Query the filesystem from a shell

Run one [filesystem XPath](PRD.md#3-supported-xpath-expressions) expression against a directory. The command uses the library's metadata-only `CompiledQuery` API, including when built with the experimental `content` feature. It has no content-search switch. Files and symlinks remain leaves.

## Quick start

From the checkout, run the command directly through Cargo.

```sh
cargo run --quiet --locked -- . "//file[@extension='rs']"
```

For repeated use, install both commands from the checkout into Cargo's bin directory.

```sh
cargo install --locked --path .
xfsq --help
xfsq --version
xfsq "//file[@extension='rs']"
xfsq src 'sum(//file/@size)'
```

With a single expression, `xfsq` uses the process working directory as `.`. Use `xfsq -- '-2'` for a single expression beginning with a dash. The longer command requires both arguments and remains the default for `cargo run`. To try the shorter command without installing it, use `cargo run --quiet --locked --bin xfsq -- '//file'`.

The following examples use shell quoting for Bash and Zsh. Supply the entire XPath as a single argument. Quote the root if it contains spaces.

```sh
# List nonempty Rust files anywhere under the current directory.
xpath-over-fs . "//file[@extension='rs'][@size > 0]"

# Count files directly under the supplied directory.
xpath-over-fs --max-depth 1 . 'count(/directory/file)'

# Print each Rust file's path and size attribute.
xpath-over-fs . "//file[@extension='rs']/@size"

# Select the first file per parent, then the first file overall.
xpath-over-fs . '//file[1]'
xpath-over-fs . '(//file)[1]'

# Check for a file with a bounded traversal.
xpath-over-fs --max-depth=8 --max-entries=50000 . 'boolean(//file)'
```

## Arguments and limits

```text
xfsq [OPTIONS] [--] [ROOT] XPATH
xpath-over-fs [OPTIONS] [--] ROOT XPATH
```

Supply options before `ROOT`. Use `--` before a root starting with a dash, for example `xpath-over-fs -- -data '//file'`. The root is a native path. The expression must be Unicode. The query compiler checks all branches before accessing the root.

| Option | Effect |
|---|---|
| `--max-depth N` | Maximum discovered depth. The supplied directory has depth 0. |
| `--max-entries N` | Maximum number of discovered entries. The supplied directory counts once. |
| `-0`, `--null` | Write NUL-terminated entry paths for automation. |
| `-h`, `--help` | Show usage and exit. |
| `-V`, `--version` | Show the package version and exit. |

Limits are optional, inclusive, nonnegative decimal integers. Both accept `--name=N`. A directory listing counts every child, including nonmatches. The synthetic document and attributes cost no entries. Exceeding a limit fails the query. On the [reference tree](reference-tree.md), `--max-depth 3 --max-entries 12` permits `//file`. Reducing either bound by one fails with status 3.

Discovery limits do not cap evaluator memory or output size. The [parser complexity guard](PRD.md#3-supported-xpath-expressions) rejects deeply nested or long chained expressions before opening the root, with exit 2. Its weighted limit of 256 in `xpath-eval` 0.4.1 is independent of `--max-depth` and `--max-entries`. For example, 31 pairs of parentheses around `1` parse successfully and 32 exceed the budget.

## Output

Standard output contains only results, help or version information. The default format uses one UTF-8 line per item in library order. Each line ends with LF. With the reference fixture rooted at `/tmp/data`, these are representative records.

| Result | Format | Example |
|---|---|---|
| Entry | Absolute native path | `/tmp/data/src/main.rs` |
| Document | Fixed marker | `#document` |
| Attribute | Owner path, `@name`, value separated by literal tabs | `/tmp/data/src/main.rs<TAB>@size<TAB>5` |
| Boolean | Lowercase truth value | `false` |
| Number | Decimal value with both signed zeros printed as `0`, or `NaN`, `Infinity`, `-Infinity` | `7` |
| String | Escaped string without surrounding quotes | `main` |
| Empty node set | Zero bytes | No records |

An empty string produces one blank line. The query `//file/@path` returns attribute records whose owners have absolute paths and whose values are root-relative. A union can mix the document, entries and attributes.

Backslash, LF, CR and tab in names or values print as `\\`, `\n`, `\r` and `\t`. Other controls and Unicode line separators print as `\u{hex}`. Undecodable Unix filename bytes print as `\xHH`, and unpaired Windows UTF-16 units as `\u{hex}`. Asking XPath to convert an unencodable name to a string, for example with `@name`, can still fail with an encoding error.

### Passing paths to other commands

Use `--null` for entry selections. Each absolute path ends with a zero byte, preserving spaces, newlines and backslashes. On Unix this preserves the original bytes, including invalid UTF-8. On other platforms paths must be representable as Unicode and are written in UTF-8. An empty node set succeeds. Scalars and any result containing a document or attribute are rejected before the first path is written.

```sh
# Bash or Zsh. Keep the query's exit status visible if it fails.
set -o pipefail
xpath-over-fs -0 . "//file[@extension='rs']" |
  while IFS= read -r -d '' file; do
    printf '%q\n' "$file"
  done
```

## Exit status

| Code | Meaning |
|---|---|
| 0 | Success, including zero matches, `false`, zero, an empty string, help or version |
| 1 | Failed filesystem access, encoding or evaluation error, or failed output write |
| 2 | Invalid arguments, invalid or unsupported XPath, or incompatible `--null` result |
| 3 | Depth or entry limit exceeded |

Diagnostics use the invoked command name and one line on standard error. Control characters and Unicode line separators are escaped, for example `\u{1b}` for ESC. Syntax offsets count UTF-8 bytes from zero in the original expression. The command finishes evaluation and checks output compatibility before writing results. A failed query produces no standard output, even after earlier matches. A failing pipe or output device can already have received bytes. Check the exit status before consuming a saved result.

## Verification

The [subprocess tests](../tests/cli.rs) read the valid and rejected query tables directly from the reference document. Run them with the [output unit tests](../src/bin/common/output.rs) using the following command.

```sh
cargo test --locked --bin xfsq --bin xpath-over-fs --test cli -- --nocapture
```
