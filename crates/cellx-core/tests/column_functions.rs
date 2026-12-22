//! Functions of data-sheet columns against the calculation engine: the same
//! expression over the same values in a regular sheet and in a data sheet
//! must give the same result.

use cellx_core::value::Scalar;
use cellx_core::workbook::Workbook;

/// `n` a number, `s` a text, `d` a date (its serial in the sheet), `b` TRUE/FALSE.
const ROWS: &[(Option<f64>, Option<&str>, Option<&str>, Option<bool>)] = &[
    (Some(1.005), Some("서울 강남"), Some("2026-01-05"), Some(true)),
    (Some(-2.5), Some("Busan"), Some("2025-12-31"), Some(false)),
    (Some(409.99999999999994), Some("  a  b "), Some("2024-02-29"), None),
    (None, None, None, Some(true)),
    (Some(1234567.891), Some("12"), Some("1999-06-15"), Some(true)),
    (Some(0.5), Some("a*b"), Some("1900-03-01"), Some(false)),
    (Some(-0.05), Some("ABC-001"), Some("2026-11-30"), Some(true)),
    (Some(7.0), Some("abc-200"), Some("2000-01-01"), Some(false)),
];

const EXPRESSIONS: &[&str] = &[
    "ABS(n)", "INT(n)", "SIGN(n)", "ROUND(n,2)", "ROUND(n,0)", "ROUND(n,-2)", "ROUNDUP(n,1)", "ROUNDDOWN(n,1)",
    "TRUNC(n)", "TRUNC(n,1)", "MOD(n,3)", "MOD(n,-3)", "SQRT(ABS(n))", "SQRT(n)", "EXP(n/1000000)", "LN(ABS(n)+1)",
    "LOG10(ABS(n)+1)", "POWER(n,2)", "n^2", "-n^2", "2^n", "n%", "MOD(n,0)", "n^0.5", "n^0",
    "YEAR(d)", "MONTH(d)", "DAY(d)", "WEEKDAY(d)", "WEEKDAY(d,2)", "WEEKDAY(d,3)", "WEEKDAY(d,11)", "WEEKDAY(d,16)",
    "(YEAR(d)=2026)*n", "(TEXT(d,\"yyyy-mm\")=\"2026-01\")*n", "(TEXT(d,\"yyyy년 m월\")=\"2026년 1월\")*1", "YEAR(n)",
    "HOUR(ABS(n))", "MINUTE(ABS(n))", "SECOND(ABS(n))",
    "LEN(s)", "LEN(n)", "LEN(TRIM(s))", "(LEFT(s,2)=\"서울\")*1", "(LEFT(s)=\"A\")*1", "(RIGHT(s,3)=\"001\")*n",
    "(MID(s,2,3)=\"BC-\")*1", "(UPPER(s)=\"BUSAN\")*1", "EXACT(LOWER(s),\"busan\")*1", "EXACT(s,\"busan\")*1",
    "LEN(SUBSTITUTE(s,\"a\",\"xyz\"))", "ISNUMBER(SEARCH(\"a\",s))*1", "ISNUMBER(FIND(\"a\",s))*1",
    "ISNUMBER(SEARCH(\"a~*b\",s))*1", "ISNUMBER(SEARCH(\"a*0\",s))*1", "IFERROR(SEARCH(\"b?\",s),0)", "IFERROR(FIND(\"b\",s),0)",
    "SEARCH(\"a\",s)", "IFERROR(VALUE(s),0)", "VALUE(s)", "LEFT(s,-1)*1", "(s&\"-\"&n=\"abc-200-7\")*1", "LEN(n&\"원\")", "LEN(b&\"\")",
    "IF(n>0,n)", "IF(n>0,n,0)", "IF(n>0,n,\"\")", "IF(n,1,2)", "IF(s=\"Busan\",\"x\",\"y\")", "IF(n>0,n)*1", "IF(n>0,n,\"\")*1",
    "IF(n>0,IF(n<10,n),\"\")", "IF(ISNUMBER(n),n,s)", "IFERROR(1/n,-1)", "IFERROR(IF(n>0,SQRT(n),1/0),0)", "NOT(b)*1", "(NOT(n>0))*n",
    "ISNUMBER(n)*1", "ISNUMBER(s)*1", "ISTEXT(s)*1", "ISBLANK(s)*1", "ISBLANK(n)*1", "ISERROR(1/n)*1", "ISERROR(n)*1",
    "(TEXT(ABS(n),\"000\")=\"007\")*1", "LEN(TEXT(n,\"0\"))", "IF(s<>\"\",LEN(s),#N/A)",
];

fn close(a: &Scalar, b: &Scalar) -> bool {
    match (a, b) {
        (Scalar::Number(x), Scalar::Number(y)) => (x - y).abs() <= 1e-9 * x.abs().max(1.0),
        _ => a == b,
    }
}

/// The expression with `n`, `s`, `d`, `b` as ranges or columns.
fn with_columns(expression: &str, name: impl Fn(char) -> String) -> String {
    let chars: Vec<char> = expression.chars().collect();
    let mut out = String::new();
    let mut quoted = false;
    for (i, c) in chars.iter().enumerate() {
        quoted ^= *c == '"';
        let alone = |j: Option<usize>| j.and_then(|j| chars.get(j)).is_none_or(|x| !x.is_alphanumeric());
        if !quoted && "nsdb".contains(*c) && alone(i.checked_sub(1)) && alone(Some(i + 1)) {
            out.push_str(&name(*c));
        } else {
            out.push(*c);
        }
    }
    out
}

#[test]
fn column_functions_agree_with_the_calculation_engine() {
    let dir = std::env::temp_dir().join(format!("cellx-colfunc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut wb = Workbook::new().unwrap();
    let mut csv = String::from("n,s,d,b\n");
    let mut cells = Vec::new();
    for (i, (n, s, d, b)) in ROWS.iter().enumerate() {
        let r = i as i32 + 1;
        let n = n.map(|n| format!("{n:?}")).unwrap_or_default();
        let b = b.map(|b| if b { "TRUE" } else { "FALSE" }).unwrap_or_default();
        csv.push_str(&format!("{n},{},{},{b}\n", s.map(|s| format!("\"{s}\"")).unwrap_or_default(), d.unwrap_or_default()));
        cells.push((r, 1, n));
        // "'": a text cell even when it looks like a number.
        cells.push((r, 2, s.map(|s| format!("'{s}")).unwrap_or_default()));
        cells.push((r, 3, d.map(|d| d.to_string()).unwrap_or_default()));
        cells.push((r, 4, b.to_string()));
    }
    let path = dir.join("rows.csv");
    std::fs::write(&path, csv).unwrap();
    wb.import_data(&path, "t").unwrap();
    wb.set_inputs(0, &cells).unwrap();

    let last = ROWS.len();
    let range = |c: char| format!("{0}$1:{0}${last}", ["A", "B", "C", "D"]["nsdb".find(c).unwrap()]);
    let column = |c: char| format!("t[{c}]");
    let mut differences = Vec::new();
    for e in EXPRESSIONS {
        for f in ["SUMPRODUCT", "SUM", "AVERAGE", "COUNT", "MAX", "MEDIAN"] {
            let sheet = format!("={f}({})", with_columns(e, range));
            let data = format!("={f}({})", with_columns(e, column));
            wb.set_inputs(0, &[(1, 8, sheet.clone()), (2, 8, data.clone())]).unwrap();
            let want = wb.value(0, 1, 8).unwrap();
            let got = wb.value(0, 2, 8).unwrap();
            if !close(&want, &got) {
                differences.push(format!("{data}: {got:?}, engine {want:?}"));
            }
        }
    }
    // Excel's IF gives 0 for an empty cell and for an omitted argument, so they
    // count (`AVERAGE(IF(x,range))` with blanks). The engine skips them here.
    for (formula, want) in [
        ("=COUNT(IF(t[b],t[n],-t[n]))", 8.0),
        ("=SUM(IF(t[b],t[n],-t[n]))", 1234153.846),
        ("=COUNT(IF(TRUE,,t[n]))", 8.0),
        ("=AVERAGE(IF(TRUE,,t[n]))", 0.0),
    ] {
        wb.set_input(0, 1, 8, formula).unwrap();
        let got = wb.value(0, 1, 8).unwrap();
        assert!(close(&Scalar::Number(want), &got), "{formula}: {got:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(differences.is_empty(), "{} differ:\n{}", differences.len(), differences.join("\n"));
}

/// 1,000만 행에서 자주 쓰는 식의 시간: `cargo test --release -- --ignored --nocapture column_functions_timing`.
#[test]
#[ignore]
fn column_functions_timing() {
    let mut wb = Workbook::new().unwrap();
    wb.data()
        .create_table_from_sql(
            "t",
            "SELECT (i % 1000) / 7.0 AS n, 'code-' || (i % 5000) AS s, DATE '2020-01-01' + CAST(i % 2500 AS INTEGER) AS d
             FROM range(10000000) r(i)",
        )
        .unwrap();
    for e in [
        "=SUMPRODUCT((YEAR(t[d])=2024)*t[n])",
        "=SUMPRODUCT((TEXT(t[d],\"yyyy-mm\")=\"2024-03\")*t[n])",
        "=SUMPRODUCT((LEFT(t[s],6)=\"code-1\")*t[n])",
        "=SUMPRODUCT(ISNUMBER(SEARCH(\"99\",t[s]))*t[n])",
        "=AVERAGE(IF(t[n]>50,t[n]))",
        "=SUMPRODUCT(ROUND(t[n],1))",
    ] {
        let start = std::time::Instant::now();
        wb.set_input(0, 1, 1, e).unwrap();
        println!("{e}: {:?} in {:?}", wb.value(0, 1, 1).unwrap(), start.elapsed());
    }
}
