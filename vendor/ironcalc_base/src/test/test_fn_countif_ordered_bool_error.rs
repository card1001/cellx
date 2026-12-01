#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

// A1:A8 = TRUE, FALSE, TRUE, 1, "TRUE", #N/A, #DIV/0!, #NAME?
fn model() -> crate::model::Model<'static> {
    let mut model = new_empty_model();
    model._set("A1", "TRUE");
    model._set("A2", "FALSE");
    model._set("A3", "=TRUE");
    model._set("A4", "1");
    model._set("A5", "'TRUE");
    model._set("A6", "=NA()");
    model._set("A7", "=1/0");
    model._set("A8", "=XYZ()");
    model
}

#[test]
fn ordered_criteria_on_booleans_match_booleans_only() {
    let mut model = model();
    model._set("C1", r#"=COUNTIF(A1:A8,"<=TRUE")"#);
    model._set("C2", r#"=COUNTIF(A1:A8,">FALSE")"#);
    model._set("C3", r#"=COUNTIF(A1:A8,"<true")"#);
    model._set("C4", r#"=COUNTIF(A1:A8,">=FALSE")"#);
    model._set("C5", r#"=COUNTIF(A1:A8,">TRUE")"#);
    model.evaluate();
    assert_eq!(model._get_text("C1"), "3");
    assert_eq!(model._get_text("C2"), "2");
    assert_eq!(model._get_text("C3"), "1");
    assert_eq!(model._get_text("C4"), "3");
    assert_eq!(model._get_text("C5"), "0");
}

#[test]
fn ordered_criteria_on_errors_follow_error_codes() {
    let mut model = model();
    // #DIV/0! < #NAME? < #N/A
    model._set("C1", r#"=COUNTIF(A1:A8,"<#N/A")"#);
    model._set("C2", r#"=COUNTIF(A1:A8,">#DIV/0!")"#);
    model._set("C3", r#"=COUNTIF(A1:A8,"<=#NAME?")"#);
    model._set("C4", r#"=COUNTIF(A1:A8,">=#n/a")"#);
    model._set("C5", r#"=COUNTIF(A1:A8,"<#NULL!")"#);
    model.evaluate();
    assert_eq!(model._get_text("C1"), "2");
    assert_eq!(model._get_text("C2"), "2");
    assert_eq!(model._get_text("C3"), "2");
    assert_eq!(model._get_text("C4"), "1");
    assert_eq!(model._get_text("C5"), "0");
}
