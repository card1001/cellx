#![allow(clippy::unwrap_used)]
use crate::test::util::new_empty_model;

// IronCalc's CORREL_SLOPE_INTERCEPT_RSQ_STEYX_issue_1827.xlsx: x and y shifted
// by 1e9 keep the statistics of the small values (Excel's saved results).
#[test]
fn regression_functions_keep_the_spread_of_large_close_values() {
    let mut model = new_empty_model();
    let x = [1, 2, 3, 4, 5];
    let y = [4, 3, 5, 5, 8];
    for i in 0..5 {
        model._set(&format!("A{}", i + 1), &(1_000_000_000 + x[i]).to_string());
        model._set(&format!("B{}", i + 1), &(1_000_000_000 + y[i]).to_string());
        model._set(&format!("C{}", i + 1), "7");
    }
    model._set("D1", "=CORREL(A1:A5,B1:B5)");
    model._set("D2", "=PEARSON(A1:A5,B1:B5)");
    model._set("D3", "=RSQ(B1:B5,A1:A5)");
    model._set("D4", "=SLOPE(B1:B5,A1:A5)");
    model._set("D5", "=INTERCEPT(B1:B5,A1:A5)");
    model._set("D6", "=STEYX(B1:B5,A1:A5)");
    model._set("D7", "=FORECAST(1000000006,B1:B5,A1:A5)-1000000000");
    model._set("D8", "=SLOPE(B1:B5,C1:C5)");
    model._set("D9", "=CORREL(C1:C5,B1:B5)");
    model.evaluate();
    assert_eq!(model._get_text("D1"), *"0.845154255");
    assert_eq!(model._get_text("D2"), *"0.845154255");
    assert_eq!(model._get_text("D3"), *"0.714285714");
    assert_eq!(model._get_text("D4"), *"1");
    assert_eq!(model._get_text("D5"), *"2");
    assert_eq!(model._get_text("D6"), *"1.154700538");
    assert_eq!(model._get_text("D7"), *"8");
    // All x equal: no slope, no correlation.
    assert_eq!(model._get_text("D8"), *"#DIV/0!");
    assert_eq!(model._get_text("D9"), *"#DIV/0!");
}
