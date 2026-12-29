# XPath over Filesystem

**Product requirements · Draft 0.2 · [Local qualification of 0.1.0](qualification-0.1.0.md)**

## 1. Product and scope

Give Rust applications a read-only way to query a native directory tree using XPath. A caller supplies a directory and an expression, then receives entries, attribute values or a scalar. The directory can be an ordinary checkout or any existing local tree. There is no import, XML document, persistent index or background service.

The first release targets developers building repository inspection, automation and file discovery tools. Its distinguishing capability is asking about relationships between entries in one expression.

| Question | Query |
|---|---|
| Which Rust projects have a source directory but no tests directory? | `//directory[file[@name='Cargo.toml'] and directory[@name='src'] and not(directory[@name='tests'])]` |
| Which Rust files are larger than 1 MiB? | `//file[@extension='rs'][@size > 1048576]` |
| Which directories contain no entries? | `//directory[not(*)]` |
| What is the nearest project directory for each matching source file? | `//file[@extension='rs']/ancestor::directory[file[@name='Cargo.toml']][1]` |
| How many bytes are in the regular files under the root? | `sum(//file/@size)` |

The nearest-project query returns a deduplicated set of directories. It does not preserve a separate row for every file. The size query counts directory entries, so two hard links contribute twice.

**First release boundary.** Deliver an embeddable Rust library with a documented XPath subset, deterministic results and explicit failures. Content search, optimized execution and a CLI have separate follow-up issues. Writes, link following, remote backends, XML storage, live queries and an MCP server are outside this release.

## 2. Observable filesystem model

### Root and navigation

- The initial context is a synthetic document root. `/` selects it. Its only child, `/directory`, represents the supplied directory at depth zero. `/directory/*` selects its immediate entries. `//directory` includes the supplied directory.
- The document root has no filesystem path, attributes or parent. `/directory/..` returns this document root. Another parent step returns an empty set. Require an existing directory and reject a symlink as the final root entry.
- Entry names are fixed node kinds. A file named `2026 report.pdf` is a `file` whose `@name` holds the filename. Names are case-sensitive in expressions even on case-insensitive volumes.
- Directories expose immediate entries, including hidden and ignored files. Only directories have entry children. Attribute nodes have an owner and never appear in `child::*`.

| Node test | Meaning |
|---|---|
| `directory` | Supplied directory or an actual subdirectory |
| `file` | Regular file, including a hard-linked entry |
| `symlink` | Symbolic link, including a dangling link. Never traverse its target |
| `other` | Remaining entry types, including sockets, devices and FIFOs. Never open them |

Treat Windows junctions and other redirections conservatively as leaves. If safe classification is unavailable, report an error. The root defines query navigation. It provides no isolation against concurrent path replacement by another process.

### Identity, ordering and changes

1. Assign identity per directory entry within one evaluation. Preserve native paths losslessly in results. Distinct paths to the same underlying file remain distinct.
2. Visit entries in depth-first preorder. Sort siblings by native filename using Rust's platform `OsStr` ordering. Apply no locale rules, case folding or directory-first grouping. Order attributes by name after the owner and before its children.
3. Enumerate each visited directory once and cache each entry’s metadata on first request. The generic evaluator caches listings. Single-pass queries can discard entries after use. Release caches after evaluation. Each new evaluation observes the filesystem afresh.
4. There is no atomic snapshot. If a requested operation fails, return a contextual error. Never present an unreadable directory as empty or silently return a partial result.

### Filesystem attributes

XPath 1.0 sees attributes as strings. Numeric comparisons and aggregates use XPath number conversion. Native results retain the original path. Attribute names below are the complete initial vocabulary.

| Attribute | Applies to | Value | Source |
|---|---|---|---|
| `@name` | All entries | Basename including extension. Use the root path spelling for a volume root without a basename | Path |
| `@path` | All entries | Root-relative path with `/` separators, `.` for the supplied directory | Path |
| `@depth` | All entries | Decimal depth, starting at `0` | Traversal |
| `@stem` | Files | Basename minus the final extension, e.g. `archive.tar` for `archive.tar.gz` | Path |
| `@extension` | Files | Final extension without the dot, preserving case. Absent for `.env` and names without an extension | Path |
| `@size` | Files | Logical length in bytes, independent of allocated disk blocks | Metadata |
| `@modified` | All entries | Signed decimal seconds since the Unix epoch, rounded down, when supported | Metadata |
| `@created` | All entries | Creation time in the same format, when supported | Metadata |
| `@readonly` | All entries | `true` or `false` from the native read-only flag. This is not an effective access check | Metadata |

- Follow Rust [path component rules](https://doc.rust-lang.org/std/path/struct.Path.html#method.file_stem). A trailing dot yields a present, empty extension. Distinguish this from an absent attribute with `not(@extension)`.
- Omit inapplicable attributes and unsupported timestamps. Other metadata errors fail the query. Use [metadata](https://doc.rust-lang.org/std/fs/struct.Metadata.html) for the entry itself, including links. Fetch expensive values only when needed. Enumerating `@*` may require metadata.
- If an attribute requires a name that cannot be represented losslessly as Unicode, report an encoding error when that value is requested. Entry-only queries must still return the native path.
- Use `[@readonly='true']` for the flag. `[@readonly]` tests presence. XPath numbers use double precision, so sums above 2⁵³ bytes can lose integer precision.
- Document and entry string values are empty because there are no text children. `string(.)` never reads a file. Use `@name` or `@path` for display.

## 3. Supported XPath expressions

The release contract is the following subset of [XPath 1.0](https://www.w3.org/TR/1999/REC-xpath-19991116/). Standard conversion, predicate context, axis direction and node-set semantics apply within it. Validate the entire expression before filesystem access, including branches that would never execute.

| Feature | Accepted forms |
|---|---|
| Navigation | Absolute and relative paths, `/`, `//`, `.`, `..`, `@`, `*`, `@*`, `node()`, the four entry tests and known attribute names |
| Forward axes | `self`, `child`, `attribute`, `descendant`, `descendant-or-self`, `following-sibling` |
| Reverse axes | `parent`, `ancestor`, `ancestor-or-self`, `preceding-sibling` |
| Selection | Nested and chained predicates, numeric positions, parenthesized filters and union (`\|`) |
| Values | Single- or double-quoted strings, numbers, grouping and function calls |
| Operators | `=`, `!=`, `<`, `<=`, `>`, `>=`, `and`, `or`, `+`, `-`, `*`, `div`, `mod`, unary minus |
| Context and aggregation | `position()`, `last()`, `count()`, `sum()`, `name()` |
| Strings | `string()`, `contains()`, `starts-with()`, `concat()`, `substring()`, `substring-before()`, `substring-after()`, `string-length()`, `normalize-space()`, `translate()` |
| Booleans and numbers | `boolean()`, `true()`, `false()`, `not()`, `number()`, `floor()`, `ceiling()`, `round()` |

Function names in the table identify supported functions. Arguments must follow the standard signatures. Reject invalid arity, unknown kinds or attributes, and features outside this table with a specific query error. In the default profile, excluded features include variables, namespaces, `text()`, `following::`, `preceding::`, `matches()`, `ends-with()` and `fs:*` functions.

The [experimental content profile](content-xfs-008.md) adds only a terminal `fs:contains(., 'literal')` file predicate through a separate feature and API. Its byte limit and binary detection apply after metadata selection. Entry string values remain empty.

**Parser complexity.** The pinned `xpath-eval` 0.4.1 parser caps weighted syntax depth at 256 to protect the stack. Each active expression level costs eight units, including the outer expression, nested parentheses, predicates and function arguments. Operator chains also spend budget. This is a compilation error before root access. Filesystem depth and entry limits apply separately during evaluation.

### Semantics that must survive optimization

| Expression | Expected behavior |
|---|---|
| `//file[1]` | First regular file under each parent that has files |
| `(//file)[1]` | First regular file in the entire tree |
| `//file[@extension='rs'][last()]` | Last Rust file per parent |
| `//file/ancestor::directory[1]` | Nearest containing directory for each file, deduplicated |
| `//file/@path` | Attribute nodes in document order, retaining the owner |
| `//directory[not(file)]` | Directories with no direct regular files, even if they contain subdirectories |

Return a document-ordered, duplicate-free node collection or a scalar boolean, number or string. A node result distinguishes document, entry and attribute nodes. A successful empty collection differs from an error. Results must remain usable after the evaluation cache is released.

## 4. Architecture

The public library owns the query and result types. Keep evaluator-specific traits and lifetimes inside the adapter. A compiled query can be reused with different roots and never holds filesystem state.

| Component | Responsibility |
|---|---|
| Query front end | Parse with [xpath-eval 0.4.1](https://docs.rs/xpath-eval/0.4.1/xpath_eval/), inspect its public syntax tree, check the supported subset and retain a reusable expression |
| Evaluation session | Own the selected root, node identities, directory listings, metadata cache, resource limits and first I/O failure for exactly one evaluation |
| Native filesystem access | Enumerate one directory at a time with [read_dir](https://doc.rust-lang.org/std/fs/fn.read_dir.html), classify entries without following links and sort before exposing children |
| Node and attribute adapter | Implement the evaluator's [node contract](https://docs.rs/xpath-eval/0.4.1/xpath_eval/trait.Node.html) with small copyable handles referring to the session. Resolve attribute values on demand |
| Reference evaluator | Use the generic XPath 1.0 evaluator with a [private numeric correction](../vendor/xpath-eval/README.md) for rounding, substring and sums. Preserve this path as a correctness baseline |
| Result boundary | Check session failures before returning owned results. Distinguish invalid syntax, unsupported features, evaluation errors, encoding errors, I/O failures and exceeded limits |
| Query planner | Recognize [specific file counts, positions and existence tests](optimization-xfs-007.md#applicability) and [selected relationship and size queries](phase-6.md#query-plans) in the validated syntax tree. Use the reference evaluator for every other expression |

**Failure handling.** The node trait has no I/O error return. The adapter must record the first failure, stop further filesystem work and discard any provisional evaluator result. Include the operation and native path on I/O errors, and a query location when available for expression errors.

**Resource behavior.** Support caller-supplied maximum depth and visited-entry count. Count the supplied directory once and exclude synthetic and attribute nodes. If a query requires entries beyond a limit, return a limit error. Never reinterpret the boundary as an empty directory. Do not retain open directory iterators in cached nodes.

**Performance boundary.** Lazy directory access and lazy metadata are initial requirements. The [generic evaluator](https://docs.rs/xpath-eval/0.4.1/src/xpath_eval/eval.rs.html) can collect intermediate node sets. A recursive query may retain the entire visited tree. Entry limits bound discovery only. Intermediate node collections, output and process memory can grow independently. Streaming and early exit must preserve the same first failure and discovery limits. Skipping an excluded subtree could hide an error.

## 5. Implementation phases and issue ledger

| Phase | Deliverable and exit condition | Issues |
|---|---|---|
| 0 · Contract | Freeze the supported language and the [reference tree, expected results and I/O counts](reference-tree.md) | [XFS-001](issues/XFS-001.md) |
| 1 · Native model | Navigate a deterministic read-only tree and resolve attributes lazily | [XFS-002](issues/XFS-002.md), [XFS-003](issues/XFS-003.md) |
| 2 · Query library | Compile validated expressions, evaluate on native roots and surface owned results, limits and errors | [XFS-004](issues/XFS-004.md), [XFS-005](issues/XFS-005.md) |
| 3 · First release | Pass the contract suite and document [measured traversal behavior](qualification-0.1.0.md#traversal-benchmark) | [XFS-006](issues/XFS-006.md) |
| 4 · Optimization | Demonstrate [reduced retention with equivalent results and failures](optimization-xfs-007.md) on selected queries | [XFS-007](issues/XFS-007.md) |
| 5 · Optional extensions | Evaluate [explicit content search](content-xfs-008.md) and a [thin command-line client](cli.md) independently | [XFS-008](issues/XFS-008.md), [XFS-009](issues/XFS-009.md) |
| 6 · Review follow-ups | [Retest corrections and document remaining platform gaps](phase-6.md) | [XFS-010 through XFS-017](#review-follow-ups) |

### Review follow-ups

The [implementation review](review.md) records the findings and benchmark evidence. These phase 6 items preserve the earlier completion records. Both command names use the [same client](cli.md).

| Area | Issues |
|---|---|
| XPath correctness | [XFS-010 · Rounding and signed zero](issues/XFS-010.md) |
| Relationship queries | [XFS-011 · Repeated manifest searches](issues/XFS-011.md), [XFS-012 · Sibling-axis intermediates](issues/XFS-012.md) |
| Qualification | [XFS-013 · Intermittent stdout failure](issues/XFS-013.md), [XFS-014 · Native Linux and Windows](issues/XFS-014.md) |
| Command usability | [XFS-015 · Short command xfsq](issues/XFS-015.md), [XFS-017 · Diagnostics and complexity limits](issues/XFS-017.md) |
| Resource usage | [XFS-016 · Size aggregation](issues/XFS-016.md) |

### First release acceptance

- Every supported feature has a positive test. Rejected expressions fail before root access. All examples above have deterministic expected results.
- A query restricted to the root's `src` child enumerates only the supplied directory and `src`. An extension-only query requests no size or timestamp values. A chained extension and size filter requests size only for matching files.
- No initial query opens file contents. Test link cycles, dangling links, hidden entries, empty directories, unavailable metadata, invalid filenames, permission failures and concurrent disappearance.
- Record directory reads, metadata requests, peak retained entries and elapsed time on reproducible wide and deep trees. Distinguish adapter calls from operating-system calls. Document tested platforms and any skipped cases.

### Engineering rules

Keep modules cohesive and functions small. Separate traversal, attribute resolution, query validation, evaluation and diagnostics. Favor early returns and straightforward control flow. Review nested branching and split by responsibility before adding complexity.

Use **400 lines per hand-written Rust source file as a soft cap**, including test modules. Prefer a coherent exception over arbitrary file splitting. Explain exceptions in the relevant issue. Every implementation phase must pass `cargo fmt --check`, `cargo test` and `cargo clippy --all-targets -- -D warnings`.

### Ledger rules

`docs/issues/` is the authoritative ledger. Keep one issue per Markdown file named `XFS-NNN.md` with a permanent, sequential ID. Use **500 words maximum per file**, counting headings and metadata. Split independent work into linked issues. Keep status in the record and link it from the phase table.

Each record contains a title, status, phase, dependencies, scope, acceptance criteria and verification. Use **Open**, **In progress**, **Blocked**, **Done** or **Deferred**. Record the blocker when blocked and concise verification evidence when done. Keep closed files in place and never recycle IDs.
