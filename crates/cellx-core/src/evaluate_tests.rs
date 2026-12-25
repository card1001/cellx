//! 수식 계산: the last step must come to the value in the cell.

use crate::value::Scalar;
use crate::workbook::Workbook;

/// The first value of `{…}`, or the text itself.
fn first(shown: &str) -> &str {
    let Some(body) = shown.strip_prefix('{') else { return shown };
    let mut quoted = false;
    let end = body
        .find(|c| {
            quoted ^= c == '"';
            !quoted && matches!(c, ',' | ';' | '}')
        })
        .unwrap_or(body.len());
    &body[..end]
}

/// The steps of a cell end in its value; returns them as (text, value) with
/// the marked part between `[` and `]`.
pub(super) fn check(wb: &mut Workbook, sheet: u32, row: i32, col: i32) -> Vec<(String, String)> {
    let cell = wb.value(sheet, row, col).unwrap();
    let input = wb.input(sheet, row, col).unwrap();
    let steps = wb.formula_steps(sheet, row, col).unwrap_or_else(|e| panic!("{input}: {e}"));
    assert_eq!(wb.value(sheet, row, col).unwrap(), cell, "{input} changed the cell");
    let last = first(&steps.last().unwrap().value);
    let same = match &cell {
        Scalar::Number(n) => last.parse::<f64>().is_ok_and(|v| (v - n).abs() <= n.abs() * 1e-12 + 1e-12),
        Scalar::Empty => last == "0",
        other => last == other.to_formula_literal(),
    };
    assert!(same, "{input}: last step {last:?}, cell {cell:?}");
    steps.into_iter().map(|s| (s.text.replace('\u{2}', "[").replace('\u{3}', "]"), s.value)).collect()
}

fn book() -> Workbook {
    let mut wb = Workbook::new().unwrap();
    let data = [
        ["3", "apple", "TRUE"],
        ["4", "banana", "FALSE"],
        ["5", "Cherry", ""],
        ["-2.5", "12", "#N/A"],
    ];
    for (r, line) in data.iter().enumerate() {
        for (c, text) in line.iter().enumerate() {
            wb.set_input(0, r as i32 + 1, c as i32 + 1, text).unwrap();
        }
    }
    wb.set_input(0, 5, 1, "'7").unwrap();
    wb.set_input(0, 6, 1, "=SUM(A1:A3)").unwrap();
    wb
}

const FORMULAS: &[&str] = &[
    "=A1+A2*2",
    "=(A1+A2)*2",
    "=2*(A1-(A2-A3))",
    "=-A4^2",
    "=A1%+50%",
    "=A1&\" \"&B1",
    "=B1=\"APPLE\"",
    "=(A1>2)=(A2<3)",
    "=A5+1",
    "=A5&\"\"",
    "=SUM(A5)",
    "=SUM(A1:A5)",
    "=COUNT(A1:A5)",
    "=COUNTA(C1:C3)",
    "=AVERAGE(A1:A3)+A6",
    "=C3",
    "=C4",
    "=D9",
    "=ISBLANK(D9)",
    "=A1/0",
    "=IFERROR(A1/0,\"x\")&\"!\"",
    "=IFERROR(A1,1/0)",
    "=IFNA(C4,A1)",
    "=IFNA(A1/0,A1)",
    "=IF(A1>2,SUM(A1:A2)*2,1/0)",
    "=IF(A1>9,1/0)",
    "=IF(A1:A3>3,1,0)",
    "=IF(C1,A1,A2)",
    "=IFS(A1>5,1/0,A1>2,A2,TRUE,1/0)",
    "=IFS(A1>5,1)",
    "=CHOOSE(2,1/0,A2,1/0)",
    "=CHOOSE(9,1)",
    "=SUM(CHOOSE(1,A1:A3,B1:B3))",
    "=SWITCH(A1,1,1/0,3,A2,1/0)",
    "=SWITCH(A1,1,2,\"none\")",
    "=SWITCH(A1,1,2)",
    "=AND(A1>0,A2>0)",
    "=OR(C1:C2)",
    "=ROW(A3)+COLUMN(C1)",
    "=SUM(OFFSET(A1,1,0,2,1))",
    "=SUM(A1:INDEX(A1:A3,2))",
    "=INDEX(A1:A3,2)",
    "=VLOOKUP(4,A1:B3,2,FALSE)",
    "=XLOOKUP(\"banana\",B1:B3,A1:A3)",
    "=MATCH(5,A1:A3,0)",
    "=SUMIF(A1:A3,\">3\",A1:A3)",
    "=COUNTIF(B1:B3,\"*an*\")",
    "=SUMPRODUCT((A1:A3>3)*A1:A3)",
    "=A1:A3*2",
    "=SEQUENCE(3,2)",
    "=SORT(A1:A3,1,-1)",
    "=FILTER(A1:A3,A1:A3>3)",
    "=UNIQUE(B1:B3)",
    "=TRANSPOSE(A1:A3)",
    "={1,2;3,4}+1",
    "=LET(x,A1+1,y,x*2,x+y)",
    "=LET(x,A1:A3,SUM(x)+ROWS(x))",
    "=LET(x,1,LET(x,x+1,x*10)+x)",
    "=LET(f,LAMBDA(n,n*A1),f(3))",
    "=LAMBDA(a,b,a*b+A1)(A2,2)",
    "=MAP(A1:A3,LAMBDA(v,v*2))",
    "=REDUCE(0,A1:A3,LAMBDA(acc,v,acc+v))",
    "=BYROW(A1:B3,LAMBDA(r,COUNTA(r)))",
    "=LAMBDA(a,a)",
    "=NOSUCHNAME+1",
    "=NOSUCH(A1)",
    "=ROUND(PI()*A1,2)",
    "=TEXT(A1,\"0.00\")",
    "=LEN(B1)&LEFT(B2,3)&UPPER(B3)",
    "=\"say \"\"hi\"\"\"",
    "=DATE(2024,3,A1)",
    "=SQRT(A4)",
    "=10^400",
    "=SUM(A:A)",
    "=A:A",
    "=@A1:A3",
    "=Rate*A1",
    "=SUM(Block)",
];

#[test]
fn the_last_step_is_the_cell_value() {
    let mut wb = book();
    wb.add_name("Rate", None, "Sheet1!$A$2").unwrap();
    wb.add_name("Block", None, "Sheet1!$A$1:$A$3").unwrap();
    // Side by side on one row, so that no spill is in another's way.
    let col = |i: usize| 8 + 4 * i as i32;
    for (i, formula) in FORMULAS.iter().enumerate() {
        wb.set_input(0, 2, col(i), formula).unwrap();
    }
    for i in 0..FORMULAS.len() {
        check(&mut wb, 0, 2, col(i));
    }
}

#[test]
fn a_blocked_spill_and_a_circle_end_in_the_cells_error() {
    let mut wb = book();
    wb.set_input(0, 2, 8, "x").unwrap();
    wb.set_input(0, 1, 8, "=A1:A3*2").unwrap();
    assert_eq!(check(&mut wb, 0, 1, 8).last().unwrap().1, "#SPILL!");
    wb.set_input(0, 1, 9, "=I1+1").unwrap();
    check(&mut wb, 0, 1, 9);
}

#[test]
fn only_the_branch_taken_is_evaluated() {
    let mut wb = book();
    for formula in [
        "=IFS(A1>5,1/0,A1>2,A2,TRUE,1/0)",
        "=CHOOSE(2,1/0,A2,1/0)",
        "=SWITCH(A1,1,1/0,3,A2,1/0)",
    ] {
        wb.set_input(0, 1, 8, formula).unwrap();
        let steps = check(&mut wb, 0, 1, 8);
        assert!(steps.iter().all(|(t, _)| !t.contains("[1/0]")), "{formula}: {steps:?}");
        assert_eq!(steps.last().unwrap().1, "4");
    }
}

#[test]
fn parentheses_names_and_ranges() {
    let mut wb = book();
    wb.set_input(0, 1, 8, "=(A1+A2)*2").unwrap();
    let steps = check(&mut wb, 0, 1, 8);
    assert_eq!(steps[2], ("=([3+4])*2".to_string(), "7".to_string()));
    assert_eq!(steps[3].0, "=[7*2]");

    wb.set_input(0, 1, 8, "=LET(x,A1+1,x*2)").unwrap();
    let steps = check(&mut wb, 0, 1, 8);
    assert_eq!(steps[2], ("=LET(x,4,[x]*2)".to_string(), "4".to_string()));

    wb.set_input(0, 1, 8, "=LAMBDA(n,n+1)(A1)").unwrap();
    let steps = check(&mut wb, 0, 1, 8);
    assert!(steps.iter().any(|(t, _)| t.contains("[3+1]")), "{steps:?}");

    wb.set_input(0, 1, 8, "=SUM(SEQUENCE(100))").unwrap();
    let steps = check(&mut wb, 0, 1, 8);
    assert!(steps[0].1.ends_with(",…}") || steps[0].1.ends_with(";…}"), "{steps:?}");
    assert_eq!(steps.last().unwrap().1, "5050");
}

#[test]
fn steps_into_references() {
    let mut wb = book();
    wb.set_input(0, 1, 8, "=A6+A1").unwrap();
    let steps = wb.formula_steps(0, 1, 8).unwrap();
    let first = steps[0].target.clone().unwrap();
    assert_eq!((first.row, first.col, first.constant), (6, 1, None));
    assert_eq!(steps[1].target.clone().unwrap().constant.as_deref(), Some("3"));
    assert!(steps[2].target.is_none());
}
