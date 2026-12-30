# Query the filesystem from a shell

Run one [filesystem XPath](PRD.md#3-supported-xpath-expressions) expression against a directory. The command uses the library's metadata-only `CompiledQuery` API, including when built with the experimental `content` feature. It has no content-search switch. Files and links below the root remain leaves.

Agents with shell access can use the [CLI guide for agents](agent-guide.md). Hosts that need to restrict access to configured folders can launch the [optional MCP server](mcp.md).

## Quick start

From the checkout, run the command directly through Cargo.

```sh
cargo run --quiet --locked -- . "//file[@extension='rs']"
```

For repeated use, install `xfsq` from the checkout into Cargo's bin directory.

```sh
cargo install --locked --path .
xfsq --help
xfsq --version
xfsq "//file[@extension='rs']"
xfsq src 'sum(//file/@size)'
```

With a single expression, `xfsq` uses the process working directory as `.`. Use `xfsq -- '-2'` for a single expression beginning with a dash.

The following examples use shell quoting for Bash and Zsh. Supply the entire XPath as a single argument. Quote the root if it contains spaces.

```sh
# List nonempty Rust files anywhere under the current directory.
xfsq . "//file[@extension='rs'][@size > 0]"

# Count files directly under the supplied directory.
xfsq --max-depth 1 . 'count(/directory/file)'

# Print each Rust file's path and size attribute.
xfsq . "//file[@extension='rs']/@size"

# Select the first file per parent, then the first file overall.
xfsq . '//file[1]'
xfsq . '(//file)[1]'

# Check for a file with a bounded traversal.
xfsq --max-depth=8 --max-entries=50000 . 'boolean(//file)'

# List empty files outside dependency and Git folders.
xfsq --exclude node_modules --exclude .git . '//file[@size=0]'
```

## Agent workflows

See the [agent guide](agent-guide.md) for a one-call example, safe argument passing and decisions on incomplete results. The [query cookbook](../skills/xfsq/references/cookbook.md) pairs each command with its expected output. Copy the full [xfsq skill](../skills/xfsq/SKILL.md) directory to reuse these recipes with a shell-capable agent.

## Arguments and limits

```text
xfsq [OPTIONS] [--] [ROOT] XPATH
```

Supply options before `ROOT`. Use `--` before a root starting with a dash, for example `xfsq -- -data '//file'`. The root is a native path to a directory or to a link that leads to one. Output keeps the link's spelling. Links found below the root are never followed. The expression must be Unicode. The query compiler checks all branches before accessing the root.

| Option | Effect |
|---|---|
| `--max-depth N` | Maximum discovered depth. The supplied directory has depth 0. |
| `--max-entries N` | Maximum number of discovered entries. The supplied directory counts once. |
| `--exclude NAME` | Leave out every entry with this exact name, along with everything below it. Repeat for more names. |
| `--strict` | Print no results if anything the query needs cannot be read. |
| `--json` | Emit a [versioned JSON response](json.md) with typed values, relative paths and diagnostics. Incompatible with `--null`. |
| `-0`, `--null` | Write NUL-terminated entry paths for automation. |
| `-h`, `--help` | Show usage and exit. |
| `-V`, `--version` | Show the package version and exit. |

Limits are optional, inclusive, nonnegative decimal integers. Options with a value also accept `--name=VALUE`. Both `--exclude NAME` and `--exclude=NAME` preserve native filename units, including non-Unicode names. Place `--json` on either side of the exclusion to receive JSON diagnostics. A directory listing counts every child, including nonmatches. The synthetic document and attributes cost no entries. Exceeding a limit fails the query. On the [reference tree](reference-tree.md), `--max-depth 3 --max-entries 12` permits `//file`. Reducing either bound by one fails with status 3.

`--exclude` compares whole filenames of any kind at every depth. It is case-sensitive and has no wildcards, and an empty name or a path is a usage error. The supplied root is always kept. The query cannot see excluded entries, so `//directory[not(*)]` also selects a directory holding nothing else. They are never read and use no entry budget.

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

Backslash, LF, CR and tab in names or values print as `\\`, `\n`, `\r` and `\t`. Other controls and Unicode line separators print as `\u{hex}`. Undecodable Unix filename bytes print as `\xHH`, and unpaired Windows UTF-16 units as `\u{hex}`. An attribute that needs an unencodable name, such as `@name`, is [skipped and reported](#unreadable-entries).

### JSON for programs

Run `xfsq --json --strict data 'sum(//file/@size)'` from the parent of the reference tree. The command exits 0 and prints one object on stdout.

```json
{"version":1,"status":"ok","result":{"type":"number","value":5.0},"skipped":[]}
```

In default skip mode, exit 1 with `status: "partial"` means stdout contains the typed result and a nonempty `skipped` array. Fatal failures emit a single `status: "error"` object on stderr. Check both streams and the exit code. See the [JSON guide](json.md) for examples, failed writes, special numbers and native path encoding, and the [schema](xfsq-v1.schema.json) for validation.

### Passing paths to other commands

Use `--null` for entry selections. Each absolute path ends with a zero byte, preserving spaces, newlines and backslashes. On Unix this preserves the original bytes, including invalid UTF-8. On other platforms paths must be representable as Unicode and are written in UTF-8. An empty node set succeeds. Scalars and any result containing a document or attribute are rejected before the first path is written.

```sh
# Bash or Zsh. Keep the query's exit status visible if it fails.
set -o pipefail
xfsq -0 . "//file[@extension='rs']" |
  while IFS= read -r -d '' file; do
    printf '%q\n' "$file"
  done
```

## Unreadable entries

By default, an unreadable directory or attribute below the root does not stop the query. Text and NUL modes print the remaining results and one line per problem on stderr in path order. JSON carries the same reports in `skipped`. All three modes exit 1.

```text
xfsq: skipped: read directory "/srv/data/private": Permission denied (os error 13)
```

A skipped directory has no children and a skipped attribute is absent. If a listing fails partway through, the query discards its entries and their diagnostics together. It reports the directory failure and keeps reports from earlier directories. If a listed entry disappears, the query treats its missing children or metadata the same way without a report. Only entries the query needs are read, so an unreadable directory outside its reach is never mentioned.

Counts and sums cover what could be read. Queries that test for absence can select a skipped entry. For example, `//directory[not(*)]` selects an unreadable directory. Use `--strict` when a partial answer would mislead. It stops at the first problem, including a deleted entry, and prints no results.

The CLI must establish that the root exists and is a directory. Missing roots, files supplied as roots and failures to read the root's required metadata are fatal under both policies. Exceeded limits and XPath evaluation errors are also fatal.

A successful `true()`, `/directory/@name` or `count(/directory)` does not prove that the root can be listed. These expressions need no children. If listing the same root is denied, `count(//file)` fails even without `--strict`. With `--json`, expect exit 1, empty stdout and an `io` diagnostic on stderr with operation `read directory` and path `.`.

An existence test can stop at a directory before reading its children. For example, `boolean(//directory[@name='reports'])` can establish that a folder exists without listing it. Testing for a PDF inside it requires the listing. Earlier subtrees may still require access.

## Exit status

| Code | Meaning |
|---|---|
| 0 | Success, including zero matches, `false`, zero, an empty string, help or version |
| 1 | Results without the entries reported as skipped, failed access to the root, evaluation error, or failed output write. With `--strict`, any failed filesystem access or encoding error |
| 2 | Invalid arguments, invalid or unsupported XPath, incompatible `--null` result or conflicting output modes |
| 3 | Depth or entry limit exceeded |

In text and NUL modes each diagnostic is one line on standard error starting with `xfsq:`. Control characters and Unicode line separators are escaped, for example `\u{1b}` for ESC. Syntax offsets count UTF-8 bytes from zero in the original expression. The command finishes evaluation and checks output compatibility before writing results. Only a query with skipped entries exits with a nonzero status after printing results. Any other failed query produces no standard output, even after earlier matches. A failing pipe or output device can already have received bytes. Check the exit status before consuming a saved result.

## Verification

The [subprocess tests](../tests/cli.rs) read the valid and rejected query tables directly from the reference document. Run them with the [output unit tests](../src/bin/xfsq/output.rs) using the following command.

```sh
cargo test --locked --bin xfsq --test cli -- --nocapture
```
