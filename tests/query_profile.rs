use xpath_over_fs::{ATTRIBUTE_NAMES, CompileErrorKind as Kind, CompiledQuery};

fn accepted(source: &str) -> CompiledQuery {
    let query =
        CompiledQuery::compile(source).unwrap_or_else(|error| panic!("{source:?}: {error}"));
    assert_eq!(query.source(), source);
    query
}

fn rejected(source: &str, expected: Kind, construct: &str) {
    let error = CompiledQuery::compile(source).unwrap_err();
    assert_eq!(error.kind(), expected, "{source:?}: {error}");
    assert!(error.message().contains(construct), "{source:?}: {error}");
}

#[test]
fn accepts_reference_queries() {
    for source in [
        "//directory[file[@name='Cargo.toml'] and directory[@name='src'] and not(directory[@name='tests'])]",
        "//file[@extension='rs'][@size > 1048576]",
        "//directory[not(*)]",
        "//file[@extension='rs']/ancestor::directory[file[@name='Cargo.toml']][1]",
        "sum(//file/@size)",
        "//file[1]",
        "(//file)[1]",
        "//file[@extension='rs'][last()]",
        "//file/ancestor::directory[1]",
        "//file/@path",
        "//directory[not(file)]",
        "//file[@name='main.rs']/preceding-sibling::file[1]",
        "//file[@name='main.rs'] | //file[@depth=2]",
        "//file[not(ancestor::directory[@name='vendor'])]",
        "/directory/directory[@name='src']/file",
        "string(//file[@name='main.rs']/@stem)",
        "boolean(//directory[not(*)])",
        "//file[not(@extension)]",
        "//file[@readonly='true']",
        "//file[@name='2026 report.pdf']",
    ] {
        accepted(source);
    }
}

#[test]
fn accepts_navigation_axes_and_attribute_vocabulary() {
    for source in [
        "/",
        ".",
        "..",
        "*",
        "node()",
        "@*",
        "/directory/*",
        "/directory/../..",
        ".//file",
        "./directory/child::node()",
        "//directory | //file | //symlink | //other",
        "//file/self::file",
        "//file/parent::directory",
        "attribute::*",
        "attribute::node()",
        "/directory/descendant::file",
        "descendant-or-self::node()",
        "//file/ancestor::directory",
        "//directory/ancestor-or-self::*",
        "//file/following-sibling::file",
        "//file/preceding-sibling::*",
        "(//directory | //symlink)[position() <= 2]/@name",
        "(//directory)[last()]//file[1]/@*",
    ] {
        accepted(source);
    }
    for name in ATTRIBUTE_NAMES {
        accepted(&format!("//*/@{name}"));
        accepted(&format!("attribute::{name}"));
    }
}

#[test]
fn accepts_operators_literals_and_nested_filters() {
    for source in [
        "1 + 2 - 3 * 4 div 2 mod 3",
        "-(2.5 * -1)",
        "1 < 2 and 2 <= 3 or 3 >= 4 and 4 > 5",
        r#"//file[@name != "README.md" and (@size = 0 or @size >= 5)]"#,
        r#"concat("@owner", 'matches() or $var', "//ns:file", 'text()')"#,
        "((//directory)[file[@extension='rs']])[last()]/file[@size > 0]",
        "  //file [ @depth = 2 ]  ",
    ] {
        accepted(source);
    }
}

#[test]
fn accepts_every_function_and_optional_or_variadic_argument_form() {
    for source in [
        "position()",
        "last()",
        "count(//file)",
        "sum(//file/@size)",
        "name()",
        "name(.)",
        "string()",
        "string(42)",
        "contains(@name, '.')",
        "starts-with(@name, 'a')",
        "concat('a','b')",
        "concat('a', 'b', 3, true())",
        "substring('abc', 1)",
        "substring('abc', 1, 2)",
        "substring-before(@name, '.')",
        "substring-after(@name, '.')",
        "string-length()",
        "string-length(@name)",
        "normalize-space()",
        "normalize-space(.)",
        "translate('abc', 'a', 'A')",
        "boolean(//file)",
        "true()",
        "false()",
        "not(@size)",
        "number()",
        "number(@size)",
        "floor(1.2)",
        "ceiling(1.2)",
        "round(1.2)",
    ] {
        accepted(source);
    }
}

#[test]
fn malformed_syntax_keeps_parser_byte_offsets() {
    for source in [
        "", "  ", "//file[", "///file", "1 +", "(@name", "//file[]", "count(,)", "'open",
    ] {
        let error = CompiledQuery::compile(source).unwrap_err();
        assert_eq!(error.kind(), Kind::Syntax, "{source:?}");
        assert!(source.is_char_boundary(error.offset().unwrap()));
        assert!(!error.message().is_empty());
    }
    let source = "//file[@name='café' and ";
    let error = CompiledQuery::compile(source).unwrap_err();
    assert_eq!(error.offset(), Some(source.len()));
}

#[test]
fn rejects_unknown_names_and_unsupported_xpath_features() {
    for (source, kind, token) in [
        ("//folder", Kind::UnknownEntryKind, "folder"),
        ("//File", Kind::UnknownEntryKind, "File"),
        ("//name", Kind::UnknownEntryKind, "name"),
        ("//file/@owner", Kind::UnknownAttribute, "@owner"),
        ("attribute::file", Kind::UnknownAttribute, "@file"),
        ("//file/@Name", Kind::UnknownAttribute, "@Name"),
        (
            "//file/following::file",
            Kind::UnsupportedAxis,
            "following::",
        ),
        (
            "//file/preceding::file",
            Kind::UnsupportedAxis,
            "preceding::",
        ),
        ("namespace::*", Kind::UnsupportedAxis, "namespace::"),
        ("//file/text()", Kind::UnsupportedNodeTest, "text()"),
        ("//comment()", Kind::UnsupportedNodeTest, "comment()"),
        (
            "processing-instruction('x')",
            Kind::UnsupportedNodeTest,
            "processing-instruction",
        ),
        ("$root", Kind::UnsupportedVariable, "$root"),
        ("$ns:root", Kind::UnsupportedVariable, "$ns:root"),
        ("//ns:file", Kind::UnsupportedNamespace, "ns:file"),
        ("//@ns:name", Kind::UnsupportedNamespace, "ns:name"),
        ("//ns:*", Kind::UnsupportedNamespace, "ns:*"),
        (
            "fs:contains(., 'x')",
            Kind::UnsupportedFunction,
            "fs:contains",
        ),
        ("ends-with('a','a')", Kind::UnsupportedFunction, "ends-with"),
        ("id('a')", Kind::UnsupportedFunction, "id()"),
        ("lang('en')", Kind::UnsupportedFunction, "lang()"),
        ("local-name()", Kind::UnsupportedFunction, "local-name"),
        (
            "namespace-uri()",
            Kind::UnsupportedFunction,
            "namespace-uri",
        ),
    ] {
        rejected(source, kind, token);
    }
}

#[test]
fn validates_arguments_predicates_and_every_operator_branch() {
    rejected(
        "true() or matches('a', 'a')",
        Kind::UnsupportedFunction,
        "matches",
    );
    rejected("false() and count()", Kind::InvalidArity, "count");
    for source in [
        "true() or @missing",
        "false() and @missing",
        "1 = @missing",
        "1 < @missing",
        "1 + @missing",
        "1 mod @missing",
        "-@missing",
        "@missing | //file",
        "//file | @missing",
        "count(//file[@missing])",
        "//file[1][@missing]",
        "//directory[file[@missing]]",
        "(//file)[1][@missing]/@name",
        "(//directory)//file/@missing",
        "concat('valid', 'also valid', string(@missing))",
    ] {
        rejected(source, Kind::UnknownAttribute, "@missing");
    }
}

#[test]
fn rejects_invalid_function_arity() {
    for source in [
        "position(1)",
        "last(1)",
        "true(1)",
        "false(1)",
        "count()",
        "count(., .)",
        "sum()",
        "name(., .)",
        "string(1, 2)",
        "string-length(1, 2)",
        "normalize-space(1, 2)",
        "number(1, 2)",
        "contains('a')",
        "starts-with()",
        "substring-before(1, 2, 3)",
        "substring-after()",
        "concat()",
        "concat('a')",
        "substring('a')",
        "substring('a', 1, 2, 3)",
        "translate('a','b')",
        "boolean()",
        "not(1, 2)",
        "floor()",
        "ceiling()",
        "round(1, 2)",
    ] {
        rejected(
            source,
            Kind::InvalidArity,
            source.split_once('(').unwrap().0,
        );
    }
}

#[test]
fn rejects_scalar_values_in_node_set_positions() {
    for (source, construct) in [
        ("sum(1)", "sum"),
        ("name('file')", "name"),
        ("count(false())", "count"),
        ("//file | 1", "|"),
        ("1 | //file", "|"),
        ("(42)[1]", "["),
        ("string(.)/file", "/"),
        ("true() or count(1 + 2)", "count"),
    ] {
        rejected(source, Kind::ExpectedNodeSet, construct);
    }
}

#[test]
fn diagnostics_skip_literals_and_use_utf8_byte_offsets() {
    let source = r#"//file[@name="café owner" and @owner]"#;
    let error = CompiledQuery::compile(source).unwrap_err();
    assert_eq!(error.offset(), source.rfind("owner"));
    assert!(error.to_string().contains("@owner"));
    let repeated = CompiledQuery::compile("count(.) + count()").unwrap_err();
    assert_eq!(repeated.kind(), Kind::InvalidArity);
    assert_eq!(repeated.offset(), None);
}

#[test]
fn compiled_queries_own_their_source_and_need_no_root() {
    fn assert_shareable<T: Send + Sync + 'static>() {}
    assert_shareable::<CompiledQuery>();
    let original = String::from("//directory[file[@name='Cargo.toml']]");
    let query = accepted(&original);
    drop(original);
    let cloned = query.clone();
    drop(query);
    assert_eq!(cloned, accepted("//directory[file[@name='Cargo.toml']]"));
}
