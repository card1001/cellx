#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

// A1:A3 = 1,2,3 (criteria), B1:B3 = 10,20,30, C1:C3 = 100,200,300
fn model() -> crate::model::Model<'static> {
    let mut model = new_empty_model();
    for row in 1..=3 {
        model._set(&format!("A{row}"), &row.to_string());
        model._set(&format!("B{row}"), &(row * 10).to_string());
        model._set(&format!("C{row}"), &(row * 100).to_string());
    }
    model
}

#[test]
fn ifs_functions_need_ranges_of_one_shape() {
    let mut model = model();
    model._set("E1", r#"=SUMIFS(B1:B2,A1:A3,">0")"#);
    model._set("E2", r#"=AVERAGEIFS(B1:B3,A1:A2,">0")"#);
    model._set("E3", r#"=COUNTIFS(A1:A3,">0",B1:B2,">0")"#);
    model._set("E4", r#"=MINIFS(B1:C3,A1:A3,">0")"#);
    model._set("E5", r#"=MAXIFS(B1:B3,A1:A3,">0",C1:C2,">0")"#);
    model._set("E6", r#"=SUMIFS(B1:B3,A1:A3,">1",C1:C3,"<300")"#);
    model._set("E7", r#"=COUNTIFS(A1:A3,">1",B1:B3,">0")"#);
    model.evaluate();
    for cell in ["E1", "E2", "E3", "E4", "E5"] {
        assert_eq!(model._get_text(cell), "#VALUE!", "{cell}");
    }
    assert_eq!(model._get_text("E6"), "20");
    assert_eq!(model._get_text("E7"), "2");
}

#[test]
fn sumif_reads_sum_range_in_shape_of_criteria_range() {
    let mut model = model();
    // B1 alone stands for B1:B3; B1:B2 too; a larger sum range is cut.
    model._set("E1", r#"=SUMIF(A1:A3,">1",B1)"#);
    model._set("E2", r#"=SUMIF(A1:A3,">0",B1:B2)"#);
    model._set("E3", r#"=SUMIF(A1:A2,">0",B1:B3)"#);
    model._set("E4", r#"=AVERAGEIF(A1:A3,">1",C1)"#);
    model._set("E5", r#"=SUMIF(A1:A3,{">1",">2"},B1)"#);
    model._set("E7", r#"=AVERAGEIF(A1:A3,{">1",">2"},C1)"#);
    model._set("E8", r#"=COUNTIF(A2,">1")"#);
    model.evaluate();
    assert_eq!(model._get_text("E1"), "50");
    assert_eq!(model._get_text("E2"), "60");
    assert_eq!(model._get_text("E3"), "30");
    assert_eq!(model._get_text("E4"), "250");
    assert_eq!(model._get_text("E5"), "50");
    assert_eq!(model._get_text("F5"), "30");
    assert_eq!(model._get_text("E7"), "250");
    assert_eq!(model._get_text("E8"), "1");
}
