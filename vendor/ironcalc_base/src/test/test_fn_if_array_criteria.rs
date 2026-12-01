#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

// A1:A5 = 1..5, B1:B5 = 10..50
fn model() -> crate::model::Model<'static> {
    let mut model = new_empty_model();
    for i in 1..=5 {
        model._set(&format!("A{i}"), &i.to_string());
        model._set(&format!("B{i}"), &(i * 10).to_string());
    }
    model
}

// A criterion written as an array gives one result per value and the formula
// spills, as in Excel 365 (#89 had only the first value at the top level).
#[test]
fn countif_averageif_spill_array_criteria() {
    let mut model = model();
    model._set("D1", r#"=AVERAGEIF(A1:A5,{">1","<3"})"#);
    model._set("D2", r#"=COUNTIF(A1:A5,{">1","<3"})"#);
    model._set("D3", r#"=AVERAGEIF(A1:A5,{">1","<3"},B1:B5)"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), "3.5");
    assert_eq!(model._get_text("E1"), "1.5");
    assert_eq!(model._get_text("D2"), "4");
    assert_eq!(model._get_text("E2"), "2");
    assert_eq!(model._get_text("D3"), "35");
    assert_eq!(model._get_text("E3"), "15");
}

#[test]
fn ifs_functions_spill_array_criteria() {
    let mut model = model();
    model._set("D1", r#"=COUNTIFS(A1:A5,{">1","<3"})"#);
    model._set("D2", r#"=SUMIFS(B1:B5,A1:A5,{">1";"<3"})"#);
    model._set("F1", r#"=MAXIFS(B1:B5,A1:A5,{">1","<3"})"#);
    model._set("F2", r#"=MINIFS(B1:B5,A1:A5,{">1","<3"})"#);
    model._set("F3", r#"=AVERAGEIFS(B1:B5,A1:A5,{">1","<3"})"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), "4");
    assert_eq!(model._get_text("E1"), "2");
    assert_eq!(model._get_text("D2"), "140");
    assert_eq!(model._get_text("D3"), "30");
    assert_eq!(model._get_text("F1"), "50");
    assert_eq!(model._get_text("G1"), "20");
    assert_eq!(model._get_text("F2"), "20");
    assert_eq!(model._get_text("G2"), "10");
    assert_eq!(model._get_text("F3"), "35");
    assert_eq!(model._get_text("G3"), "15");
}

#[test]
fn array_criteria_inside_functions_and_scalars_unchanged() {
    let mut model = model();
    model._set("D1", r#"=SUM(AVERAGEIF(A1:A5,{">1","<3"}))"#);
    model._set("D2", r#"=SUM(COUNTIF(A1:A5,{">1","<3"}))"#);
    model._set("D3", r#"=COUNTIF(A1:A5,{">1"})"#);
    model._set("D4", r#"=COUNTIF(A1:A5,">1")"#);
    model.evaluate();
    assert_eq!(model._get_text("D1"), "5");
    assert_eq!(model._get_text("D2"), "6");
    assert_eq!(model._get_text("D3"), "4");
    assert_eq!(model._get_text("E3"), "");
    assert_eq!(model._get_text("D4"), "4");
}
