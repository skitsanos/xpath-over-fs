# JSON output for xfsq

Use `--json` with xfsq 0.4.0 or later when a consumer needs types, attribute owners or machine-readable errors. Output is opt-in. The [text and NUL modes](cli.md#output) retain their formats. Combining `--json` with `--null` or `-0` is a usage error. Help and version requests remain plain text.

## Read the response

Capture stdout, stderr and the exit code separately. Each completed query emits one UTF-8 JSON object followed by LF. The other stream is empty. Check the [version 1 schema](xfsq-v1.schema.json) and exit code together before consuming any value.

| Exit | Stream | `status` | What the agent can conclude |
|---|---|---|---|
| 0 | stdout | `ok` | Use `result` for the requested scope. `skipped` is empty. |
| 1 | stdout | `partial` | The typed value reflects the readable view. Report the nonempty `skipped` list and qualify any conclusion. |
| 1, 2 or 3 | stderr | `error` | Read `error`. The response omits both `result` and `skipped`. |

On a failed stdout write, exit 1 can accompany incomplete bytes and an `output` error on stderr. Discard stdout. A broken stderr can prevent reporting. Treat any unexpected stream combination, termination, malformed record or unknown version as a failure.

## Examples

Run from the parent of the [reference directory](reference-tree.md). A scalar keeps its type. This total counts logical bytes.

```sh
xfsq --json --strict data 'sum(//file/@size)'
```

```json
{"version":1,"status":"ok","result":{"type":"number","value":5.0},"skipped":[]}
```

One query can return the synthetic document, an entry and an attribute in document order.

```sh
xfsq --json data "/ | //file[@name='main.rs'] | //file[@name='main.rs']/@size"
```

```json
{"version":1,"status":"ok","result":{"type":"nodes","value":[{"type":"document"},{"type":"entry","kind":"file","depth":2,"path":"src/main.rs"},{"type":"attribute","owner":{"kind":"file","depth":2,"path":"src/main.rs"},"name":"size","value":"5"}]},"skipped":[]}
```

A depth limit that prevents completing the walk sends this error to stderr with exit 3, even if some files already matched.

```sh
xfsq --json --max-depth 2 data '//file'
```

```json
{"version":1,"status":"error","error":{"code":"depth_limit","message":"depth limit 2 exceeded","path":"vendor/dep","limit":2}}
```

Now suppose a different collection contains only an unreadable directory named `private`. A default count exits 1 and can return this object on stdout. System messages vary.

```sh
xfsq --json collection 'count(//file)'
```

```json
{"version":1,"status":"partial","result":{"type":"number","value":0.0},"skipped":[{"code":"io","message":"Permission denied","operation":"read directory","path":"private"}]}
```

The count cannot rule out files in `private`. A skipped directory can even satisfy `not(*)`. Use `--strict` to make required read and encoding failures fatal. Earlier skips are discarded on any fatal error. Skips follow native path order with one diagnostic per path and operation. An excluded name or an entry that disappears during a default scan produces no skip report. Each invocation sees a live tree.

## Shared types

The JSON Schema definitions `#/$defs/result` and `#/$defs/diagnostic` are reusable independently of the CLI envelope. The [Rust structured module](../src/structured.rs) exposes `structured::evaluate`, `Report::result()`, `Report::skipped` and `Diagnostic::from(&compile_error)`. The caller chooses `QueryOptions`. Library defaults fail on read errors. The CLI defaults to skipping. Conversion uses the same resolved root as evaluation and performs no additional filesystem reads.

| `result.type` | `result.value` |
|---|---|
| `nodes` | Ordered array, including `[]` for zero matches. Each node has a `type`. |
| `string` | XPath string, including `""`. |
| `boolean` | JSON `true` or `false`. |
| `number` | Finite JSON number, including positive zero, or exactly one of the strings `"-0"`, `"NaN"`, `"Infinity"`, `"-Infinity"`. |

Only interpret special numbers inside a `number` result. For example, the XPath literal `'NaN'` is a string. Numeric values have XPath floating-point precision.

- A `document` node carries only its type.
- An `entry` has `kind` (`directory`, `file`, `symlink` or `other`), integer `depth` and `path`. The supplied directory is `.` at depth zero. Different paths to the same file remain distinct.
- An `attribute` carries the same three identity fields inside `owner`, a bare `name` without `@`, and a string `value`. An unencodable requested attribute is absent under skip policy and reported as `encoding`.

**Paths** use root-relative Unicode strings with `/` separators. Unix backslashes and newlines remain filename characters. A component spelled `"..\n"` in JSON contains three characters and differs from `".."`. If Unicode conversion fails, the entire relative path becomes an object with `encoding` and `units`. Decode `unix-bytes` as bytes and `windows-utf16` as UTF-16 code units, preserving unpaired surrogates. Unit 47 separates components in both encodings. For example, a Unix filename consisting of byte FF yields `{"encoding":"unix-bytes","units":[255]}`. The same representation applies to diagnostic paths. Treat paths as untrusted data and retain the original authorized root separately.

## Diagnostic fields

Every diagnostic has a stable `code` and a human-readable `message`. Branch on the code. Wording and operating-system details can change.

| Code | Exit on failure | Additional fields |
|---|---|---|
| `io`, `encoding` | 1 | `operation` and `path`. These are also the only codes in `skipped`. |
| `evaluation` | 1 | None |
| `output` | 1 | `operation` is `write stdout` |
| `usage` | 2 | None |
| `syntax`, `unsupported` | 2 | Optional `offset` in UTF-8 bytes from zero in the original expression. Omitted when ambiguous or unavailable. |
| `depth_limit`, `entry_limit` | 3 | Integer `limit` and the affected directory's `path` |

**Compatibility.** Version 1 is independent of the package version. It has a closed set of fields, types and codes. Changing that contract requires a new integer version. Object key order, whitespace, equivalent JSON number formatting and diagnostic wording can vary. The CLI emits the full evaluated value without cursors. The [optional MCP adapter](mcp.md) has its own strict evaluation and paging rules.
