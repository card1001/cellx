#![allow(clippy::unwrap_used)]
use crate::test::util::new_empty_model;

// Excel's results, as recorded in Apache POI's FormulaEvalTestData.

#[test]
fn statistics_count_direct_logical_and_numeric_text() {
    let mut model = new_empty_model();
    model._set("A1", r#"=VAR("1","2")"#);
    model._set("A2", "=VARP(TRUE,FALSE,TRUE)");
    model._set("A3", r#"=STDEV("1","2")"#);
    model._set("A4", r#"=SUMSQ("2","3",4)"#);
    model._set("A5", "=SUMSQ(TRUE,TRUE,FALSE)");
    model._set("A6", r#"=DEVSQ("1","2",2)"#);
    model._set("A7", "=AVEDEV(TRUE,FALSE)");
    model._set("A8", r#"=SUMSQ("x",1)"#);
    // Through a reference, logical values and text are still ignored.
    model._set("B1", "TRUE");
    model._set("B2", "'3");
    model._set("A9", "=SUMSQ(B1,B2,2)");
    model._set("A10", "=DEVSQ(B1:B2)");
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"0.5");
    assert_eq!(model._get_text("A2"), *"0.222222222");
    assert_eq!(model._get_text("A3"), *"0.707106781");
    assert_eq!(model._get_text("A4"), *"29");
    assert_eq!(model._get_text("A5"), *"2");
    assert_eq!(model._get_text("A6"), *"0.666666667");
    assert_eq!(model._get_text("A7"), *"0.5");
    assert_eq!(model._get_text("A8"), *"#VALUE!");
    assert_eq!(model._get_text("A9"), *"4");
    assert_eq!(model._get_text("A10"), *"#NUM!");
}

#[test]
fn left_right_take_logical_and_numeric_text_counts() {
    let mut model = new_empty_model();
    model._set("A1", r#"=LEFT("a string","6")"#);
    model._set("A2", r#"=LEFT("a string",TRUE)"#);
    model._set("A3", r#"=RIGHT("a string","6")"#);
    model._set("A4", r#"=RIGHT("a string","x")"#);
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"a stri");
    assert_eq!(model._get_text("A2"), *"a");
    assert_eq!(model._get_text("A3"), *"string");
    assert_eq!(model._get_text("A4"), *"#VALUE!");
}

#[test]
fn sumx_functions_pair_values_in_reading_order() {
    let mut model = new_empty_model();
    for (cell, value) in [
        ("A1", "1"), ("B1", "2"), ("A2", "3"), ("B2", "x"), ("A3", "5"), ("B3", "6"),
        ("C1", "1"), ("C2", "1"), ("C3", "1"), ("C4", "1"), ("C5", "1"), ("C6", "1"),
    ] {
        model._set(cell, value);
    }
    model._set("D1", "=1/0");
    model._set("E1", "=SUMXMY2(2,4)");
    // A 3x2 range pairs with a 6x1 one: (1,1) (2,1) (3,1) (x,1) (5,1) (6,1).
    model._set("E2", "=SUMX2PY2(A1:B3,C1:C6)");
    model._set("E3", "=SUMX2MY2(A1:A3,C1:C2)");
    model._set("E4", "=SUMXMY2(A1:A2,D1:D2)");
    // The pair with text is left out, not counted as 0.
    model._set("E5", "=SUMX2MY2(A2:B2,C1:C2)");
    model.evaluate();
    assert_eq!(model._get_text("E1"), *"4");
    assert_eq!(model._get_text("E2"), *"80");
    assert_eq!(model._get_text("E3"), *"#N/A");
    assert_eq!(model._get_text("E4"), *"#DIV/0!");
    assert_eq!(model._get_text("E5"), *"8");
}

#[test]
fn sumx_functions_without_number_pairs() {
    let mut model = new_empty_model();
    model._set("A1", "1");
    model._set("B2", "2");
    model._set("C1", "=SUMXMY2(A1:A2,B1:B2)");
    model.evaluate();
    assert_eq!(model._get_text("C1"), *"#DIV/0!");
}
