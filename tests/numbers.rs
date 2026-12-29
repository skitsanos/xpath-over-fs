mod common;
use common::Reference;
use std::process::Command;
use xpath_over_fs::{CompiledQuery, QueryLimits, QueryValue};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn rounding_does_not_change_integer_or_cross_nearby_tie() -> TestResult {
    let fixture = Reference::new()?;
    for (expression, expected) in [
        ("round(0.49999999999999994)", 0.0_f64),
        ("round(4503599627370497)", 4503599627370497.0),
        ("round(-4503599627370497)", -4503599627370497.0),
        ("round(1.5)", 2.0),
        ("round(-1.5)", -1.0),
        ("round(-0.5)", -0.0),
        ("round(-0.5000000000000001)", -1.0),
        ("round(-0)", -0.0),
        ("round(0)", 0.0),
        ("1 div round(-0)", f64::NEG_INFINITY),
        ("round(1 div 0)", f64::INFINITY),
        ("round(-1 div 0)", f64::NEG_INFINITY),
        ("round(0 div 0)", f64::NAN),
        ("count(//file[round(0.49999999999999994)])", 0.0),
        ("count(//file[round(0.5)])", 4.0),
        ("count(//file[round(@size div 10)])", 0.0),
        ("sum(//other/@size)", 0.0),
        ("sum(//file[@size=0]/@size)", 0.0),
    ] {
        let q = CompiledQuery::compile(expression)?;
        for value in [
            q.evaluate(&fixture.root)?,
            q.evaluate_reference_with_stats(&fixture.root, QueryLimits::default())?
                .0,
        ] {
            let QueryValue::Number(n) = value else {
                panic!("{expression}")
            };
            assert!(
                n.to_bits() == expected.to_bits() || (n.is_nan() && expected.is_nan()),
                "{expression} returned {n}"
            );
        }
    }
    Ok(())
}

#[test]
fn substring_uses_xpath_rounding_at_both_boundaries() -> TestResult {
    let fixture = Reference::new()?;
    for (source, expected) in [
        ("substring('abc', 1, 0.49999999999999994)", ""),
        ("substring('abc', 0.49999999999999994, 2)", "a"),
        ("substring('abc', 0.5, 2)", "ab"),
        ("substring('abc', -4503599627370497, 4503599627370499)", "a"),
        ("string(round(-0.3))", "0"),
    ] {
        let q = CompiledQuery::compile(source)?;
        let value = QueryValue::String(expected.into());
        assert_eq!(q.evaluate(&fixture.root)?, value, "{source}");
        assert_eq!(
            q.evaluate_reference_with_stats(&fixture.root, QueryLimits::default())?
                .0,
            value
        );
    }
    Ok(())
}

#[test]
fn numeric_command_output_uses_xpath_zero_spelling() -> TestResult {
    let fixture = Reference::new()?;
    for (source, text) in [
        ("-0", "0"),
        ("sum(//other/@size)", "0"),
        ("1 div round(-0)", "-Infinity"),
        ("round(4503599627370497)", "4503599627370497"),
        ("count(//file[round(0.49999999999999994)])", "0"),
        ("substring('abc',1,0.49999999999999994)", ""),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_xpath-over-fs"))
            .arg(&fixture.root)
            .arg(source)
            .output()?;
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, format!("{text}\n").as_bytes());
    }
    Ok(())
}
