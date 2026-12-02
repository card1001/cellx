#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

#[test]
fn value_spills_over_ranges_and_arrays() {
    let mut model = new_empty_model();
    model._set("A1", "'12");
    model._set("A2", "'1,000");
    model._set("A3", "TRUE");
    // A4 empty
    model._set("A5", "'abc");
    model._set("B1", "=VALUE(A1:A5)");
    model._set("C1", r#"=VALUE({"1","$2.5";"3%",#N/A})"#);
    model._set("E1", "=SUM(VALUE(A1:A2))");
    model._set("E2", r#"=VALUE("7")"#);
    model._set("E3", "=VALUE(1/0)");
    model._set("F1", "=VALUE(@A1:A2)");
    model.evaluate();
    assert_eq!(model._get_text("B1"), *"12");
    assert_eq!(model._get_text("B2"), *"1000");
    assert_eq!(model._get_text("B3"), *"#VALUE!");
    assert_eq!(model._get_text("B4"), *"0");
    assert_eq!(model._get_text("B5"), *"#VALUE!");
    assert_eq!(model._get_text("C1"), *"1");
    assert_eq!(model._get_text("D1"), *"2.5");
    assert_eq!(model._get_text("C2"), *"0.03");
    assert_eq!(model._get_text("D2"), *"#N/A");
    assert_eq!(model._get_text("E1"), *"1012");
    assert_eq!(model._get_text("E2"), *"7");
    assert_eq!(model._get_text("E3"), *"#DIV/0!");
    assert_eq!(model._get_text("F1"), *"12");
}

#[test]
fn valuetotext_spills_and_strict_format() {
    let mut model = new_empty_model();
    model._set("A1", "hi");
    model._set("A2", "3.5");
    model._set("A3", "TRUE");
    model._set("A4", "=1/0");
    model._set("B1", "=VALUETOTEXT(A1:A4)");
    model._set("C1", "=VALUETOTEXT(A1:A4,1)");
    model._set("D1", r#"=VALUETOTEXT("say ""x""",1)"#);
    model._set("D2", "=VALUETOTEXT(A1,0)");
    model._set("D3", "=VALUETOTEXT(A1,2)");
    model._set("D4", "=VALUETOTEXT(1/0)");
    model._set("D5", "=VALUETOTEXT(A4,1)");
    model.evaluate();
    assert_eq!(model._get_text("B1"), *"hi");
    assert_eq!(model._get_text("B2"), *"3.5");
    assert_eq!(model._get_text("B3"), *"TRUE");
    assert_eq!(model._get_text("B4"), *"#DIV/0!");
    assert_eq!(model._get_text("C1"), *"\"hi\"");
    assert_eq!(model._get_text("C2"), *"3.5");
    assert_eq!(model._get_text("C3"), *"TRUE");
    assert_eq!(model._get_text("C4"), *"#DIV/0!");
    assert_eq!(model._get_text("D1"), *"\"say \"\"x\"\"\"");
    assert_eq!(model._get_text("D2"), *"hi");
    assert_eq!(model._get_text("D3"), *"#VALUE!");
    assert_eq!(model._get_text("D4"), *"#DIV/0!");
    assert_eq!(model._get_text("D5"), *"#DIV/0!");
}
