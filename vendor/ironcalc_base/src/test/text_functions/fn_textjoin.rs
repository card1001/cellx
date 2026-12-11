#![allow(clippy::unwrap_used)]

use crate::test::util::new_empty_model;

#[test]
fn simple_cases() {
    let mut model = new_empty_model();
    model._set("A1", "Monday");
    model._set("A2", "Tuesday");
    model._set("A3", "Wednesday");

    model._set("B1", "=TEXTJOIN(\", \", TRUE, A1:A3)");
    model._set("B2", "=TEXTJOIN(\" and \", TRUE, A1:A3)");
    // This formula might have the _xlfn. prefix
    model._set("B3", "=_xlfn.TEXTJOIN(\" or \", , A1:A3)");

    model.evaluate();

    assert_eq!(model._get_text("B1"), *"Monday, Tuesday, Wednesday");
    assert_eq!(model._get_text("B2"), *"Monday and Tuesday and Wednesday");
    assert_eq!(model._get_text("B3"), *"Monday or Tuesday or Wednesday");
    // Our text version removes the prefix, of course (and some white spaces)
    assert_eq!(model._get_formula("B3"), *"=TEXTJOIN(\" or \",,A1:A3)");
}

#[test]
fn wrong_number_of_arguments() {
    let mut model = new_empty_model();
    model._set("A1", "Monday");
    model._set("A2", "Tuesday");
    model._set("A3", "Wednesday");

    model._set("B1", "=TEXTJOIN(\", \", TRUE)");
    model._set("B2", "=TEXTJOIN(\" and \", A1:A3)");

    model.evaluate();

    assert_eq!(model._get_text("B1"), *"#ERROR!");
    assert_eq!(model._get_text("B2"), *"#ERROR!");
}

// ── whole-column range and a spill beyond the used area ─────────────────────

// A whole-column range is clipped to the sheet's used area before it is
// walked. Inside an anchor, the column may be spilled on demand during the
// walk, past the bound the walk was clipped to. The skipped part is on
// record, so the spill restarts the pass and the second run sees it all.
#[test]
fn whole_column_sees_a_spill_beyond_the_used_area() {
    let mut model = new_empty_model();
    model._set("A1", "=SEQUENCE(1,1,LEN(TEXTJOIN(\",\",TRUE,D:D)))");
    model._set("C1", "=SEQUENCE(3,1,10)");
    model._set("D1", "=SEQUENCE(5)");
    model.evaluate();
    assert_eq!(model._get_text("A1"), "9");
    assert_eq!(model.evaluation.restarts_in_last_evaluation, 1);

    model.evaluate();
    assert_eq!(model._get_text("A1"), "9");
    assert_eq!(model.evaluation.restarts_in_last_evaluation, 0);
}

// Excel's saved values in IronCalc TEXTJOIN_check_issue_1852.xlsx.
#[test]
fn excel_rules_issue_1852() {
    let mut model = new_empty_model();
    model._set("A1", "x");
    model._set("A3", "y");
    model._set("A4", "=\"\"");
    model._set("B1", "=DATE(2026,1,15)");
    model._set("B2", "0.5");
    model._set("B3", "TRUE");
    model._set("B4", "=\"\"");
    model._set("C1", "=REPT(\"a\",32767)");
    model._set("D1", ",");
    model._set("D2", ";");
    model._set("E1", "=NA()");

    model._set("F1", "=TEXTJOIN(\",\",TRUE,A1:A4)");
    model._set("F2", "=TEXTJOIN(\",\",FALSE,A1:A4)");
    model._set("F3", "=TEXTJOIN(\"-\",FALSE,\"a\",,\"b\")");
    model._set("F4", "=TEXTJOIN(\"-\",TRUE,\"a\",,\"b\")");
    model._set("F5", "=TEXTJOIN(\"-\",FALSE,\"a\",\"\",\"b\")");
    model._set("F6", "=TEXTJOIN(\"-\",TRUE,B1:B4)");
    model._set("F7", "=TEXTJOIN(\"-\",FALSE,B1:B4)");
    model._set("F8", "=TEXTJOIN(\"-\",TRUE,{\"a\",\"\";\"b\",\"c\"})");
    model._set("F9", "=TEXTJOIN(\"-\",FALSE,{\"a\",\"\";\"b\",\"c\"})");
    model._set("F10", "=TEXTJOIN(,TRUE,\"a\",\"b\")");
    model._set("F11", "=TEXTJOIN(\"-\",,\"a\",,\"b\")");
    model._set("F12", "=LEN(TEXTJOIN(\"\",TRUE,C1))");
    model._set("F13", "=TEXTJOIN(\"\",TRUE,C1,\"b\")");
    model._set("F14", "=TEXTJOIN(\",\",TRUE,E1,\"a\")");
    model._set("F15", "=TEXTJOIN(D1:D2,TRUE,\"a\",\"b\",\"c\",\"d\")");
    model._set("F16", "=TEXTJOIN({\"+\",\"*\"},TRUE,1,2,3,4)");
    model.evaluate();

    assert_eq!(model._get_text("F1"), *"x,y");
    assert_eq!(model._get_text("F2"), *"x,,y,");
    assert_eq!(model._get_text("F3"), *"a--b");
    assert_eq!(model._get_text("F4"), *"a-b");
    assert_eq!(model._get_text("F5"), *"a--b");
    assert_eq!(model._get_text("F6"), *"46037-0.5-TRUE");
    assert_eq!(model._get_text("F7"), *"46037-0.5-TRUE-");
    assert_eq!(model._get_text("F8"), *"a-b-c");
    assert_eq!(model._get_text("F9"), *"a--b-c");
    assert_eq!(model._get_text("F10"), *"ab");
    assert_eq!(model._get_text("F11"), *"a-b");
    assert_eq!(model._get_text("F12"), *"32767");
    assert_eq!(model._get_text("F13"), *"#CALC!");
    assert_eq!(model._get_text("F14"), *"#N/A");
    assert_eq!(model._get_text("F15"), *"a,b;c,d");
    assert_eq!(model._get_formula("F15"), *"=TEXTJOIN(D1:D2,TRUE,\"a\",\"b\",\"c\",\"d\")");
    assert_eq!(model._get_text("F16"), *"1+2*3+4");
}
