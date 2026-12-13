#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

// The expected values are the ones Excel stored in IronCalc's
// UNION_INTERSECTION.xlsx for the same shapes of formula.
#[test]
fn union_areas_index_and_intersection() {
    let mut model = new_empty_model();
    for row in 1..=10 {
        model._set(&format!("A{row}"), &row.to_string());
        model._set(&format!("C{row}"), &(row * 10).to_string());
    }
    model._set("E1", "=AREAS((A1:A10,C1:C10,A1:A3))");
    model._set("E2", "=AREAS(A1:C10)");
    model._set("E3", "=INDEX((A1:A10,C1:C10),3,1,2)");
    model._set("E4", "=INDEX((A1:A10,C1:C10),3)");
    model._set("E5", "=INDEX((A1:A10,C1:C10),1,1,3)");
    model._set("E6", "=SUM((A1:A10,C1:C10) A7:F7)");
    model._set("E7", "=SUM((A1:A5,A6:A10) A4:A8)");
    model._set("E8", "=SUM((A1:A5,C1:C5) F1:F9)");
    model._set("E9", "=(A1:A5,C1:C5) A2:C2");
    model._set("E10", "=PRODUCT((A1:A3,C1))");
    model.evaluate();

    assert_eq!(model._get_text("E1"), *"3");
    assert_eq!(model._get_text("E2"), *"1");
    assert_eq!(model._get_text("E3"), *"30");
    assert_eq!(model._get_text("E4"), *"3");
    assert_eq!(model._get_text("E5"), *"#REF!");
    assert_eq!(model._get_text("E6"), *"77");
    assert_eq!(model._get_text("E7"), *"30");
    assert_eq!(model._get_text("E8"), *"#NULL!");
    assert_eq!(model._get_text("E9"), *"#VALUE!");
    assert_eq!(model._get_text("E10"), *"60");
    assert_eq!(model._get_formula("E6"), *"=SUM((A1:A10,C1:C10) A7:F7)");
}

#[test]
fn union_on_different_sheets_is_value_error() {
    let mut model = new_empty_model();
    model.new_sheet();
    model._set("A1", "1");
    model._set("Sheet2!A1", "2");
    model._set("B1", "=SUM(A1,Sheet2!A1)");
    model._set("B2", "=SUM((A1,Sheet2!A1))");
    model._set("B3", "=AREAS((A1,Sheet2!A1))");
    model.evaluate();

    assert_eq!(model._get_text("B1"), *"3");
    assert_eq!(model._get_text("B2"), *"#VALUE!");
    assert_eq!(model._get_text("B3"), *"#VALUE!");
}

#[test]
fn defined_name_that_is_a_union() {
    let mut model = new_empty_model();
    for (cell, value) in [("A1", "1"), ("B2", "2"), ("D6", "3"), ("E7", "4")] {
        model._set(cell, value);
    }
    model
        .new_defined_name("multi", None, "Sheet1!$A$1:$B$2,Sheet1!$D$6:$E$7")
        .unwrap();
    model._set("G1", "=SUM(multi)");
    model._set("G2", "=AREAS(multi)");
    model._set("G3", "=SUM(multi B2:D6)");
    model._set("G4", "=multi");
    model._set("G5", "=multi B2:D7");
    model._set("G6", "=INDEX(multi,2,2,2)");
    model.evaluate();

    assert_eq!(model._get_text("G1"), *"10");
    assert_eq!(model._get_text("G2"), *"2");
    assert_eq!(model._get_text("G3"), *"5");
    assert_eq!(model._get_text("G4"), *"#VALUE!");
    assert_eq!(model._get_text("G5"), *"#VALUE!");
    assert_eq!(model._get_text("G6"), *"4");
}

// IronCalc UNION_INTERSECTION.xlsx, sheet Names: a union saved in a cell
// without parentheses is #VALUE! (E23, C25, H22), not its first reference;
// intersection binds tighter than union (H34 = 16, H35 = 12).
#[test]
fn union_without_parentheses() {
    let mut model = new_empty_model();
    for row in 1..=10 {
        model._set(&format!("A{row}"), &row.to_string());
    }
    model._set("B1", "5");
    model._set("C1", "=A1,B1");
    model._set("C2", "=A1:B2,D6:E7");
    model._set("C3", "=A1:A5,A6:A10 A4:A8");
    model._set("C4", "=SUM((A1:A5,A6:A10 A4:A8))");
    model._set("C5", "=SUM((A1:A5,A6:A10) A4:A8)");
    model._set("C6", "=SUM(A1,B1)");
    model._set("C7", "=A1");
    model.evaluate();

    assert_eq!(model._get_text("C1"), *"#VALUE!");
    assert_eq!(model._get_text("C2"), *"#VALUE!");
    assert_eq!(model._get_text("C3"), *"#VALUE!");
    assert_eq!(model._get_text("C4"), *"36");
    assert_eq!(model._get_text("C5"), *"30");
    assert_eq!(model._get_text("C6"), *"6");
    assert_eq!(model._get_text("C7"), *"1");
    assert_eq!(model._get_formula("C1"), *"=(A1,B1)");
}

#[test]
fn statistics_keep_the_error_of_an_array() {
    let mut model = new_empty_model();
    model._set("A1", "1");
    model._set("A2", "10");
    for (i, formula) in [
        "=LARGE(A1:A2/(A1:A2>5),1)",
        "=SMALL(A1:A2/(A1:A2>5),1)",
        "=PERCENTILE.INC(A1:A2/(A1:A2>5),0.5)",
        "=QUARTILE.INC(A1:A2/(A1:A2>5),2)",
        "=MODE.SNGL(A1:A2/(A1:A2>5))",
    ]
    .into_iter()
    .enumerate()
    {
        model._set(&format!("C{}", i + 1), formula);
    }
    model.evaluate();

    for i in 1..=5 {
        assert_eq!(model._get_text(&format!("C{i}")), *"#DIV/0!");
    }
}
