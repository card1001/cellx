#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

// Excel values from IronCalc's SMALL_LARGE_issue_1815.xlsx.
#[test]
fn fractional_and_coerced_k() {
    let mut model = new_empty_model();
    for (c, v) in [("B1", "1"), ("B2", "3"), ("B3", "5"), ("B4", "8")] {
        model._set(c, v);
    }
    model._set("C1", "1.2");
    model._set("C2", "TRUE");
    model._set("C3", "FALSE");
    model._set("C4", "'2");
    let cases = [
        ("LARGE(B1:B4,0)", "#NUM!"),
        ("SMALL(B1:B4,0.5)", "#NUM!"),
        ("LARGE(B1:B4,0.999)", "#NUM!"),
        ("LARGE(B1:B4,1)", "8"),
        ("LARGE(B1:B4,1.2)", "5"),
        ("SMALL(B1:B4,1.2)", "1"),
        ("SMALL(B1:B4,1.9)", "1"),
        ("LARGE(B1:B4,2.5)", "3"),
        ("SMALL(B1:B4,2.5)", "3"),
        ("LARGE(B1:B4,3.999)", "1"),
        ("SMALL(B1:B4,3.999)", "5"),
        ("SMALL(B1:B4,4)", "8"),
        ("LARGE(B1:B4,4.0001)", "#NUM!"),
        ("SMALL(B1:B4,-3.2)", "#NUM!"),
        ("LARGE(B1:B4,TRUE)", "8"),
        ("SMALL(B1:B4,FALSE)", "#NUM!"),
        ("LARGE(B1:B4,\"2\")", "5"),
        ("SMALL(B1:B4,\"abc\")", "#VALUE!"),
        ("LARGE(B1:B4,C1)", "5"),
        ("LARGE(B1:B4,C2)", "8"),
        ("SMALL(B1:B4,C3)", "#NUM!"),
        ("LARGE(B1:B4,C4)", "5"),
        ("SMALL(B1:B4,C5)", "#NUM!"),
        ("SMALL(B1:B4,)", "#NUM!"),
        ("LARGE(B1:B4,1/0)", "#DIV/0!"),
        ("SMALL(B1:B4,NA())", "#N/A"),
        ("LARGE({8,1,5,3},1.5)", "5"),
        ("SMALL({8,1,5,3},1.9)", "1"),
    ];
    for (i, (formula, _)) in cases.iter().enumerate() {
        model._set(&format!("E{}", i + 1), &format!("={formula}"));
    }
    model.evaluate();
    for (i, (formula, expected)) in cases.iter().enumerate() {
        assert_eq!(model._get_text(&format!("E{}", i + 1)), *expected, "{formula}");
    }
}
