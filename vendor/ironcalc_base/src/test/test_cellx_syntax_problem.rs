#![allow(clippy::unwrap_used)]

use crate::arg_count::FormulaProblem;
use crate::test::util::new_empty_model;

fn problem(input: &str) -> Option<FormulaProblem> {
    new_empty_model().formula_entry_problem(0, 1, 1, input)
}

#[test]
fn syntax_errors_are_refused() {
    let inputs = ["=\"[\"+", "=1+", "=1**2", "=SUM(1))", "=(", "=)", "=*2", "=SUM(1,2)(", "=1+2)", "+1+"];
    let missed: Vec<&str> = inputs.into_iter().filter(|i| problem(i) != Some(FormulaProblem::Syntax)).collect();
    assert_eq!(missed, Vec::<&str>::new());
}

#[test]
fn formulas_excel_enters_are_not_refused() {
    let inputs = [
        "=1+2",
        "=1+2 ",
        "= 1 + 2",
        "=SUM( 1 , 2 )",
        "=SUM(1",
        "=SUM(1,ABS(2",
        "=ROUND(ABS(1.5),0",
        "=SUM(\")\"",
        "=\"a(b\"&\"(\"",
        "=NOSUCHFUNCTION(1,2,3)",
        "={1,2;3,4}",
        "=-A1",
        "=+A1",
        "=SUM(A:A)+SUM(1:1)",
        "=A1:B2 B1:C2",
        "=@A1:A3",
        "=LAMBDA(x,x+1)(2)",
        "=LET(x,1,x*2)",
        "=1%",
        "=[Book1.xlsx]Sheet1!A1",
        "='C:\\x\\[a.xlsx]Sheet1'!A1+1",
        "=[1]!NR_Global_B2",
        "=-1",
        "+A1",
        "-2",
        "hello",
        "12",
        "=",
        "",
    ];
    let refused: Vec<&str> = inputs.into_iter().filter(|i| problem(i).is_some()).collect();
    assert_eq!(refused, Vec::<&str>::new());
}

#[test]
fn argument_count_problems_are_reported_too() {
    assert!(matches!(problem("=ABS(1,2)"), Some(FormulaProblem::ArgCount(p)) if p.too_many));
    assert!(matches!(problem("=ROUND(1"), Some(FormulaProblem::ArgCount(p)) if !p.too_many));
}

#[test]
fn every_missing_parenthesis_is_added_on_entry() {
    let mut model = new_empty_model();
    model.set_user_input(0, 1, 1, "=SUM(1,ABS(-2".to_string()).unwrap();
    model.set_user_input(0, 2, 1, "=ROUND(ABS(SUM(1.26,0)),1".to_string()).unwrap();
    model.set_user_input(0, 3, 1, "=CONCAT(\")\",\"(\"".to_string()).unwrap();
    model.evaluate();
    assert_eq!(model.get_cell_formula(0, 1, 1).unwrap().unwrap(), "=SUM(1,ABS(-2))");
    assert_eq!(model.get_formatted_cell_value(0, 1, 1).unwrap(), "3");
    assert_eq!(model.get_cell_formula(0, 2, 1).unwrap().unwrap(), "=ROUND(ABS(SUM(1.26,0)),1)");
    assert_eq!(model.get_formatted_cell_value(0, 2, 1).unwrap(), "1.3");
    assert_eq!(model.get_formatted_cell_value(0, 3, 1).unwrap(), ")(");
}
