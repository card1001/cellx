#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

// Excel gives one value per cell (IronCalc IS_family_array.xlsx).
#[test]
fn isformula_spills_over_ranges() {
    let mut model = new_empty_model();
    model._set("A1", "1");
    model._set("A2", "=1+1");
    // A3 empty
    model._set("A4", "=NA()");
    model._set("B1", "=1");
    model._set("C1", "=ISFORMULA(A1:A4)");
    model._set("D1", "=ISFORMULA(A1:B2)");
    model._set("F1", "=SUMPRODUCT(--ISFORMULA(A1:B4))");
    model._set("F2", "=ISFORMULA(A2)");
    model._set("F3", "=ISFORMULA(A1)");
    model._set("F4", "=ISFORMULA(@A1:A4)");
    model.evaluate();
    assert_eq!(model._get_text("C1"), *"FALSE");
    assert_eq!(model._get_text("C2"), *"TRUE");
    assert_eq!(model._get_text("C3"), *"FALSE");
    assert_eq!(model._get_text("C4"), *"TRUE");
    assert_eq!(model._get_text("D1"), *"FALSE");
    assert_eq!(model._get_text("E1"), *"TRUE");
    assert_eq!(model._get_text("D2"), *"TRUE");
    assert_eq!(model._get_text("E2"), *"FALSE");
    assert_eq!(model._get_text("F1"), *"3");
    assert_eq!(model._get_text("F2"), *"TRUE");
    assert_eq!(model._get_text("F3"), *"FALSE");
    // F4 is in row 4: the intersection is A4.
    assert_eq!(model._get_text("F4"), *"TRUE");
}
