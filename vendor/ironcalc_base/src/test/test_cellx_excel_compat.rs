#![allow(clippy::unwrap_used)]

//! CellX: behaviours changed to match Excel (see VENDORED.md, patches 24-28).

use crate::test::user_model::util::new_empty_user_model;
use crate::test::util::new_empty_model;

#[test]
fn deleted_sheet_reference_keeps_sheet_name() {
    let mut model = new_empty_user_model();
    model.new_sheet().unwrap();
    model
        .set_user_input(0, 1, 1, "=IFERROR(Sheet2!#REF!,\"caught\")")
        .unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("caught".to_string()));
    assert_eq!(
        model.get_cell_content(0, 1, 1),
        Ok("=IFERROR(Sheet2!#REF!,\"caught\")".to_string())
    );
}

#[test]
fn sheet_scoped_names() {
    let mut model = new_empty_user_model();
    model.new_sheet().unwrap();
    model.rename_sheet(1, "Q1 Sales").unwrap();
    model.set_user_input(1, 1, 1, "42").unwrap();
    model
        .new_defined_name("Total", Some(1), "'Q1 Sales'!$A$1")
        .unwrap();
    model.set_user_input(0, 1, 1, "='Q1 Sales'!Total+1").unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("43".to_string()));

    model.rename_sheet(1, "Data").unwrap();
    assert_eq!(model.get_cell_content(0, 1, 1), Ok("=Data!Total+1".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 1, 1), Ok("43".to_string()));
}

#[test]
fn formula_and_constant_names() {
    let mut model = new_empty_user_model();
    model.set_user_input(0, 1, 1, "10").unwrap();
    model.set_user_input(0, 2, 1, "20").unwrap();
    model.new_defined_name("Pi", None, "3.14159").unwrap();
    model.new_defined_name("Total", None, "SUM(Sheet1!$A$1:$A$2)").unwrap();
    model.new_defined_name("Again", None, "1").unwrap();
    model
        .update_defined_name("Again", None, "Again", None, "Again+1")
        .unwrap();
    model.set_user_input(0, 1, 2, "=Pi*2").unwrap();
    model.set_user_input(0, 2, 2, "=Total").unwrap();
    model.set_user_input(0, 3, 2, "=Again").unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 1, 2), Ok("6.28318".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 2, 2), Ok("30".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 3, 2), Ok("#CIRC!".to_string()));
}

#[test]
fn single_argument_functions_over_arrays() {
    let mut model = new_empty_model();
    model._set("A1", "65");
    model._set("A2", "66");
    model._set("B1", "=CONCAT(CHAR(A1:A2))");
    model._set("B2", "=TEXTJOIN(\",\",TRUE,NOT({0,1}))");
    model._set("B3", "=SUM(--ISNUMBER({1,\"a\",3}))");
    model._set("B4", "=CONCAT(SEQUENCE(3))");
    model.evaluate();
    assert_eq!(model._get_text("B1"), *"AB");
    assert_eq!(model._get_text("B2"), *"TRUE,FALSE");
    assert_eq!(model._get_text("B3"), *"2");
    assert_eq!(model._get_text("B4"), *"123");
}

#[test]
fn numbers_as_text() {
    let mut model = new_empty_model();
    model._set("A1", "=\"x\"&1/3");
    model._set("A2", "=\"x\"&1E+20");
    model._set("A3", "=\"x\"&123456789012345678");
    model._set("A4", "=\"x\"&0.00001");
    model._set("A5", "=LEN(1/3)");
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"x0.333333333333333");
    assert_eq!(model._get_text("A2"), *"x1E+20");
    assert_eq!(model._get_text("A3"), *"x1.23456789012346E+17");
    assert_eq!(model._get_text("A4"), *"x0.00001");
    assert_eq!(model._get_text("A5"), *"17");
}

#[test]
fn excel_1900_calendar() {
    let mut model = new_empty_model();
    model._set("A1", "=DATE(1900,2,29)");
    model._set("A2", "=TEXT(60,\"yyyy-mm-dd\")");
    model._set("A3", "=TEXT(0,\"m/d/yyyy\")");
    model._set("A4", "=WEEKDAY(1)");
    model._set("A5", "=TEXT(0.5006898,\"h:mm:ss.0\")");
    model._set("A6", "=TEXT(18/24+57/1440+59.6/86400,\"h:mm\")");
    model.evaluate();
    assert_eq!(model._get_text("A1"), *"2/29/1900");
    assert_eq!(model._get_text("A2"), *"1900-02-29");
    assert_eq!(model._get_text("A3"), *"1/0/1900");
    assert_eq!(model._get_text("A4"), *"1");
    assert_eq!(model._get_text("A5"), *"12:00:59.6");
    assert_eq!(model._get_text("A6"), *"18:58");
}

#[test]
fn date1904_does_not_leak_between_models() {
    let mut m1904 = new_empty_model();
    m1904.workbook.settings.date1904 = true;
    m1904._set("A1", "=YEAR(0)");
    m1904._set("A2", "=TEXT(0,\"yyyy-mm-dd\")");
    let mut m1900 = new_empty_model();
    m1900._set("A1", "=YEAR(0)");
    m1900._set("A2", "=TEXT(1,\"yyyy-mm-dd\")");

    m1904.evaluate();
    m1900.evaluate();
    // Evaluated in turn on one thread: each keeps its own date system,
    // also when read after the other was evaluated.
    assert_eq!(m1904._get_text("A1"), *"1904");
    assert_eq!(m1904._get_text("A2"), *"1904-01-01");
    assert_eq!(m1900._get_text("A1"), *"1900");
    assert_eq!(m1900._get_text("A2"), *"1900-01-01");
}

#[test]
fn scalar_functions_over_ranges_and_arrays() {
    let mut model = new_empty_model();
    model._set("A1", "1.4");
    model._set("A2", "2.6");
    model._set("A3", "3.5");
    model._set("B1", "=SUM(ROUND(A1:A3,0))");
    model._set("B2", "=INDEX(PMT({0.05,0.06},10,1000),2)");
    model._set("B3", "=SUM(DAYS({10,20},{1;2}))");
    model._set("B4", "=AVERAGEA({1,TRUE,\"a\"})");
    model._set("B5", "=SUM(HOUR({0.25,0.5}))");
    model._set("B6", "=LARGE(NA(),1)");
    model.evaluate();
    assert_eq!(model._get_text("B1"), *"8");
    assert_eq!(model._get_text("B2"), *"-135.86795822");
    assert_eq!(model._get_text("B3"), *"54");
    assert_eq!(model._get_text("B4"), *"0.666666667");
    assert_eq!(model._get_text("B5"), *"18");
    assert_eq!(model._get_text("B6"), *"#N/A");
}

#[test]
fn relative_names_and_their_dependencies() {
    let mut model = new_empty_user_model();
    // Relative row, counted from A1: used in row 3 it is column A of row 3.
    model.new_defined_name("RowValue", None, "Sheet1!$A1").unwrap();
    model.new_defined_name("Twice", None, "Sheet1!$A$1*2").unwrap();
    model.set_user_input(0, 1, 1, "5").unwrap();
    model.set_user_input(0, 3, 1, "7").unwrap();
    model.set_user_input(0, 3, 2, "=RowValue").unwrap();
    model.set_user_input(0, 4, 2, "=Twice").unwrap();
    assert_eq!(model.get_formatted_cell_value(0, 3, 2), Ok("7".to_string()));
    assert_eq!(model.get_formatted_cell_value(0, 4, 2), Ok("10".to_string()));

    // An incremental recalculation reaches the cells through the names.
    let m = model.get_model_mut();
    m.evaluate();
    m._set("A1", "6");
    m._set("A3", "8");
    m.evaluate_changed(&[(0, 1, 1), (0, 3, 1)]);
    assert_eq!(m._get_text("B3"), *"8");
    assert_eq!(m._get_text("B4"), *"12");
}

#[test]
fn times_and_date_times_typed_into_cells() {
    let mut model = new_empty_model();
    model.set_user_input(0, 1, 1, "13:30".to_string()).unwrap();
    model.set_user_input(0, 2, 1, "6:05:10".to_string()).unwrap();
    model.set_user_input(0, 3, 1, "1:30 PM".to_string()).unwrap();
    model.set_user_input(0, 4, 1, "2025-05-04 13:30".to_string()).unwrap();
    model.set_user_input(0, 5, 1, "2025-13-04 13:30".to_string()).unwrap();
    model._set("B1", "=A1*24&\"\"");
    model._set("B3", "=A3*24&\"\"");
    model._set("B4", "=A4&\"\"");
    model._set("B5", "=ISTEXT(A5)");
    model.evaluate();
    assert_eq!(model.get_style_for_cell(0, 1, 1).unwrap().num_fmt, "h:mm");
    assert_eq!(model.get_style_for_cell(0, 2, 1).unwrap().num_fmt, "h:mm:ss");
    assert_eq!(model.get_style_for_cell(0, 3, 1).unwrap().num_fmt, "h:mm AM/PM");
    assert_eq!(model.get_style_for_cell(0, 4, 1).unwrap().num_fmt, "yyyy-mm-dd h:mm");
    assert_eq!(model._get_text("B1"), *"13.5");
    assert_eq!(model._get_text("B3"), *"13.5");
    assert_eq!(model._get_text("A1"), *"13:30");
    assert_eq!(model._get_text("A3"), *"1:30 PM");
    assert_eq!(model._get_text("A4"), *"2025-05-04 13:30");
    assert_eq!(model._get_text("B4"), *"45781.5625");
    assert_eq!(model._get_text("B5"), *"TRUE");
}

#[test]
fn t_inverse_in_the_far_tails_does_not_stop_the_engine() {
    // T_INV_issue_1807.xlsx: statrs panicked on T.INV(1E-300,1).
    let mut model = new_empty_model();
    model._set("A1", "=T.INV(1E-300,1)");
    model._set("A2", "=T.INV(0.975,1)");
    model._set("A3", "=T.INV(0.975,10)");
    model._set("A4", "=T.INV(0,1)");
    model._set("A5", "=T.INV(0,2)");
    model._set("A6", "=T.INV.2T(1.1,1)");
    model._set("A7", "=T.INV.2T(0.05,1.9)");
    model._set("A8", "=TINV(0,1)");
    model._set("A9", "=T.INV(0.5,10000000000)");
    model._set("A10", "=T.INV(1E-300,5)");
    model._set("A11", "=BETA.INV(1E-300,0.001,1000)");
    model._set("B1", "=ROUND(A1/-3.183098861837907E+299,12)");
    model._set("B2", "=ROUND(A2-12.706204736174692,9)");
    model._set("B3", "=ROUND(A3-2.2281388519862744,9)");
    model._set("B6", "=ROUND(A6+0.15838444032453658,12)");
    model._set("B7", "=ROUND(A7-12.706204736174703,9)");
    model.evaluate();
    assert_eq!(model._get_text("B1"), *"1");
    assert_eq!(model._get_text("B2"), *"0");
    assert_eq!(model._get_text("B3"), *"0");
    assert_eq!(model._get_text("A4"), *"#DIV/0!");
    assert_eq!(model._get_text("A5"), *"#NUM!");
    assert_eq!(model._get_text("B6"), *"0");
    assert_eq!(model._get_text("B7"), *"0");
    assert_eq!(model._get_text("A8"), *"#DIV/0!");
    assert_eq!(model._get_text("A9"), *"0");
    // No crash, whatever the value.
    let _ = model._get_text("A10");
    let _ = model._get_text("A11");
}

#[test]
fn variance_of_large_close_values_keeps_its_digits() {
    // VAR_issue_1790.xlsx: summing x and x^2 and subtracting gave 0.
    let mut model = new_empty_model();
    for (row, v) in [1000000001, 1000000002, 1000000003, 1000000004].iter().enumerate() {
        model._set(&format!("A{}", row + 1), &v.to_string());
    }
    model._set("B1", "=VAR.P(A1:A4)");
    model._set("B2", "=VAR.S(A1:A4)");
    model._set("B3", "=STDEV.P(A1:A4)");
    model._set("B4", "=STDEVA(A1:A4)");
    model._set("B5", "=DEVSQ(A1:A4)");
    model._set("B6", "=VARPA(A1:A4)");
    model.evaluate();
    assert_eq!(model._get_text("B1"), *"1.25");
    assert_eq!(model._get_text("B2"), *"1.666666667");
    assert_eq!(model._get_text("B3"), *"1.118033989");
    assert_eq!(model._get_text("B4"), *"1.290994449");
    assert_eq!(model._get_text("B5"), *"5");
    assert_eq!(model._get_text("B6"), *"1.25");
}

#[test]
fn three_d_references_are_dependencies_not_volatile() {
    let mut m = new_empty_model();
    for _ in 0..3 {
        m.new_sheet();
    }
    // Sheet1..Sheet4; Sheet4 sums A1 over the first three.
    m._set("Sheet1!A1", "1");
    m._set("Sheet2!A1", "2");
    m._set("Sheet3!A1", "3");
    m._set("Sheet2!B2", "5");
    m._set("Sheet4!B1", "=SUM(Sheet1:Sheet3!A1)");
    m._set("Sheet4!B2", "=MAX(Sheet3:Sheet1!A1:B2)");
    m.evaluate();
    assert_eq!(m._get_text("Sheet4!B1"), *"6");
    assert_eq!(m._get_text("Sheet4!B2"), *"5");

    // A cell inside the span: both formulas run again, nothing else.
    m._set("Sheet2!A1", "10");
    m.evaluate_changed(&[(1, 1, 1)]);
    assert_eq!(m.last_partial_evaluation(), Some(2));
    assert_eq!(m._get_text("Sheet4!B1"), *"14");
    assert_eq!(m._get_text("Sheet4!B2"), *"10");

    // A cell outside the span (or outside the range) runs nothing.
    m._set("Sheet4!A1", "100");
    m.evaluate_changed(&[(3, 1, 1)]);
    assert_eq!(m.last_partial_evaluation(), Some(0));
    m._set("Sheet1!C3", "100");
    m.evaluate_changed(&[(0, 3, 3)]);
    assert_eq!(m.last_partial_evaluation(), Some(0));
    assert_eq!(m._get_text("Sheet4!B2"), *"10");

    // Moving a sheet out of the span re-reads the spans.
    m.move_sheet(1, 3).unwrap(); // Sheet1, Sheet3, Sheet4, Sheet2
    m.evaluate();
    assert_eq!(m._get_text("Sheet4!B1"), *"4");
    m._set("Sheet2!A1", "20");
    m.evaluate_changed(&[(3, 1, 1)]);
    assert_eq!(m._get_text("Sheet4!B1"), *"4");
    m._set("Sheet3!A1", "30");
    m.evaluate_changed(&[(1, 1, 1)]);
    assert_eq!(m._get_text("Sheet4!B1"), *"31");
}

#[test]
fn three_d_references_with_a_quoted_sheet() {
    // Enron e014 (converted by LibreOffice): `SUM(ETSx:'Corp&Other'!C7:C7)`,
    // the last sheet quoted on its own. Excel writes `'ETSx:Corp&Other'!C7`.
    let mut m = new_empty_model();
    m.new_sheet();
    m.new_sheet();
    m.rename_sheet("Sheet2", "Corp&Other").unwrap();
    m.rename_sheet("Sheet3", "Total").unwrap();
    m._set("Sheet1!C7", "1");
    m._set("Corp&Other!C7", "2");
    m._set("Total!A1", "=SUM(Sheet1:'Corp&Other'!C7:C7)");
    m._set("Total!A2", "=SUM('Corp&Other':Sheet1!C7)");
    m._set("Total!A3", "=SUM('Sheet1:Corp&Other'!C7)");
    m._set("Total!A4", "=SUM(Sheet1:'Corp&Other'!C7)+1");
    m.evaluate();
    for cell in ["Total!A1", "Total!A2", "Total!A3"] {
        assert_eq!(m._get_text(cell), *"3", "{cell}");
    }
    assert_eq!(m._get_text("Total!A4"), *"4");
    // Written back the way Excel writes it.
    assert_eq!(m._get_formula("Total!A1"), *"=SUM('Sheet1:Corp&Other'!C7:C7)");
    m._set("Corp&Other!C7", "5");
    m.evaluate_changed(&[(1, 7, 3)]);
    assert_eq!(m._get_text("Total!A1"), *"6");
}

#[test]
fn t_takes_the_top_left_cell_of_a_range() {
    // Apache POI FormulaEvalTestData: `T(H12:J12)` in a row the range misses is
    // "" (T reads a reference, it is not intersected with the formula's row).
    let mut m = new_empty_model();
    m._set("A1", "text");
    m._set("B1", "5");
    m._set("A2", "7");
    m._set("B2", "other");
    m._set("D5", "=T(A1:B2)");
    m._set("D6", "=T(B1:B2)");
    m._set("D7", "=T(A2:B2)");
    m._set("D8", "=T(B2)");
    m._set("D9", "=LEN(T(A1:A2))");
    m.evaluate();
    assert_eq!(m._get_text("D5"), *"text");
    assert_eq!(m._get_text("D6"), *"");
    assert_eq!(m._get_text("D7"), *"");
    assert_eq!(m._get_text("D8"), *"other");
    assert_eq!(m._get_text("D9"), *"4");
    assert_eq!(m._get_formula("D5"), *"=T(A1:B2)");
}

#[test]
fn sumif_criterion_that_misses_the_row_matches_value_errors() {
    // Apache POI FormulaEvalTestData E1324: `SUMIF(AA7:AA13,C10:D10,C7)` in a
    // row C10:D10 misses: the criterion is #VALUE!, which matches the #VALUE!
    // cell, so the sum is the value next to it. (Read from a file, the criteria
    // range gets the `@` written here; typed in, it spills one sum per cell.)
    let mut m = new_empty_model();
    m._set("A1", "=1/0");
    m._set("A2", "=SQRT(\"x\")");
    m._set("A3", "=NA()");
    m._set("B1", "1");
    m._set("B2", "1.1");
    m._set("B3", "3");
    m._set("C10", "1");
    m._set("D10", "2");
    m._set("E20", "=SUMIF(A1:A3,@C10:D10,B1)");
    m._set("D15", "=SUMIF(A1:A3,@C10:D10,B1)");
    m.evaluate();
    assert_eq!(m._get_text("A2"), *"#VALUE!");
    assert_eq!(m._get_text("E20"), *"1.1");
    // In column D the criterion is D10 (2): nothing matches.
    assert_eq!(m._get_text("D15"), *"0");
}

#[test]
fn range_operator_with_a_name_or_any_references() {
    // Enron e374: `DelPoint = Deals!$C$2:EndofDPoint`, a name whose range
    // ends at another name. The range operator spans both sides, in any order.
    let mut m = new_empty_model();
    m.new_defined_name("EndP", None, "Sheet1!$C$4").unwrap();
    m.new_defined_name("DelP", None, "Sheet1!$C$2:EndP").unwrap();
    m._set("C2", "1");
    m._set("C3", "2");
    m._set("C4", "3");
    m._set("D5", "4");
    m._set("A1", "=SUM(DelP)");
    m._set("A2", "=SUM(C2:EndP)");
    m._set("A3", "=SUM(EndP:C2)");
    m._set("A4", "=ROWS(DelP)");
    m._set("A5", "=SUM(C3:C2:D5)");
    m._set("A6", "=SUM(Sheet1!C4:Sheet1!C2)");
    m._set("A7", "=SUM(EndP:Sheet2!C2)");
    m.evaluate();
    assert_eq!(m._get_text("A1"), *"6");
    assert_eq!(m._get_text("A2"), *"6");
    assert_eq!(m._get_text("A3"), *"6");
    assert_eq!(m._get_text("A4"), *"3");
    assert_eq!(m._get_text("A5"), *"10");
    assert_eq!(m._get_text("A6"), *"6");
    assert_eq!(m._get_text("A7"), *"#REF!");
    assert_eq!(m._get_formula("A1"), *"=SUM(DelP)");
    // Copied down (formulas are kept in R1C1 form), `Deals!F9:Deals!F18`.
    m._set("B1", "=SUM(Sheet1!C2:Sheet1!C3)");
    m._set("B2", "=SUM(Sheet1!C3:Sheet1!C4)");
    m.evaluate();
    assert_eq!(m._get_text("B1"), *"3");
    assert_eq!(m._get_text("B2"), *"5");
    assert_eq!(m._get_formula("B2"), *"=SUM(Sheet1!C3:Sheet1!C4)");
}

#[test]
fn vlookup_exact_never_finds_an_empty_cell() {
    // Enron e189 (Excel's saved values): `VLOOKUP(G11,DDENA_USERS,2,FALSE())`
    // with G11 and the last rows of the table empty is #N/A.
    let mut m = new_empty_model();
    m._set("A1", "x");
    m._set("B1", "1");
    m._set("B2", "2");
    m._set("D1", "=VLOOKUP(G1,A1:B3,2,FALSE)");
    m._set("D2", "=VLOOKUP(0,A1:B3,2,FALSE)");
    m._set("D3", "=VLOOKUP(FALSE,A1:B3,2,FALSE)");
    m._set("D4", "=HLOOKUP(G1,A1:C2,2,FALSE)");
    m._set("D5", "=VLOOKUP(\"x\",A1:B3,2,FALSE)");
    m.evaluate();
    for cell in ["D1", "D2", "D3", "D4"] {
        assert_eq!(m._get_text(cell), *"#N/A", "{cell}");
    }
    assert_eq!(m._get_text("D5"), *"1");
}

#[test]
fn approximate_lookups_skip_empty_cells() {
    // Enron e280 (Excel's saved values): `LOOKUP($K$15,D8:D1000,F8:F1000)`
    // over 61 sorted dates and then empty rows is the value of the date.
    let mut m = new_empty_model();
    for r in 1..=60 {
        m._set(&format!("D{r}"), &format!("{}", 100 + r));
        m._set(&format!("F{r}"), &format!("{}", r * 2));
    }
    m._set("A1", "=LOOKUP(130,D1:D1000,F1:F1000)");
    m._set("A2", "=LOOKUP(1000,D1:D1000,F1:F1000)");
    m._set("A3", "=MATCH(130,D1:D1000,1)");
    m._set("A4", "=VLOOKUP(130.5,D1:F1000,3,TRUE)");
    m._set("A5", "=LOOKUP(50,D1:D1000,F1:F1000)");
    // Empty cells in the middle of the data, and before it.
    m._set("H3", "1");
    m._set("H9", "5");
    m._set("H10", "9");
    m._set("A6", "=MATCH(6,H1:H20,1)");
    m._set("A7", "=MATCH(0,H1:H20,1)");
    m.evaluate();
    assert_eq!(m._get_text("A1"), *"60");
    assert_eq!(m._get_text("A2"), *"120");
    assert_eq!(m._get_text("A3"), *"30");
    assert_eq!(m._get_text("A4"), *"60");
    assert_eq!(m._get_text("A5"), *"#N/A");
    assert_eq!(m._get_text("A6"), *"9");
    assert_eq!(m._get_text("A7"), *"#N/A");
}

#[test]
fn intersected_name_of_a_column_reads_the_formula_row() {
    // Enron e336: `IF(@REF_DT<=LastDay,…)` as Excel shows a formula from
    // before dynamic arrays; REF_DT is a whole column.
    let mut m = new_empty_model();
    m.new_defined_name("REF_DT", None, "Sheet1!$A$1:$A$10").unwrap();
    m.new_defined_name("LastDay", None, "Sheet1!$C$1").unwrap();
    m._set("A1", "Date");
    m._set("A5", "3");
    m._set("C1", "4");
    m._set("F5", "=IF(@REF_DT<=LastDay,\"in\",\"out\")");
    m._set("F12", "=IF(@REF_DT<=LastDay,\"in\",\"out\")");
    m.evaluate();
    assert_eq!(m._get_text("F5"), *"in");
    assert_eq!(m._get_text("F12"), *"#VALUE!");
}

#[test]
fn overflow_is_num_error() {
    let mut model = new_empty_model();
    let f = [
        "=ISERROR(EXP(1000))",
        "=IFERROR(FACT(171),\"x\")",
        "=ISERROR(SINH(1000))",
        "=ISERROR(SUMSQ(1E+200))",
        "=ISERROR(PRODUCT(1E+200,1E+200))",
        "=ISEVEN(1E+20)",
        "=ISODD(1E+20)",
        "=ISEVEN(2^63)",
        "=VLOOKUP(,D1:E3,2,FALSE)",
    ];
    for (i, s) in f.iter().enumerate() {
        model.set_user_input(0, (i + 1) as i32, 1, s.to_string());
    }
    model.set_user_input(0, 1, 4, "0".to_string());
    model.set_user_input(0, 1, 5, "2".to_string());
    model.evaluate();
    let v: Vec<String> = (1..=f.len() as i32)
        .map(|r| model._get_text_at(0, r, 1))
        .collect();
    assert_eq!(v, ["TRUE", "x", "TRUE", "TRUE", "TRUE", "TRUE", "FALSE", "TRUE", "2"]);
}
