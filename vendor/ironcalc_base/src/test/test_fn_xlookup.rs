#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

// A return array wider than the lookup column gives the match's whole row,
// which spills (Apache POI xlookup.xlsx: XLOOKUP(B2,B5:B14,C5:D14)).
#[test]
fn a_wider_return_array_spills_the_matching_row() {
    let mut model = new_empty_model();
    for (r, (id, name, dept)) in [(1, "Ann", "HR"), (2, "Bob", "Finance"), (3, "Cy", "IT")]
        .iter()
        .enumerate()
    {
        let row = r + 1;
        model._set(&format!("A{row}"), &id.to_string());
        model._set(&format!("B{row}"), name);
        model._set(&format!("C{row}"), dept);
    }
    model._set("E1", "=XLOOKUP(2,A1:A3,B1:C3)");
    model._set("E3", "=XLOOKUP(9,A1:A3,B1:C3,\"none\")");
    model.evaluate();
    assert_eq!(model._get_text("E1"), "Bob");
    assert_eq!(model._get_text("F1"), "Finance");
    assert_eq!(model._get_text("E3"), "none");
}

#[test]
fn a_taller_return_array_spills_the_matching_column() {
    let mut model = new_empty_model();
    model._set("A1", "x");
    model._set("B1", "y");
    model._set("A2", "1");
    model._set("B2", "2");
    model._set("A3", "3");
    model._set("B3", "4");
    model._set("D1", "=XLOOKUP(\"y\",A1:B1,A2:B3)");
    // binary search returns the row as well
    model._set("E1", "=XLOOKUP(\"y\",A1:B1,A2:B3,,0,2)");
    model.evaluate();
    assert_eq!(model._get_text("D1"), "2");
    assert_eq!(model._get_text("D2"), "4");
    assert_eq!(model._get_text("E1"), "2");
    assert_eq!(model._get_text("E2"), "4");
}

#[test]
fn the_lookup_length_must_still_match() {
    let mut model = new_empty_model();
    model._set("A1", "1");
    model._set("A2", "2");
    model._set("D1", "=XLOOKUP(2,A1:A2,B1:C3)");
    model._set("D2", "=XLOOKUP(2,A1:A2,B1:B2)");
    model._set("B2", "ok");
    model.evaluate();
    assert_eq!(model._get_text("D1"), "#VALUE!");
    assert_eq!(model._get_text("D2"), "ok");
}
