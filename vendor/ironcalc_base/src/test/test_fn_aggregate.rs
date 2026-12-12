#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

// Values Excel saved in IronCalc's calc_tests/MATH_AND_TRIGONOMETRY/AGGREGATE.xlsx.
#[test]
fn aggregate_options_leave_out_nested_hidden_and_errors() {
    let mut model = new_empty_model();
    // A1:A10 = 4, 8, #DIV/0!, 16, 23, #N/A, 8, 7, 1, 30 with row 4 hidden
    for (row, value) in ["4", "8", "=1/0", "16", "23", "=NA()", "8", "7", "1", "30"]
        .iter()
        .enumerate()
    {
        model._set(&format!("A{}", row + 1), value);
    }
    model.set_row_hidden(0, 4, true).unwrap();
    // B1:B6 = 4, 8, SUBTOTAL, 16, AGGREGATE, 1
    model._set("B1", "4");
    model._set("B2", "8");
    model._set("B3", "=SUBTOTAL(9,B1:B2)");
    model._set("B4", "16");
    model._set("B5", "=AGGREGATE(9,4,B4)");
    model._set("B6", "1");

    model._set("C1", "=AGGREGATE(9,0,A1:A10)");
    model._set("C2", "=AGGREGATE(9,6,A1:A10)");
    model._set("C3", "=AGGREGATE(9,7,A1:A10)");
    model._set("C4", "=AGGREGATE(14,6,A1:A10,2)");
    model._set("C5", "=AGGREGATE(14,7,A1:A10,2)");
    model._set("C6", "=AGGREGATE(9,0,B1:B6)");
    model._set("C7", "=AGGREGATE(9,4,B1:B6)");
    model._set("C8", "=AGGREGATE(3,6,A1:A10)");
    model._set("C9", "=AGGREGATE(2,6,A1:A10)");
    model._set("C10", "=AGGREGATE(1,6,A1:A10)");
    model._set("C11", "=AGGREGATE(12,6,A1:A10)");
    model._set("C12", "=AGGREGATE(13,6,A1:A10)");
    model._set("C13", "=AGGREGATE(15,6,A1:A10,2.7)");
    model._set("C14", "=AGGREGATE(17,6,A1:A10,1)");
    model._set("C15", "=AGGREGATE(19,6,A1:A10,3)");
    model._set("C16", "=AGGREGATE(14,6,A1:A10/(A1:A10>5),2)");
    model._set("C17", "=AGGREGATE(4,6,A1:A10,B1:B2)");
    model.evaluate();

    assert_eq!(model._get_text("C1"), *"#DIV/0!");
    assert_eq!(model._get_text("C2"), *"97");
    assert_eq!(model._get_text("C3"), *"81");
    assert_eq!(model._get_text("C4"), *"23");
    assert_eq!(model._get_text("C5"), *"23");
    // nested SUBTOTAL and AGGREGATE are left out with options 0-3
    assert_eq!(model._get_text("C6"), *"29");
    assert_eq!(model._get_text("C7"), *"57");
    assert_eq!(model._get_text("C8"), *"8");
    assert_eq!(model._get_text("C9"), *"8");
    assert_eq!(model._get_text("C10"), *"12.125");
    assert_eq!(model._get_text("C11"), *"8");
    assert_eq!(model._get_text("C12"), *"8");
    assert_eq!(model._get_text("C13"), *"4");
    assert_eq!(model._get_text("C14"), *"6.25");
    assert_eq!(model._get_text("C15"), *"21.25");
    assert_eq!(model._get_text("C16"), *"23");
    assert_eq!(model._get_text("C17"), *"30");
}

#[test]
fn aggregate_checks_its_arguments() {
    let mut model = new_empty_model();
    model._set("A1", "4");
    model._set("A2", "8");
    model._set("A3", "15");
    model._set("D1", "TRUE");
    model._set("B1", "=AGGREGATE(0,0,A1:A3)");
    model._set("B2", "=AGGREGATE(20,0,A1:A3)");
    model._set("B3", "=AGGREGATE(9,8,A1:A3)");
    model._set("B4", "=AGGREGATE(9,-1,A1:A3)");
    model._set("B5", "=AGGREGATE(\"9\",6.9,A1:A3)");
    model._set("B6", "=AGGREGATE(9,,A1:A3)");
    model._set("B7", "=AGGREGATE(9,\"text\",A1:A3)");
    model._set("B8", "=AGGREGATE(9,NA(),A1:A3)");
    model._set("B9", "=AGGREGATE(14,0,A1:A3)");
    model._set("B10", "=AGGREGATE(14,0,A1:A3,4)");
    model._set("B11", "=AGGREGATE(14,0,C1:C3,1)");
    model._set("B12", "=AGGREGATE(1,0,C1:C3)");
    model._set("B13", "=AGGREGATE(9,D1,A1:A3)");
    model._set("B14", "=AGGREGATE(9,0,A1:A3)");
    model.evaluate();
    assert_eq!(model._get_text("B1"), *"#VALUE!");
    assert_eq!(model._get_text("B2"), *"#VALUE!");
    assert_eq!(model._get_text("B3"), *"#VALUE!");
    assert_eq!(model._get_text("B4"), *"#VALUE!");
    assert_eq!(model._get_text("B5"), *"27");
    assert_eq!(model._get_text("B6"), *"27");
    assert_eq!(model._get_text("B7"), *"#VALUE!");
    assert_eq!(model._get_text("B8"), *"#N/A");
    assert_eq!(model._get_text("B9"), *"#VALUE!");
    assert_eq!(model._get_text("B10"), *"#NUM!");
    assert_eq!(model._get_text("B11"), *"#NUM!");
    assert_eq!(model._get_text("B12"), *"#DIV/0!");
    assert_eq!(model._get_text("B13"), *"27");
    assert_eq!(model._get_text("B14"), *"27");
    assert_eq!(model._get_formula("B14"), *"=AGGREGATE(9,0,A1:A3)");
}
