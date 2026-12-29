# xfsq query cookbook

These commands use Bash or Zsh quoting. Each double-quoted XPath is one argument. Options precede the root. The small budgets fit these exact examples. Choose finite limits for the real tree and use `--strict` for decisions that depend on completeness.

Successful examples exit 0 with empty stderr. The tables shorten absolute paths relative to the indicated folder, separate records with commas and show zero output bytes as `[]`. Text records end in LF. `<TAB>` and `<NUL>` stand for literal delimiters.

## Documents, photos and archives

Run from the parent of `collection`. The tree contains four files and an empty folder. Sizes are synthetic logical bytes. No repository or manifest is required.

```text
collection/
├── archive/unfiled/
├── photos/
│   ├── beach.JPG           3
│   └── lake.jpg            0
└── reports/
    ├── 2025/annual.pdf     5
    └── 2026/annual.pdf     7
```

| Question | Command | Stdout | Interpretation |
|---|---|---|---|
| Which folders directly contain a file ending in `.pdf`? | `xfsq --strict --max-depth 3 --max-entries 11 collection "//directory[file[@extension='pdf']]"` | `reports/2025`, `reports/2026` | Each matching parent appears once. The grandparent `reports` has no direct PDF child. |
| How many bytes do the two JPEG suffixes account for? | `xfsq collection "sum(//file[@extension='jpg' or @extension='JPG']/@size)"` | `3` | These two spellings are case-sensitive. Mixed-case `.Jpg` would need its own test. |
| Which files are empty? | `xfsq collection "//file[@size=0]"` | `photos/lake.jpg` | Zero length can be intentional. |
| Which folders have no entries? | `xfsq --strict collection "//directory[not(*)]"` | `archive/unfiled` | Hidden children count. A directory containing only subdirectories is still occupied. |
| Is any annual report larger than six bytes? | `xfsq collection "boolean(//file[@name='annual.pdf'][@size > 6])"` | `true` | The 2026 file qualifies. Use a boolean when paths are unnecessary. |
| How many files are directly inside the collection root? | `xfsq --max-depth 1 --max-entries 4 collection "count(/directory/file)"` | `0` | All four files are deeper. The root and three immediate directories use the budget. |

A suffix establishes a filename match. Confirming a PDF format, reading EXIF or listing the members of a ZIP requires a separately authorized reader. A ZIP appears as a single file.

## A dash-prefixed inbox

From the same parent, use a second folder named `-inbox` containing only `June notes.txt` and `.keep`. Paths below are relative to `-inbox`. The `--` token ends option parsing.

| Question | Command | Stdout | Interpretation |
|---|---|---|---|
| Which text paths can another tool consume? | `xfsq --strict --null --max-depth 1 --max-entries 3 -- -inbox "//file[@extension='txt']"` | `June notes.txt<NUL>` | Keep the entire absolute path as a single argument, including the space. |
| Do hidden files count? | `xfsq -- -inbox "count(//file)"` | `2` | The hidden marker participates in the count. |

## Reference project

Run **inside** the reference directory `data`. Only `src/main.rs` contains data, the five bytes `hello`. The other six files are empty. All paths below are abbreviated relative to `data`, even when the query starts at `src`.

```text
data/
├── Cargo.toml
├── README.md
├── src/
│   ├── lib.rs
│   └── main.rs
├── tests/foo.rs
└── vendor/dep/
    ├── Cargo.toml
    └── example.rs
```

### Five product questions

| Question | Command | Stdout | Interpretation |
|---|---|---|---|
| Which Rust projects have a source directory but no tests directory? | `xfsq --strict . "//directory[file[@name='Cargo.toml'] and directory[@name='src'] and not(directory[@name='tests'])]"` | `[]` | The root has tests. The nested project lacks `src`. This checks layout alone. |
| Which Rust files are larger than 1 MiB? | `xfsq . "//file[@extension='rs'][@size > 1048576]"` | `[]` | The largest file is five bytes. The comparison excludes exactly 1 MiB. |
| Which directories have no entries? | `xfsq --strict . "//directory[not(*)]"` | `[]` | Even `vendor` has a child directory. |
| What is the nearest project directory for each Rust file? | `xfsq "//file[@extension='rs']/ancestor::directory[file[@name='Cargo.toml']][1]"` | `.`, `vendor/dep` | The first matching ancestor is the nearest. Three files resolve to the root and one to the nested project. The node set deduplicates the owners. |
| How many bytes do the regular files use? | `xfsq --strict --max-depth 3 --max-entries 12 . "sum(//file/@size)"` | `5` | Logical lengths count each directory entry, including hard-linked aliases if present. Disk allocation can differ. |

### Scope, order and output

| Question | Command | Stdout | Interpretation |
|---|---|---|---|
| Which project owns the Rust files when starting at `src`? | `xfsq src "//file[@extension='rs']/ancestor::directory[file[@name='Cargo.toml']][1]"` | `[]` | The actual manifest is above the query root. Expand scope only if authorized. |
| Which file comes first under each parent? | `xfsq . "//file[1]"` | `Cargo.toml`, `src/lib.rs`, `tests/foo.rs`, `vendor/dep/Cargo.toml` | Positions restart for each parent in native filename order. |
| Which file comes first across the tree? | `xfsq . "(//file)[1]"` | `Cargo.toml` | Parentheses apply the position to the full result in depth-first order. Later directories may still be read. |
| What is the size attribute of `main.rs`? | `xfsq . "//file[@name='main.rs']/@size"` | `src/main.rs<TAB>@size<TAB>5` | Attribute records retain the owner. Use text mode for these. |
| Which nonempty Rust files are under `src`? | `xfsq --strict --null --max-depth 1 --max-entries 3 src "//file[@extension='rs'][@size > 0]"` | `src/main.rs<NUL>` | The root and two files exactly fit. Split the raw stdout bytes on NUL after checking status. |
| How many files lie outside `vendor`? | `xfsq --max-entries 12 . "count(//file[not(ancestor::directory[@name='vendor'])])"` | `5` | The predicate filters matches after discovery. Both vendor directories still get visited. |
| What if the search may omit every entry named `vendor`? | `xfsq --exclude vendor --max-entries 8 . "count(//file)"` | `5` | This prunes the subtree before discovery. Exclusions change the visible tree and can change absence tests. |

### Recognize a failed query

Still inside `data`, each command below produces empty stdout and a diagnostic on stderr. A zero-byte stdout alone cannot tell these failures from a successful empty selection.

| Failure | Command | Exit | Action |
|---|---|---|---|
| Missing root | `xfsq --strict missing "//file"` | 1 | Verify the root and access. Report the failure. |
| Scalar with path-only output | `xfsq --null . "count(//file)"` | 2 | Drop `--null` to receive the count. |
| Filter exceeds the discovery budget | `xfsq --max-entries 8 . "count(//file[not(ancestor::directory[@name='vendor'])])"` | 3 | Report the limit. Use an exclusion only if the question permits it. |
| One entry short | `xfsq --max-depth 1 --max-entries 2 src "//file"` | 3 | Three entries are needed even before testing file names. |
