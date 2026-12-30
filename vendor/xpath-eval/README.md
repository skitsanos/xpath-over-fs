# Temporary XPath 1.0 evaluation patch

Source: MIT-licensed [xpath-eval 0.4.1](https://crates.io/crates/xpath-eval/0.4.1), CASOON commit `f305c861696bbcd54f2788aa4a356f4ccfa396e8`. See LICENSE. The package dependency supplies parsing, AST, node traits and axes. The four interdependent private evaluation modules are copied without upstream test modules, with imports adjusted to live inside this crate. The private root lookup is reproduced in mod.rs. Preserve upstream file boundaries as an exception to the project line target.

In functions.rs, compare the signed fractional part for round and substring, and seed sum with positive zero. The public 1.0 evaluator has no override hook for core functions. In eval.rs, boolean descendant searches use the local visitor in mod.rs to test each candidate before requesting its children. This includes paths continuing from grouped or filtered starts. Resolve the start and its positional predicates first, then test the final step without listing a matching directory unless a predicate needs its children. Collection and positional evaluation still use the upstream axes.

Remove this directory and the adapter import when an upstream release passes tests/numbers.rs and the differential suite, including tests/optimization/existence.rs. This source is included in packaged builds, with no global registry modifications.
