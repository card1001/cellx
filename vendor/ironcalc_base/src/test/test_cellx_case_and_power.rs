#![allow(clippy::unwrap_used)]
// IronCalc's UPPER_LOWER_issue_1823.xlsx and POWER_issue_1828.xlsx (values
// Excel saved).
use crate::test::util::new_empty_model;

#[test]
fn case_changes_one_character_for_one() {
    let mut model = new_empty_model();
    for (cell, formula) in [
        ("B1", r#"=UPPER("straße")"#),
        ("B2", "=UPPER(\"\u{fb01}x\")"),
        ("B3", "=UPPER(\"\u{149}\")"),
        ("B4", "=UPPER(\"\u{1c6}\")"),
        ("B5", r#"=UPPER("hello WORLD")"#),
        ("B6", r#"=LEN(UPPER("ß"))"#),
        ("B7", r#"=PROPER("ß")"#),
        ("B8", "=PROPER(\"\u{fb01}sh\")"),
        ("B9", r#"=PROPER("aß ßa")"#),
        ("B10", "=PROPER(\"x\u{130}\")"),
        ("B11", "=PROPER(\"\u{1c6}x\")"),
        ("B12", r#"=PROPER("it's a test")"#),
        ("B13", "=LOWER(\"A\u{130}B\")"),
        ("B14", "=LOWER(\"\u{391}\u{3a3}\")"),
        ("B15", "=LEN(LOWER(\"\u{130}\"))"),
        ("B16", "=LOWER(\"\u{3a3}\u{391} \u{391}\u{3a3}\u{391}\")"),
        ("B17", "=PROPER(TRUE)"),
    ] {
        model._set(cell, formula);
    }
    model.evaluate();
    assert_eq!(model._get_text("B1"), "STRAßE");
    assert_eq!(model._get_text("B2"), "\u{fb01}X");
    assert_eq!(model._get_text("B3"), "\u{149}");
    assert_eq!(model._get_text("B4"), "\u{1c4}");
    assert_eq!(model._get_text("B5"), "HELLO WORLD");
    assert_eq!(model._get_text("B6"), "1");
    assert_eq!(model._get_text("B7"), "ß");
    assert_eq!(model._get_text("B8"), "\u{fb01}sh");
    assert_eq!(model._get_text("B9"), "Aß ßa");
    assert_eq!(model._get_text("B10"), "Xi");
    assert_eq!(model._get_text("B11"), "\u{1c4}x");
    assert_eq!(model._get_text("B12"), "It'S A Test");
    assert_eq!(model._get_text("B13"), "aib");
    assert_eq!(model._get_text("B14"), "ας");
    assert_eq!(model._get_text("B15"), "1");
    assert_eq!(model._get_text("B16"), "σα ασα");
    assert_eq!(model._get_text("B17"), "True");
}

#[test]
fn power_overflow_is_num_unless_the_exponent_is_negative() {
    let mut model = new_empty_model();
    let cases = [
        ("=POWER(10,400)", "#NUM!"),
        ("=10^400", "#NUM!"),
        ("=POWER(-10,401)", "#NUM!"),
        ("=(-10)^400", "#NUM!"),
        ("=POWER(2,1024)", "#NUM!"),
        ("=POWER(1.0000001,10000000000)", "#NUM!"),
        ("=POWER(0.5,-2000)", "#DIV/0!"),
        ("=0.1^(-400)", "#DIV/0!"),
        ("=POWER(-1E-200,-3)", "#DIV/0!"),
        ("=POWER(0,-0.5)", "#DIV/0!"),
        ("=0^-1", "#DIV/0!"),
        ("=POWER(2,10)", "1024"),
        ("=POWER(-4,0.5)", "#NUM!"),
        ("=POWER(0,0)", "#NUM!"),
    ];
    for (i, (formula, _)) in cases.iter().enumerate() {
        model._set(&format!("A{}", i + 1), formula);
    }
    model.evaluate();
    for (i, (formula, want)) in cases.iter().enumerate() {
        assert_eq!(model._get_text(&format!("A{}", i + 1)), *want, "{formula}");
    }
}

#[test]
fn exact_integer_power_and_boolean_array_arguments() {
    assert_eq!(crate::arithmetic::power(1000004.0, 3.0).unwrap(), 1000004_i128.pow(3) as f64);
    let mut model = new_empty_model();
    model._set("A1", "1");
    model._set("A2", "-1");
    model._set("B1", "=AVERAGE(A1:A2>0)");
    model._set("B2", "=AVERAGE(TRUE,3)");
    model._set("B3", "=AVERAGE(--(A1:A2>0))");
    model.evaluate();
    assert_eq!(model._get_text("B1"), "#DIV/0!");
    assert_eq!(model._get_text("B2"), "2");
    assert_eq!(model._get_text("B3"), "0.5");
}
