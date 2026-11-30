#![allow(clippy::unwrap_used)]
use crate::test::util::new_empty_model;

// Excel's results, as recorded in Apache POI's FormulaEvalTestData.

#[test]
fn statistics_count_direct_logical_and_numeric_text() {
    let mut model = new_empty_model();
    model._set("A1", r#"=VAR("1","2")"#);
    model._set("A2", "=VARP(TRUE,FALSE,TRUE)");
    model._set("A3", r#"=STDEV("1","2")"#);
    model._set("A4", r#"=SUMSQ("2","3",4)"#);
    model._set("A5", "=SUMSQ(TRUE,TRUE,FALSE)");
    model._set("A6", r#"=DEVSQ("1","2",2)"#);
    model._set("A7", "=AVEDEV(TRUE,FALSE)");
    model._set("A8", r#"=SUMSQ("x",1)"#);
    // Through a reference, logical values and text are still ignored.
    model._set("B1", "TRUE");
    model._set("B2", "'3");
    model._set("A9", "=SUMSQ(B1,B2,2)");
    model._set("A10", "=DEVSQ(B1:B2)");
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"0.5");
    assert_eq!(model._get_text("A2"), *"0.222222222");
    assert_eq!(model._get_text("A3"), *"0.707106781");
    assert_eq!(model._get_text("A4"), *"29");
    assert_eq!(model._get_text("A5"), *"2");
    assert_eq!(model._get_text("A6"), *"0.666666667");
    assert_eq!(model._get_text("A7"), *"0.5");
    assert_eq!(model._get_text("A8"), *"#VALUE!");
    assert_eq!(model._get_text("A9"), *"4");
    assert_eq!(model._get_text("A10"), *"#NUM!");
}

#[test]
fn left_right_take_logical_and_numeric_text_counts() {
    let mut model = new_empty_model();
    model._set("A1", r#"=LEFT("a string","6")"#);
    model._set("A2", r#"=LEFT("a string",TRUE)"#);
    model._set("A3", r#"=RIGHT("a string","6")"#);
    model._set("A4", r#"=RIGHT("a string","x")"#);
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"a stri");
    assert_eq!(model._get_text("A2"), *"a");
    assert_eq!(model._get_text("A3"), *"string");
    assert_eq!(model._get_text("A4"), *"#VALUE!");
}

#[test]
fn sumx_functions_pair_values_in_reading_order() {
    let mut model = new_empty_model();
    for (cell, value) in [
        ("A1", "1"), ("B1", "2"), ("A2", "3"), ("B2", "x"), ("A3", "5"), ("B3", "6"),
        ("C1", "1"), ("C2", "1"), ("C3", "1"), ("C4", "1"), ("C5", "1"), ("C6", "1"),
    ] {
        model._set(cell, value);
    }
    model._set("D1", "=1/0");
    model._set("E1", "=SUMXMY2(2,4)");
    // A 3x2 range pairs with a 6x1 one: (1,1) (2,1) (3,1) (x,1) (5,1) (6,1).
    model._set("E2", "=SUMX2PY2(A1:B3,C1:C6)");
    model._set("E3", "=SUMX2MY2(A1:A3,C1:C2)");
    model._set("E4", "=SUMXMY2(A1:A2,D1:D2)");
    // The pair with text is left out, not counted as 0.
    model._set("E5", "=SUMX2MY2(A2:B2,C1:C2)");
    model.evaluate();
    assert_eq!(model._get_text("E1"), *"4");
    assert_eq!(model._get_text("E2"), *"80");
    assert_eq!(model._get_text("E3"), *"#N/A");
    assert_eq!(model._get_text("E4"), *"#DIV/0!");
    assert_eq!(model._get_text("E5"), *"8");
}

#[test]
fn sumx_functions_without_number_pairs() {
    let mut model = new_empty_model();
    model._set("A1", "1");
    model._set("B2", "2");
    model._set("C1", "=SUMXMY2(A1:A2,B1:B2)");
    model.evaluate();
    assert_eq!(model._get_text("C1"), *"#DIV/0!");
}

#[test]
fn mode_rejects_direct_text_and_single_empty_cells() {
    let mut model = new_empty_model();
    model._set("B1", "2");
    model._set("A1", r#"=MODE("1",1,1)"#);
    model._set("A2", "=MODE(B1,2,B2)");
    model._set("A3", "=MODE(1,1,1/0)");
    model._set("A4", "=MODE(B1:B3,2)");
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"#VALUE!");
    assert_eq!(model._get_text("A2"), *"#VALUE!");
    assert_eq!(model._get_text("A3"), *"#DIV/0!");
    assert_eq!(model._get_text("A4"), *"2");
}

#[test]
fn offset_keeps_the_size_of_an_omitted_height_or_width() {
    let mut model = new_empty_model();
    for (cell, value) in [("A1", "1"), ("B1", "2"), ("A2", "3"), ("B2", "4")] {
        model._set(cell, value);
    }
    model._set("C1", "=SUM(OFFSET(A1:B2,0,0,1,))");
    model._set("C2", "=SUM(OFFSET(A1:B2,0,0,,1))");
    model._set("C3", "=SUM(OFFSET(A1:B2,0,0,,))");
    model._set("C4", "=SUM(OFFSET(A1:B2,0,0,))");
    model.evaluate();
    assert_eq!(model._get_text("C1"), *"3");
    assert_eq!(model._get_text("C2"), *"4");
    assert_eq!(model._get_text("C3"), *"10");
    assert_eq!(model._get_text("C4"), *"10");
}

#[test]
fn mina_maxa_count_single_cells_like_range_cells() {
    let mut model = new_empty_model();
    model._set("B1", "TRUE");
    model._set("B2", "534");
    model._set("B3", "2");
    model._set("B4", "text");
    model._set("A1", "=MINA(B1,B2,B3)");
    model._set("A2", "=MAXA(B4,-1)");
    model._set("A3", "=MAXA(C1:C3)");
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"1");
    assert_eq!(model._get_text("A2"), *"0");
    assert_eq!(model._get_text("A3"), *"0");
}

#[test]
fn parenthesized_comparison_inside_concatenation() {
    let mut model = new_empty_model();
    model._set("A1", r#"="its "&(2<3)&" blue""#);
    model._set("A2", r#"=("a"&(1<2))"#);
    model._set("A3", r#"=1&(2=2)"#);
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"its TRUE blue");
    assert_eq!(model._get_text("A2"), *"aTRUE");
    assert_eq!(model._get_text("A3"), *"1TRUE");
}

#[test]
fn comparisons_keep_their_parentheses_when_written_back() {
    let mut model = new_empty_model();
    model._set("A1", r#"="its "&(2<3)&" blue""#);
    model._set("A2", "=1=(2<3)");
    model._set("A3", "=(1<2)=TRUE");
    model.evaluate();
    assert_eq!(model._get_formula("A1"), r#"="its "&(2<3)&" blue""#);
    assert_eq!(model._get_formula("A2"), "=1=(2<3)");
    assert_eq!(model._get_formula("A3"), "=1<2=TRUE");
    assert_eq!(model._get_text("A2"), *"FALSE");
}

#[test]
fn address_with_another_workbook_sheet() {
    let mut model = new_empty_model();
    model._set("A1", r#"=ADDRESS(2,3,3,TRUE,"[Book1]Sheet1")"#);
    model._set("A2", r#"=ADDRESS(2,3,3,TRUE,"[My Book]Sheet1")"#);
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"[Book1]Sheet1!$C2");
    assert_eq!(model._get_text("A2"), *"'[My Book]Sheet1'!$C2");
}

#[test]
fn lookup_on_unsorted_text_follows_excel_midpoints() {
    let mut model = new_empty_model();
    for (cell, value) in [("A1", "DOUBLE"), ("B1", "BLANK"), ("C1", "STRING"), ("D1", "REF"), ("E1", "AREA")] {
        model._set(cell, value);
    }
    for (cell, value) in [("A2", "1.1"), ("C2", "x"), ("D2", "y"), ("E2", "z")] {
        model._set(cell, value);
    }
    model._set("F1", r#"=LOOKUP("DOUBLE",A1:E1,A2:E2)"#);
    model._set("F2", "=LOOKUP(5,{1,3,5,7,9})");
    model._set("F3", "=LOOKUP(6,{1,3,5,7,9})");
    model._set("F4", "=LOOKUP(0,{1,3,5,7,9})");
    model.evaluate();
    assert_eq!(model._get_text("F1"), *"1.1");
    assert_eq!(model._get_text("F2"), *"5");
    assert_eq!(model._get_text("F3"), *"5");
    assert_eq!(model._get_text("F4"), *"#N/A");
}

#[test]
fn approximate_match_answers_the_last_equal_value() {
    let mut model = new_empty_model();
    for (cell, value) in [("A1", "Alpha"), ("A2", "Beta"), ("A3", "Delta"), ("A4", "Delta"), ("A5", "Gamma"), ("A6", "Omega")] {
        model._set(cell, value);
    }
    model._set("B1", r#"=MATCH("delta",A1:A6)"#);
    model.evaluate();
    assert_eq!(model._get_text("B1"), *"4");
}

#[test]
fn ifs_functions_take_an_array_of_criteria() {
    let mut model = new_empty_model();
    for (cell, value) in [("A1", "foo"), ("B1", "bar"), ("C1", "baz"), ("D1", "bar"), ("E1", "foo"), ("F1", "baz")] {
        model._set(cell, value);
    }
    for (cell, value) in [("A2", "1"), ("B2", "2"), ("C2", "3"), ("D2", "4"), ("E2", "5"), ("F2", "6")] {
        model._set(cell, value);
    }
    model._set("G1", r#"=SUM(COUNTIFS(A1:F1,{"bar","baz"}))"#);
    model._set("G2", r#"=SUM(COUNTIF(A1:F1,{"foo";"bar"}))"#);
    model._set("G3", r#"=SUM(SUMIFS(A2:F2,A1:F1,{"foo","baz"}))"#);
    model._set("G4", r#"=SUM(SUMIF(A1:F1,{"bar"},A2:F2))"#);
    model.evaluate();
    assert_eq!(model._get_text("G1"), *"4");
    assert_eq!(model._get_text("G2"), *"4");
    assert_eq!(model._get_text("G3"), *"15");
    assert_eq!(model._get_text("G4"), *"6");
}

#[test]
fn cell_width_in_characters() {
    let mut model = new_empty_model();
    model._set("A1", r#"=CELL("width",B1)"#);
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"8");
}

#[test]
fn names_of_this_workbook_and_names_starting_with_a_backslash() {
    let mut model = new_empty_model();
    model._set("A1", "142");
    model.new_defined_name("NR_Global", None, "Sheet1!$A$1").unwrap();
    model.new_defined_name("\\_Prime", None, "Sheet1!$A$1").unwrap();
    model._set("B1", "=[0]!NR_Global");
    model._set("B2", "=IF(A1=142,[0]!NR_Global,-1)");
    model._set("B3", "=\\_Prime+1");
    model.evaluate();
    assert_eq!(model._get_text("B1"), *"142");
    assert_eq!(model._get_text("B2"), *"142");
    assert_eq!(model._get_text("B3"), *"143");
}

#[test]
fn sheet_of_a_reference() {
    let mut model = new_empty_model();
    model.add_sheet("Second").unwrap();
    model._set("A1", "=SHEET(Second!B2)");
    model._set("A2", "=SHEET(B2)");
    model._set("A3", "=SHEET(Second!B2:C3)");
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"2");
    assert_eq!(model._get_text("A2"), *"1");
    assert_eq!(model._get_text("A3"), *"2");
}

#[test]
fn general_format_text_of_logicals_matrices_and_deleted_names() {
    let mut model = new_empty_model();
    model._set("A1", r#"=TEXT(0.000000001,"General")"#);
    model._set("A2", r#"=TEXT(0.0000000015,"General")"#);
    model._set("A3", r#"=ISTEXT(TEXT(TRUE,"General"))"#);
    model._set("A4", "=MDETERM(C1:D2)");
    model._set("A5", "=ISERROR(MINVERSE(C1:D2))");
    model.new_defined_name("gone", None, "Sheet1!#REF!").unwrap();
    model._set("A6", "=gone*2");
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"0.000000001");
    assert_eq!(model._get_text("A2"), *"1.5E-09");
    assert_eq!(model._get_text("A3"), *"TRUE");
    assert_eq!(model._get_text("A4"), *"#VALUE!");
    assert_eq!(model._get_text("A5"), *"TRUE");
    assert_eq!(model._get_text("A6"), *"#REF!");
}

#[test]
fn workday_holidays_are_a_range() {
    let mut model = new_empty_model();
    // 2016-03-01 is a Tuesday; holidays on 2016-03-02 and 2016-03-03.
    model._set("C2", "42430");
    model._set("D2", "42431");
    model._set("D3", "42432");
    model._set("B2", "=WORKDAY(C2,6,D2:D3)");
    model._set("B3", "=WORKDAY.INTL(C2,6,1,D2:D3)");
    model.evaluate();
    assert_eq!(model._get_text("B2"), *"42440");
    assert_eq!(model._get_text("B3"), *"42440");
}
