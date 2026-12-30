//! Check the published path rule with an engine that lacks lookaround.
use serde_json::{Value, json};

#[test]
fn path_rule_uses_portable_regular_expressions() -> Result<(), Box<dyn std::error::Error>> {
    let schema: Value = serde_json::from_str(include_str!("../docs/xfsq-v1.schema.json"))?;
    let path = &schema["$defs"]["path"];
    // Go rejects the \u escape. The engine below accepts it.
    assert!(!path.to_string().contains(r"\\u"), "{path}");
    let check = jsonschema::options()
        .with_pattern_options(jsonschema::PatternOptions::regex())
        .build(path)?;
    for valid in [
        ".", "a", ".a", "a.", "..a", "a..", "...", "é", ". ", "\n", ".\n", "..\n", "a\nb", "a/\n",
        "sub/..\n", "..\n/b", "x/.../y", "a/b/c",
    ] {
        assert!(check.is_valid(&json!(valid)), "{valid:?}");
    }
    for invalid in [
        "", "/", "/a", "a/", "a//b", "..", "../b", "a/..", "a/../b", "../..", "../\n", "a\0b", "\0",
    ] {
        assert!(!check.is_valid(&json!(invalid)), "{invalid:?}");
    }
    Ok(())
}
