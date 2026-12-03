#![allow(clippy::unwrap_used)]

use crate::arg_count::ArgCountProblem;
use crate::test::util::new_empty_model;

fn problem(input: &str) -> Option<(String, bool)> {
    let model = new_empty_model();
    model
        .argument_count_problem(0, 1, 1, input)
        .map(|ArgCountProblem { function, too_many }| (function, too_many))
}

fn many(f: &str) -> Option<(String, bool)> {
    Some((f.to_string(), true))
}

fn few(f: &str) -> Option<(String, bool)> {
    Some((f.to_string(), false))
}

#[test]
fn accepted_counts() {
    for input in [
        "=FLOOR(1.2,1)",
        "=SUM(1,2,3,4,5,6,7,8,9,10,11,12)",
        "=SUM(A1:A3)",
        "=IF(A1,1)",
        "=IF(A1,1,2)",
        "=ROUND(1.5,0)+LOG(8)+LOG(8,2)",
        "=TODAY()",
        "=PI()*2",
        "=LET(x,1,y,2,x+y)",
        "=LAMBDA(a,b,a+b)(1,2)",
        "=TEXT(1,\"0\")&VLOOKUP(1,A1:B2,2,FALSE)",
        "=IFS(A1,1,TRUE,2)",
        "=SWITCH(A1,1,\"a\",\"b\")",
        "=NOSUCHFUNCTION(1,2,3)",
        "=SUM(1,",
        "=SUM(1,2",
        "=1+",
        "hello",
        "12",
        "",
    ] {
        assert_eq!(problem(input), None, "{input}");
    }
}

#[test]
fn too_many() {
    assert_eq!(problem("=FLOOR(1.2,1,2)"), many("FLOOR"));
    assert_eq!(problem("=ABS(1,2)"), many("ABS"));
    assert_eq!(problem("=PI(1)"), many("PI"));
    assert_eq!(problem("=TRUE(1)"), many("TRUE"));
    assert_eq!(problem("=IF(A1,1,2,3)"), many("IF"));
    assert_eq!(problem("=ROUND(1,2,3"), many("ROUND"));
}

#[test]
fn too_few() {
    assert_eq!(problem("=ABS()"), few("ABS"));
    assert_eq!(problem("=FLOOR()"), few("FLOOR"));
    assert_eq!(problem("=ROUND(1)"), few("ROUND"));
    assert_eq!(problem("=VLOOKUP(1,A1:B2)"), few("VLOOKUP"));
    assert_eq!(problem("=MID(\"abc\",1)"), few("MID"));
}

#[test]
fn nested_and_untaken_branches() {
    // Excel checks the call even where it would never be evaluated.
    assert_eq!(problem("=IF(TRUE,1,ABS(1,2))"), many("ABS"));
    assert_eq!(problem("=SUM(1,ROUND(2))*3"), few("ROUND"));
    assert_eq!(problem("=-ABS(1,2)"), many("ABS"));
    assert_eq!(problem("=LET(x,ROUND(1),x)"), few("ROUND"));
    // The outermost wrong call is reported first.
    assert_eq!(problem("=ROUND(ABS(1,2))"), few("ROUND"));
}
