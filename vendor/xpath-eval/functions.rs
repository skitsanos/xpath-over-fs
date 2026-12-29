//! The remaining 24 functions of the XPath 1.0 Core Function Library (§4.1,
//! §4.2, §4.3, §4.4). `last`/`position`/`count` (§4.1) stay in `eval.rs` (Phase 04).
//!
//! `id()` relies on `Node::is_id_attribute()`, which defaults to `false`
//! everywhere — the XPath 1.0 data model derives ID-ness from a DTD/schema,
//! which most callers don't have. With no caller override, `id()` is still
//! a real, always-implemented function; it just never matches anything.

use super::eval::{EvalError, EvaluationContext, check_arity, evaluate, evaluate_truth};
use super::value::{Value, first_in_document_order};
use xpath_eval::Node;
use xpath_eval::{Expr, FunctionCall};

fn arity_error(function: &'static str, expected: usize, got: usize) -> EvalError {
    EvalError::ArgumentCount {
        function,
        expected,
        got,
    }
}

fn check_min_arity(function: &'static str, args: &[Expr], min: usize) -> Result<(), EvalError> {
    if args.len() < min {
        Err(arity_error(function, min, args.len()))
    } else {
        Ok(())
    }
}

/// For functions with an optional argument (defaults to the context node) —
/// `min`/`max` is `0`/`1`.
fn check_arity_range(
    function: &'static str,
    args: &[Expr],
    min: usize,
    max: usize,
) -> Result<(), EvalError> {
    check_min_arity(function, args, min)?;
    if args.len() > max {
        Err(arity_error(function, max, args.len()))
    } else {
        Ok(())
    }
}

fn as_node_set<'a, N: Node<'a>>(
    value: Value<N>,
    context: &'static str,
) -> Result<Vec<N>, EvalError> {
    match value {
        Value::NodeSet(nodes) => Ok(nodes),
        _ => Err(EvalError::ExpectedNodeSet { context }),
    }
}

/// §4.1's shared "optional node-set argument" rule for `local-name()`/
/// `namespace-uri()`/`name()`: no argument means "a node-set containing
/// just the context node", so the first-in-document-order node is simply
/// the context node itself; with an argument, it must evaluate to a
/// node-set, and the first-in-document-order node of *that* set is used
/// (`None` if the argument's node-set is empty).
fn first_node_arg<'ctx, 'hook, N: Node<'ctx>>(
    args: &[Expr],
    ctx: &EvaluationContext<'ctx, 'hook, N>,
) -> Result<Option<N>, EvalError> {
    if args.is_empty() {
        Ok(Some(ctx.node))
    } else {
        let nodes = as_node_set(evaluate(&args[0], ctx)?, "node-set argument")?;
        Ok(first_in_document_order(&nodes))
    }
}

/// §4.2's shared "optional string argument, defaults to the context node's
/// string-value" rule for `string-length()`/`normalize-space()`.
fn string_arg_or_context<'ctx, 'hook, N: Node<'ctx>>(
    args: &[Expr],
    ctx: &EvaluationContext<'ctx, 'hook, N>,
) -> Result<String, EvalError> {
    if args.is_empty() {
        Ok(ctx.node.string_value())
    } else {
        Ok(evaluate(&args[0], ctx)?.to_xpath_string())
    }
}

/// XML's `S` production (space, tab, CR, LF) — deliberately narrower than
/// Rust's `char::is_whitespace()`, per `normalize-space()`'s spec text.
fn is_xml_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

/// §4.1, `id()`'s "whitespace-separated list of tokens" rule (referencing
/// XML's `S` production, same as `is_xml_whitespace` above).
fn whitespace_tokens(s: &str) -> Vec<String> {
    s.split(is_xml_whitespace)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// §4.1, `id()` — verbatim: "the result is a node-set containing the
/// elements in the same document as the context node that have a unique ID
/// equal to any of the tokens in the list". `root` must be that document's
/// root (see `id()`'s call site); "unique ID" is delegated entirely to
/// `Node::is_id_attribute()` — the first matching element in document order
/// is returned, since a well-formed document has at most one.
fn find_element_by_id<'a, N: Node<'a>>(root: N, id: &str) -> Option<N> {
    super::axes::descendant_or_self(root).find(|&n| {
        n.attributes()
            .any(|a| a.is_id_attribute() && a.string_value() == id)
    })
}

/// §4.4, `round()`'s "closest to positive infinity" tie-break and negative-
/// zero special case — verbatim: "If there are two such numbers, then the
/// one that is closest to positive infinity is returned" and "If the
/// argument is less than zero, but greater than or equal to -0.5, then
/// negative zero is returned". Rust's `f64::round()` rounds ties away from
/// zero instead, so it cannot be used directly here.
fn xpath_round(n: f64) -> f64 {
    // Compare the signed fractional part directly. Adding 0.5 first
    // can round a value just below a tie up, or perturb a large integer.
    let fraction = n.fract();
    if fraction >= 0.5 {
        n.trunc() + 1.0
    } else if fraction < -0.5 {
        n.trunc() - 1.0
    } else {
        n.trunc()
    }
}

/// §4.2, `substring(string, number, number?)` — implemented via the
/// rounded-position rule from the plan: round start/length via `round()`,
/// then a 1-based character position `p` is kept when `p >= round(start)`
/// and (no length argument, or `p < round(start) + round(length)`).
/// Comparisons/addition are plain `f64` arithmetic, so NaN/Infinity
/// propagate correctly (IEEE-754) without any special-casing here.
fn xpath_substring(s: &str, start: f64, length: Option<f64>) -> String {
    let start_r = xpath_round(start);
    let end_r = length.map(|l| start_r + xpath_round(l));
    s.chars()
        .enumerate()
        .filter_map(|(i, c)| {
            let p = (i + 1) as f64;
            let included = p >= start_r && end_r.is_none_or(|e| p < e);
            included.then_some(c)
        })
        .collect()
}

/// §4.2, `translate()` — verbatim: "If a character occurs more than once in
/// the second argument string, then the first occurrence determines the
/// replacement character. If the first argument string contains a character
/// not in the second argument string, then it is not translated." Characters
/// in the second argument with no corresponding position in the third are
/// deleted from the result.
fn xpath_translate(s: &str, from: &str, to: &str) -> String {
    let from_chars: Vec<char> = from.chars().collect();
    let to_chars: Vec<char> = to.chars().collect();
    s.chars()
        .filter_map(|c| match from_chars.iter().position(|&fc| fc == c) {
            Some(pos) => to_chars.get(pos).copied(),
            None => Some(c),
        })
        .collect()
}

/// §4.3, `lang()` — verbatim: "the language of the context node is
/// determined by the value of the xml:lang attribute on the context node,
/// or, if the context node has no xml:lang attribute, by the value of the
/// xml:lang attribute on the nearest ancestor of the context node that has
/// an xml:lang attribute." Comparison: "true if the attribute value is equal
/// to the argument ignoring case, or if there is some suffix starting with
/// '-' such that the attribute value is equal to the argument ignoring that
/// suffix […] and ignoring case."
///
/// The XML namespace URI (fixed by the XML Namespaces spec, not a
/// caller-configurable value) — `xml:lang` is only a language declaration
/// when it actually lives in this namespace; an unrelated attribute with
/// local name `"lang"` in some other namespace must not count.
const XML_NAMESPACE_URI: &str = "http://www.w3.org/XML/1998/namespace";

/// Which `xml:lang` attribute "shape" a `Node` implementer actually exposes
/// is caller-dependent (see the plan's Risiken section): a real namespace
/// split (local name `"lang"`, namespace URI either unset — a `Node` model
/// that doesn't split namespaces at all, trusted as-is — or explicitly the
/// XML namespace) or a literal, unsplit local name `"xml:lang"` (e.g.
/// `html-conform`'s `infoset.rs`). A `"lang"` local name in some other,
/// explicit namespace is rejected — that's a same-named attribute, not an
/// `xml:lang` declaration.
fn is_lang_attribute_name(en: &xpath_eval::ExpandedName) -> bool {
    match en.namespace_uri.as_deref() {
        Some(XML_NAMESPACE_URI) => en.local_name == "lang",
        Some(_) => false,
        None => en.local_name == "lang" || en.local_name == "xml:lang",
    }
}

fn lang_attribute_value<'a, N: Node<'a>>(n: N) -> Option<String> {
    n.attributes()
        .find(|a| {
            a.expanded_name()
                .is_some_and(|en| is_lang_attribute_name(&en))
        })
        .map(|a| a.string_value())
}

fn lang_matches(attr_value: &str, arg: &str) -> bool {
    if attr_value.eq_ignore_ascii_case(arg) {
        return true;
    }
    attr_value
        .split_once('-')
        .is_some_and(|(prefix, _suffix)| prefix.eq_ignore_ascii_case(arg))
}

fn xpath_lang<'a, N: Node<'a>>(n: N, arg: &str) -> bool {
    std::iter::once(n)
        .chain(super::axes::ancestor(n))
        .find_map(lang_attribute_value)
        .is_some_and(|value| lang_matches(&value, arg))
}

/// §4.1's `name()`: "a string containing a QName" — the node's expanded
/// name, prefixed with its declared namespace prefix when it has a
/// namespace URI. `ExpandedName` itself carries no prefix (namespace URI +
/// local name only, §5.2 — spec-correct for an expanded name), so the
/// prefix is recovered from the `namespace` axis instead (§5.4: a namespace
/// node's `expanded_name().local_name` is the declared prefix, its
/// `string_value()` the bound URI).
///
/// An attribute node has no namespace nodes of its own (§5.3: attributes
/// inherit the owning element's in-scope bindings, they don't declare new
/// ones), so its owning element's `namespace` axis is searched instead
/// (`node.parent()`).
///
/// Falls back to the bare local name — never an error — when there is no
/// namespace URI, no matching namespace node in scope (e.g. a caller's tree
/// that doesn't populate namespace nodes), or the matching namespace node's
/// prefix is empty (the default namespace, §5.4).
pub(crate) fn qname_string<'a, N: Node<'a>>(node: N) -> String {
    let Some(en) = node.expanded_name() else {
        return String::new();
    };
    let Some(uri) = en.namespace_uri.as_deref() else {
        return en.local_name;
    };
    let is_attribute = node.kind() == xpath_eval::NodeKind::Attribute;
    let ns_owner = if is_attribute {
        node.parent()
    } else {
        Some(node)
    };
    let prefix = ns_owner.and_then(|owner| {
        // More than one namespace-axis node can share the same bound URI
        // (e.g. a default `xmlns="uri"` binding alongside an explicit
        // `xmlns:p="uri"` one) — `namespaces()`'s order is caller-defined,
        // not document order, so picking only the *first* match (as a bare
        // `.find()` would) risks landing on the empty-prefix (default)
        // binding even when a real prefix for the same URI is also in
        // scope. Default-namespace bindings never apply to attributes
        // (XML Namespaces §5.2) — an attribute can only be represented
        // with a genuine, non-empty prefix — so for attributes the empty
        // binding isn't a candidate at all.
        let candidates: Vec<String> = super::axes::namespace(owner)
            .filter(|ns| ns.string_value() == uri)
            .filter_map(|ns| ns.expanded_name().map(|ns_name| ns_name.local_name))
            .collect();
        if is_attribute {
            candidates.into_iter().find(|p| !p.is_empty())
        } else {
            candidates
                .iter()
                .find(|p| !p.is_empty())
                .cloned()
                .or_else(|| candidates.into_iter().next())
        }
    });
    match prefix {
        Some(prefix) if !prefix.is_empty() => format!("{prefix}:{}", en.local_name),
        _ => en.local_name,
    }
}

/// Dispatches every core-library function *other* than `last`/`position`/
/// `count` (handled in `eval.rs`). Any name that reaches here without
/// matching one of the 24 implemented functions falls through to
/// `EvalError::UnknownFunction`, exactly like an unrecognized name would
/// before this phase.
pub(crate) fn dispatch<'ctx, 'hook, N: Node<'ctx>>(
    call: &FunctionCall,
    ctx: &EvaluationContext<'ctx, 'hook, N>,
) -> Result<Value<N>, EvalError> {
    if call.name.prefix.is_some() {
        return Err(EvalError::UnknownFunction(call.name.clone()));
    }
    let args = &call.args;
    match call.name.local.as_str() {
        // ---- §4.1 node-set functions -------------------------------------
        "id" => {
            check_arity("id", args, 1)?;
            let arg_val = evaluate(&args[0], ctx)?;
            let tokens: Vec<String> = match &arg_val {
                Value::NodeSet(nodes) => nodes
                    .iter()
                    .flat_map(|n| whitespace_tokens(&n.string_value()))
                    .collect(),
                other => whitespace_tokens(&other.to_xpath_string()),
            };
            let root = super::axes::root_of(ctx.node);
            let mut result: Vec<N> = tokens
                .iter()
                .filter_map(|id| find_element_by_id(root, id))
                .collect();
            super::eval::sort_dedup(&mut result);
            Ok(Value::NodeSet(result))
        }
        "local-name" => {
            check_arity_range("local-name", args, 0, 1)?;
            let node = first_node_arg(args, ctx)?;
            let name = node
                .and_then(Node::expanded_name)
                .map(|en| en.local_name)
                .unwrap_or_default();
            Ok(Value::String(name))
        }
        "namespace-uri" => {
            check_arity_range("namespace-uri", args, 0, 1)?;
            let node = first_node_arg(args, ctx)?;
            let uri = node
                .and_then(Node::expanded_name)
                .and_then(|en| en.namespace_uri)
                .unwrap_or_default();
            Ok(Value::String(uri))
        }
        "name" => {
            check_arity_range("name", args, 0, 1)?;
            let node = first_node_arg(args, ctx)?;
            let name = node.map(qname_string).unwrap_or_default();
            Ok(Value::String(name))
        }

        // ---- §4.2 string functions ---------------------------------------
        "string" => {
            check_arity_range("string", args, 0, 1)?;
            let s = if args.is_empty() {
                Value::NodeSet(vec![ctx.node]).to_xpath_string()
            } else {
                evaluate(&args[0], ctx)?.to_xpath_string()
            };
            Ok(Value::String(s))
        }
        "concat" => {
            check_min_arity("concat", args, 2)?;
            let mut out = String::new();
            for a in args {
                out.push_str(&evaluate(a, ctx)?.to_xpath_string());
            }
            Ok(Value::String(out))
        }
        "starts-with" => {
            check_arity("starts-with", args, 2)?;
            let a = evaluate(&args[0], ctx)?.to_xpath_string();
            let b = evaluate(&args[1], ctx)?.to_xpath_string();
            Ok(Value::Boolean(a.starts_with(&b)))
        }
        "contains" => {
            check_arity("contains", args, 2)?;
            let a = evaluate(&args[0], ctx)?.to_xpath_string();
            let b = evaluate(&args[1], ctx)?.to_xpath_string();
            Ok(Value::Boolean(a.contains(&b)))
        }
        "substring-before" => {
            check_arity("substring-before", args, 2)?;
            let a = evaluate(&args[0], ctx)?.to_xpath_string();
            let b = evaluate(&args[1], ctx)?.to_xpath_string();
            let result = a.find(&b).map(|i| a[..i].to_string()).unwrap_or_default();
            Ok(Value::String(result))
        }
        "substring-after" => {
            check_arity("substring-after", args, 2)?;
            let a = evaluate(&args[0], ctx)?.to_xpath_string();
            let b = evaluate(&args[1], ctx)?.to_xpath_string();
            let result = a
                .find(&b)
                .map(|i| a[i + b.len()..].to_string())
                .unwrap_or_default();
            Ok(Value::String(result))
        }
        "substring" => {
            check_arity_range("substring", args, 2, 3)?;
            let s = evaluate(&args[0], ctx)?.to_xpath_string();
            let start = evaluate(&args[1], ctx)?.to_number();
            let length = if args.len() == 3 {
                Some(evaluate(&args[2], ctx)?.to_number())
            } else {
                None
            };
            Ok(Value::String(xpath_substring(&s, start, length)))
        }
        "string-length" => {
            check_arity_range("string-length", args, 0, 1)?;
            let s = string_arg_or_context(args, ctx)?;
            Ok(Value::Number(s.chars().count() as f64))
        }
        "normalize-space" => {
            check_arity_range("normalize-space", args, 0, 1)?;
            let s = string_arg_or_context(args, ctx)?;
            let trimmed = s.trim_matches(is_xml_whitespace);
            let mut out = String::with_capacity(trimmed.len());
            let mut in_ws = false;
            for c in trimmed.chars() {
                if is_xml_whitespace(c) {
                    if !in_ws {
                        out.push(' ');
                        in_ws = true;
                    }
                } else {
                    out.push(c);
                    in_ws = false;
                }
            }
            Ok(Value::String(out))
        }
        "translate" => {
            check_arity("translate", args, 3)?;
            let s = evaluate(&args[0], ctx)?.to_xpath_string();
            let from = evaluate(&args[1], ctx)?.to_xpath_string();
            let to = evaluate(&args[2], ctx)?.to_xpath_string();
            Ok(Value::String(xpath_translate(&s, &from, &to)))
        }

        // ---- §4.3 boolean functions ---------------------------------------
        "boolean" => {
            check_arity("boolean", args, 1)?;
            Ok(Value::Boolean(evaluate_truth(&args[0], ctx)?))
        }
        "not" => {
            check_arity("not", args, 1)?;
            Ok(Value::Boolean(!evaluate_truth(&args[0], ctx)?))
        }
        "true" => {
            check_arity("true", args, 0)?;
            Ok(Value::Boolean(true))
        }
        "false" => {
            check_arity("false", args, 0)?;
            Ok(Value::Boolean(false))
        }
        "lang" => {
            check_arity("lang", args, 1)?;
            let arg = evaluate(&args[0], ctx)?.to_xpath_string();
            Ok(Value::Boolean(xpath_lang(ctx.node, &arg)))
        }

        // ---- §4.4 number functions ------------------------------------------
        "number" => {
            check_arity_range("number", args, 0, 1)?;
            let n = if args.is_empty() {
                Value::NodeSet(vec![ctx.node]).to_number()
            } else {
                evaluate(&args[0], ctx)?.to_number()
            };
            Ok(Value::Number(n))
        }
        "sum" => {
            check_arity("sum", args, 1)?;
            let nodes = as_node_set(evaluate(&args[0], ctx)?, "sum() argument")?;
            let total: f64 = nodes.iter().fold(0.0, |sum, n| {
                sum + Value::<N>::String(n.string_value()).to_number()
            });
            Ok(Value::Number(total))
        }
        "floor" => {
            check_arity("floor", args, 1)?;
            Ok(Value::Number(evaluate(&args[0], ctx)?.to_number().floor()))
        }
        "ceiling" => {
            check_arity("ceiling", args, 1)?;
            Ok(Value::Number(evaluate(&args[0], ctx)?.to_number().ceil()))
        }
        "round" => {
            check_arity("round", args, 1)?;
            Ok(Value::Number(xpath_round(
                evaluate(&args[0], ctx)?.to_number(),
            )))
        }

        _ => Err(EvalError::UnknownFunction(call.name.clone())),
    }
}
