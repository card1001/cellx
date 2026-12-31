use super::*;
use ErrorRule::*;

const ALL: [ErrorRule; 8] =
    [EvalError, CalculatedColumn, Inconsistent, OmitsCells, NumberAsText, TwoDigitYear, Unlocked, EmptyReference];
const AREA: CellRange = CellRange { r0: 1, c0: 1, r1: 100, c1: 20 };

fn book(cells: &[(i32, i32, &str)]) -> Workbook {
    let mut wb = Workbook::new().unwrap();
    for (r, c, text) in cells {
        wb.set_input(0, *r, *c, text).unwrap();
    }
    wb
}

fn found(wb: &Workbook) -> Vec<(i32, i32, ErrorRule)> {
    wb.check_errors(0, AREA, &ALL[..7]).unwrap().into_iter().map(|e| (e.row, e.col, e.rule)).collect()
}

fn one(r: i32, c: i32) -> CellRange {
    CellRange { r0: r, c0: c, r1: r, c1: c }
}

#[test]
fn numbers_and_dates() {
    assert_eq!(parse_number(" 1,234.5 "), Some((1234.5, Some("#,##0.00"))));
    assert_eq!(parse_number("-007"), Some((-7.0, None)));
    assert_eq!(parse_number("50%"), Some((0.5, Some("0%"))));
    for text in ["", "abc", "1,23", "1.2.3", "inf", "NaN", "1-2", "--1", "1.5,000"] {
        assert_eq!(parse_number(text), None, "{text}");
    }
    assert_eq!(full_year("1/2/23", 20).as_deref(), Some("1/2/2023"));
    assert_eq!(full_year("99-12-31", 19).as_deref(), Some("1999-12-31"));
    for text in ["1/2/2023", "13/45/99", "1-2-3", "2023-01-02", "a/b/c"] {
        assert_eq!(full_year(text, 20), None, "{text}");
    }
}

#[test]
fn number_stored_as_text_is_converted_in_one_step() {
    let mut wb = book(&[(1, 1, "'12"), (2, 1, "'1,500"), (3, 1, "apple"), (4, 1, "5")]);
    assert_eq!(found(&wb), [(1, 1, NumberAsText), (2, 1, NumberAsText)]);
    wb.fix_errors(0, AREA, NumberAsText, 20).unwrap();
    assert_eq!(wb.value(0, 1, 1).unwrap(), Scalar::Number(12.0));
    assert_eq!(wb.value(0, 2, 1).unwrap(), Scalar::Number(1500.0));
    assert!(found(&wb).is_empty());
    wb.undo().unwrap();
    assert_eq!(found(&wb).len(), 2);
}

#[test]
fn a_formula_unlike_its_neighbours() {
    let mut wb = book(&[(1, 2, "=A1*2"), (2, 2, "=A2*3"), (3, 2, "=A3*2")]);
    assert_eq!(found(&wb), [(2, 2, Inconsistent)]);
    let error = &wb.check_errors(0, AREA, &ALL).unwrap();
    assert!(error.iter().any(|e| e.fix.as_deref() == Some("=A2*2")));
    wb.fix_errors(0, one(2, 2), Inconsistent, 20).unwrap();
    assert_eq!(wb.input(0, 2, 2).unwrap(), "=A2*2");
}

#[test]
fn a_sum_that_omits_numbers() {
    let mut wb = book(&[(1, 1, "1"), (2, 1, "2"), (3, 1, "3"), (4, 1, "4"), (6, 1, "=SUM(A$1:A$2)")]);
    assert_eq!(found(&wb), [(6, 1, OmitsCells)]);
    wb.fix_errors(0, one(6, 1), OmitsCells, 20).unwrap();
    assert_eq!(wb.input(0, 6, 1).unwrap(), "=SUM(A$1:A$4)");
    assert!(found(&wb).is_empty());
}

#[test]
fn errors_empty_references_and_unlocked_formulas() {
    let mut wb = book(&[(1, 1, "=1/0"), (2, 1, "=Z9+1")]);
    assert_eq!(found(&wb), [(1, 1, EvalError)]);
    assert_eq!(wb.check_errors(0, one(2, 1), &[EmptyReference]).unwrap().len(), 1);
    wb.set_locked(0, one(2, 1), false).unwrap();
    assert_eq!(found(&wb), [(1, 1, EvalError), (2, 1, Unlocked)]);
    wb.fix_errors(0, AREA, Unlocked, 20).unwrap();
    assert!(wb.is_locked(0, 2, 1));
}

#[test]
fn a_table_column_with_another_formula() {
    let mut wb = book(&[(1, 1, "수량"), (1, 2, "두 배")]);
    for r in 2..=8 {
        wb.set_input(0, r, 1, &r.to_string()).unwrap();
    }
    wb.create_table(0, CellRange { r0: 1, c0: 1, r1: 8, c1: 2 }, true, "TableStyleMedium2").unwrap();
    wb.set_input(0, 2, 2, "=A2*2").unwrap();
    wb.set_input(0, 5, 2, "7").unwrap();
    assert_eq!(found(&wb), [(5, 2, CalculatedColumn)]);
    wb.fix_errors(0, one(5, 2), CalculatedColumn, 20).unwrap();
    assert_eq!(wb.input(0, 5, 2).unwrap(), "=A5*2");
}

#[test]
fn ignored_errors_move_with_their_cells_and_are_saved() {
    let mut wb = book(&[(2, 1, "'1"), (3, 1, "'2"), (4, 1, "=1/0")]);
    wb.ignore_errors(0, CellRange { r0: 2, c0: 1, r1: 3, c1: 1 }, &[NumberAsText]).unwrap();
    wb.ignore_errors(0, one(4, 1), &[EvalError]).unwrap();
    assert!(found(&wb).is_empty());
    wb.insert_rows(0, 1, 2).unwrap();
    assert!(found(&wb).is_empty());
    let xml = wb.ignored_errors_xml(0);
    assert_eq!(
        xml,
        "<ignoredErrors><ignoredError sqref=\"A4:A5\" numberStoredAsText=\"1\"/><ignoredError sqref=\"A6\" evalError=\"1\"/></ignoredErrors>"
    );
    let back = Workbook::from_xlsx_package(&wb.xlsx_bytes().unwrap(), "t").unwrap();
    assert_eq!(back.ignored_errors(), wb.ignored_errors());
    assert!(found(&back).is_empty());
    assert_eq!(crate::project::format_version_for(&wb), 4);
    wb.reset_ignored_errors(0).unwrap();
    assert_eq!(found(&wb).len(), 3);
    wb.undo().unwrap();
    assert!(found(&wb).is_empty());
}

#[test]
fn a_long_sheet_is_scanned_in_slices() {
    let mut wb = Workbook::new().unwrap();
    let cells: Vec<(i32, i32, String)> = (1..=500).map(|r| (r, 1, if r % 100 == 0 { "'1".into() } else { "1".into() })).collect();
    wb.set_inputs(0, &cells).unwrap();
    let (mut from, mut all, mut slices) = (1, Vec::new(), 0);
    loop {
        let scan = wb.scan_errors(0, from, 64, &ALL[..7]).unwrap();
        all.extend(scan.errors.iter().map(|e| e.row));
        slices += 1;
        let Some(next) = scan.next_row else { break };
        from = next;
    }
    assert_eq!(all, [100, 200, 300, 400, 500]);
    assert_eq!(slices, 8);
}

#[test]
fn ignored_errors_go_with_cells_that_are_pushed_aside() {
    let mut wb = book(&[(2, 1, "'1"), (2, 2, "'2")]);
    wb.ignore_errors(0, CellRange { r0: 2, c0: 1, r1: 2, c1: 2 }, &[NumberAsText]).unwrap();
    // A1 pushed down: only the first of the two cells moves.
    wb.shift_ignored_errors(0, &ironcalc_base::CellShift::cells((1, 1, 1, 1), false, true));
    let mut at: Vec<_> = wb.ignored_errors().iter().map(|i| (i.range.r0, i.range.c0, i.range.r1, i.range.c1)).collect();
    at.sort_unstable();
    assert_eq!(at, [(2, 2, 2, 2), (3, 1, 3, 1)]);
}
