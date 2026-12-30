# Reference tree and expected query results

This is the hand-checked baseline for [XFS-001](issues/XFS-001.md) and the [XPath profile](PRD.md#3-supported-xpath-expressions). Each query starts at the synthetic document node with a fresh session and no limits, unless a case says otherwise. These are expected results for future tests.

## Reference tree

Supply a directory named `data`. Only `src/main.rs` contains data, the five ASCII bytes `hello` with no newline. Every other file is empty. Include no extra entries, even hidden ones.

| Visit | Root-relative path | Kind | Depth | Bytes |
|---:|---|---|---:|---:|
| 1 | `.` | directory | 0 | — |
| 2 | `Cargo.toml` | file | 1 | 0 |
| 3 | `README.md` | file | 1 | 0 |
| 4 | `src` | directory | 1 | — |
| 5 | `src/lib.rs` | file | 2 | 0 |
| 6 | `src/main.rs` | file | 2 | 5 |
| 7 | `tests` | directory | 1 | — |
| 8 | `tests/foo.rs` | file | 2 | 0 |
| 9 | `vendor` | directory | 1 | — |
| 10 | `vendor/dep` | directory | 2 | — |
| 11 | `vendor/dep/Cargo.toml` | file | 3 | 0 |
| 12 | `vendor/dep/example.rs` | file | 3 | 0 |

Visit numbers describe depth-first entry order, independent of creation order. The document node precedes visit 1 and has no path. Attribute nodes do not count as visits.

## Expected results

Each list is in result order. Entry paths identify nodes of the kind shown above. `[]` means a successful empty node collection. Attribute results retain the indicated owner, attribute name and string value. Quoted scalars are strings.

### Product questions

| XPath | Type | Expected result |
|---|---|---|
| `//directory[file[@name='Cargo.toml'] and directory[@name='src'] and not(directory[@name='tests'])]` | Entries | `[]` |
| `//file[@extension='rs'][@size > 1048576]` | Entries | `[]` |
| `//directory[not(*)]` | Entries | `[]` |
| `//file[@extension='rs']/ancestor::directory[file[@name='Cargo.toml']][1]` | Entries | `.`, `vendor/dep` |
| `sum(//file/@size)` | Number | `5` |

The root project has `tests`. The nested project lacks `src`. Every directory has a child, and the largest file has five bytes. The two files under `src` and the file under `tests` all resolve to the root project. For `example.rs`, the nearer manifest belongs to `vendor/dep`. Identical ancestors appear only once.

### Navigation and identity

| XPath | Type | Expected result |
|---|---|---|
| `/`, `.` or `/directory/..` | Document node | One synthetic document node |
| `..` or `/directory/../..` | Nodes | `[]` |
| `/directory` | Entries | `.` |
| `/directory/*` or `directory/child::node()` | Entries | `Cargo.toml`, `README.md`, `src`, `tests`, `vendor` |
| `//directory` | Entries | `.`, `src`, `tests`, `vendor`, `vendor/dep` |
| `//file` | Entries | `Cargo.toml`, `README.md`, `src/lib.rs`, `src/main.rs`, `tests/foo.rs`, `vendor/dep/Cargo.toml`, `vendor/dep/example.rs` |
| `//directory[file[@name='Cargo.toml']]` | Entries | `.`, `vendor/dep` |
| `//directory[not(file)]` | Entries | `vendor` |
| `//file/ancestor::directory[1]` | Entries | `.`, `src`, `tests`, `vendor/dep` |
| `//file[@name='main.rs']/preceding-sibling::file[1]` | Entries | `src/lib.rs` |
| `//file[@name='main.rs'] \| //file[@depth=2]` | Entries | `src/lib.rs`, `src/main.rs`, `tests/foo.rs` |
| `//file[@name='cargo.toml']`, `//symlink` or `//other` | Entries | `[]` |

### Positions and predicates

| XPath | Type | Expected result |
|---|---|---|
| `//file[1]` | Entries | `Cargo.toml`, `src/lib.rs`, `tests/foo.rs`, `vendor/dep/Cargo.toml` |
| `(//file)[1]` | Entries | `Cargo.toml` |
| `//file[@extension='rs'][last()]` | Entries | `src/main.rs`, `tests/foo.rs`, `vendor/dep/example.rs` |
| `/directory/directory[@name='src']/file` | Entries | `src/lib.rs`, `src/main.rs` |
| `//file[@extension='rs']` | Entries | `src/lib.rs`, `src/main.rs`, `tests/foo.rs`, `vendor/dep/example.rs` |
| `//file[@extension='rs'][@size > 0]` | Entries | `src/main.rs` |
| `//file[not(ancestor::directory[@name='vendor'])]` | Entries | `Cargo.toml`, `README.md`, `src/lib.rs`, `src/main.rs`, `tests/foo.rs` |

The five directories have 2, 2, 1, 0 and 2 direct files respectively. This gives seven files, four local first files and one global first file. Only `vendor` has children but no direct file.

### Attributes and scalars

| XPath | Type | Expected result |
|---|---|---|
| `//file/@path` | Attributes | Owners at visits 2, 3, 5, 6, 8, 11, 12, each with its exact path from the tree as the value |
| `/directory/@name` | Attribute | Owner `.`, name `name`, value `"data"` |
| `/directory/@path` | Attribute | Owner `.`, name `path`, value `"."` |
| `//file[@name='main.rs']/@size` | Attribute | Owner `src/main.rs`, name `size`, value `"5"` |
| `//directory/@size` or `//file[not(@extension)]` | Nodes | `[]` |
| `count(//file)` | Number | `7` |
| `boolean(//directory[not(*)])` | Boolean | `false` |
| `string(.)` or `string(//file[@name='main.rs'])` | String | `""` |
| `string(//file[@name='main.rs']/@stem)` | String | `"main"` |

## Expected I/O

Count directory enumerations and explicit size requests at the adapter boundary for each fresh reference evaluation. Exclude root validation and entry classification from these counters. No query opens file contents. These counts describe the reference evaluator, independent of operating-system calls.

| XPath | Directories enumerated | Sizes requested |
|---|---|---|
| `/directory/directory[@name='src']/file` | 2, only `.` and `src` | 0 |
| `//file[@extension='rs']` | All 5 | 0 |
| `//file[@extension='rs'][@size > 0]` | All 5 | 4, visits 5, 6, 8, 12 |
| `//file[@extension='rs'][@size > 1048576]` | All 5 | 4, the same visits |
| `sum(//file/@size)` | All 5 | 7, one per file |
| `boolean(//directory)` or `not(//directory)` | None, the supplied directory matches at depth 0 | 0 |
| `boolean(//directory[@name='src'])` | Only the supplied directory | 0 |
| `//file[1]` or `(//file)[1]` | All 5 | 0 |
| `//file[not(ancestor::directory[@name='vendor'])]` | All 5, including both vendor directories | 0 |

No timestamp values are needed for these queries. A complete walk visits 12 entries at a maximum depth of 3. For `//file`, a visit limit of 12 or depth limit of 3 succeeds. Test each independently. Lowering either by one must produce a limit error with no partial result.

## Isolated cases

Start each row with a separate empty root unless specified. Paths are relative to that root. Treat platform-dependent cases as skipped with a reason when the host cannot represent them.

| Setup | XPath | Expected result |
|---|---|---|
| No entries | `//directory[not(*)]` | Directory `.` |
| Root contains `Cargo.toml` and empty `src` only | First [product query](#product-questions) | Directory `.` |
| Files `a.rs` and `b.rs` of 1,048,576 and 1,048,577 bytes respectively | `//file[@extension='rs'][@size > 1048576]` | File `b.rs` only |
| File `2026 report.pdf` | `//file[@name='2026 report.pdf']` | File `2026 report.pdf` |
| Files `.env`, `.gitignore` and `ignored.log`. The ignore rule names `ignored.log` | `//file` | Files `.env`, `.gitignore`, `ignored.log` in order |
| Files `.env`, `archive.tar.gz` and `plain` | `//file[not(@extension)]` | Files `.env`, `plain` |
| File `trailing.` on a supporting host | `//file/@extension` | One attribute owned by `trailing.` with value `""` |
| Files `locked` and `writable` with read-only flags true and false | `//file[@readonly]` and `//file[@readonly='true']` | First returns both files in that order. Second returns only `locked` |
| File `a` with creation time explicitly unavailable | `//file/@created` | Empty node collection |
| Empty file `archive.tar.gz` with controlled metadata. Creation time unavailable, modification time 1.5 seconds before the epoch, read-only flag false | `//file/@*` | Eight attributes owned by `archive.tar.gz` in order, `depth="1"`, `extension="gz"`, `modified="-2"`, `name="archive.tar.gz"`, `path="archive.tar.gz"`, `readonly="false"`, `size="0"`, `stem="archive.tar"` |
| Directory `d` with file `d/f`, symlink `d/back` to the root and dangling symlink `missing` | `//symlink` and `//file` | Links `d/back`, `missing` in order. Only file `d/f`. No target traversal |
| Two hard links `a`, `b` to one five-byte file | `//file` and `sum(//file/@size)` | Files `a`, `b` in order and number `10` |
| FIFO `pipe` | `//other` | Entry `pipe` without opening it |
| One filename with the single native byte FF on Unix | `//file` and `//file/@name` | First returns the exact native entry. Second reports an encoding error |

## Rejection and failure cases

For each invalid expression, supply an inaccessible root. Expect validation to win with zero filesystem operations. Each expression is a separate case.

| Expression | Expected query error |
|---|---|
| `//file[` | Malformed syntax |
| `//folder` or `//file/@owner` | Unknown entry kind or attribute respectively |
| `count()` | Invalid function arity |
| `//file/text()`, `//file/following::file`, `//file/preceding::file` | Unsupported node test or axis |
| `$root`, `//ns:file`, `fs:contains(., 'x')` | Unsupported variable, namespace or extension function |
| `true() or matches('a', 'a')` or `ends-with('a', 'a')` | Unsupported function, even in a branch that would be skipped |

For the following cases use a fresh copy of the reference tree per row. Inject the stated failure at the filesystem boundary so host permissions and timing cannot alter the outcome. Under the library's default policy, or `xfsq --strict`, expect the first error with the named operation and native path, no further filesystem work and no partial results.

| Fault | XPath | Expected failure |
|---|---|---|
| Deny enumeration of `tests` | `//directory[not(*)]` | Directory read denied at `tests`. It must never qualify as empty |
| Deny enumeration of `vendor/dep` | `//file` | Directory read denied at `vendor/dep`, even after earlier matches |
| Remove `src/main.rs` after classification and before the first size lookup for that file | `sum(//file/@size)` | Metadata lookup reports missing `src/main.rs`, never a zero-byte sum |
| Supply a symlink to `README.md` as the root instead of `data` | `/directory` | Root validation rejects the link's target before enumeration |
