//! GROUPBY and PIVOTBY: the layout over cells, xlsx files, and the data-sheet
//! version (one SQL query) against the calculation engine on the same rows.

use cellx_core::value::Scalar;
use cellx_core::workbook::Workbook;

/// region, product, year, qty, amount, paid
type Row = (Option<&'static str>, &'static str, f64, Option<f64>, f64, Option<bool>);

const ROWS: &[Row] = &[
    (Some("서울"), "사과", 2024.0, Some(3.0), 10.5, Some(true)),
    (Some("부산"), "배", 2024.0, Some(1.0), 20.0, Some(false)),
    (Some("서울"), "배", 2025.0, None, 30.25, Some(true)),
    (Some("Daegu"), "사과", 2025.0, Some(4.0), -5.0, None),
    (Some("daegu"), "감", 2024.0, Some(2.0), 7.0, Some(true)),
    (None, "감", 2025.0, Some(9.0), 1.0, Some(false)),
    (Some("부산"), "사과", 2024.0, Some(5.0), 12.0, Some(true)),
    (Some("서울"), "사과", 2025.0, Some(6.0), 8.0, Some(true)),
    (Some("부산"), "배", 2025.0, Some(7.0), 20.0, Some(true)),
];

const COLUMNS: &[(&str, &str)] =
    &[("region", "A"), ("product", "B"), ("year", "C"), ("qty", "D"), ("amount", "E"), ("paid", "F")];

fn number(n: f64) -> String {
    format!("{n}")
}

/// The rows both in the cells A1:F9 and in the data sheet `orders`.
fn book() -> Workbook {
    let mut wb = Workbook::new().unwrap();
    let mut cells = Vec::new();
    let mut values = Vec::new();
    for (i, (region, product, year, qty, amount, paid)) in ROWS.iter().enumerate() {
        let r = i as i32 + 1;
        let paid = paid.map(|p| if p { "TRUE" } else { "FALSE" });
        for (c, text) in [
            region.map(str::to_string),
            Some(product.to_string()),
            Some(number(*year)),
            qty.map(number),
            Some(number(*amount)),
            paid.map(str::to_string),
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(text) = text {
                cells.push((r, c as i32 + 1, text));
            }
        }
        values.push(format!(
            "({}, '{product}', {year}::DOUBLE, {}::DOUBLE, {amount}::DOUBLE, {}::BOOLEAN)",
            region.map_or("NULL".into(), |r| format!("'{r}'")),
            qty.map_or("NULL".into(), number),
            paid.unwrap_or("NULL"),
        ));
    }
    wb.set_inputs(0, &cells).unwrap();
    wb.data()
        .create_table_from_sql(
            "orders",
            &format!("SELECT * FROM (VALUES {}) AS t(region, product, year, qty, amount, paid)", values.join(", ")),
        )
        .unwrap();
    wb
}

fn text(v: &Scalar) -> String {
    match v {
        Scalar::Number(n) => format!("{}", (n * 1e9).round() / 1e9),
        other => other.display(),
    }
}

/// The result of a formula in H1, as rows of texts.
fn spill(wb: &mut Workbook, formula: &str) -> Vec<Vec<String>> {
    let (row, column) = (1, 8);
    wb.set_input(0, row, column, formula).unwrap();
    if let Some(e) = wb.detail(0, row, column).unwrap().bridge_error {
        panic!("{formula}: {e}");
    }
    let mut grid: Vec<Vec<String>> =
        (row..row + 60).map(|r| (column..column + 30).map(|c| text(&wb.value(0, r, c).unwrap())).collect()).collect();
    wb.set_input(0, row, column, "").unwrap();
    while grid.last().is_some_and(|r| r.iter().all(String::is_empty)) {
        grid.pop();
    }
    let width = grid.iter().map(|r| r.iter().rposition(|v| !v.is_empty()).map_or(0, |i| i + 1)).max().unwrap_or(0);
    grid.iter_mut().for_each(|r| r.truncate(width));
    grid
}

fn table(rows: &[&str]) -> Vec<Vec<String>> {
    let width = rows.iter().map(|r| r.split('|').count()).max().unwrap_or(0);
    let cells = |r: &&str| {
        let mut row: Vec<String> = r.split('|').map(|v| v.trim().to_string()).collect();
        row.resize(width, String::new());
        row
    };
    rows.iter().map(cells).collect()
}

fn check(wb: &mut Workbook, formula: &str, rows: &[&str]) {
    assert_eq!(spill(wb, formula), table(rows), "{formula}");
}

#[test]
fn groupby_over_cells() {
    let mut wb = book();
    let wb = &mut wb;
    check(wb, "=GROUPBY(B1:B9,E1:E9,SUM)", &["감|8", "배|70.25", "사과|25.5", "Total|103.75"]);
    check(wb, "=GROUPBY(B1:B9,E1:E9,SUM,,0,-2)", &["배|70.25", "사과|25.5", "감|8"]);
    check(wb, "=GROUPBY(B1:B9,E1:E9,SUM,,-1,-1)", &["Total|103.75", "사과|25.5", "배|70.25", "감|8"]);
    check(wb, "=GROUPBY(B1:B9,E1:E9,LAMBDA(x,MAX(x)-MIN(x)),,0)", &["감|6", "배|10.25", "사과|17"]);
    check(wb, "=GROUPBY(B1:B9,E1:E9,LAMBDA(x,all,SUM(x)/SUM(all)),,0,,C1:C9=2024)", &["감|0.141414141", "배|0.404040404", "사과|0.454545455"]);
    check(wb, "=GROUPBY(B1:B9,C1:C9,ARRAYTOTEXT,,0,,A1:A9=\"부산\")", &["배|2024, 2025", "사과|2024"]);
    // Text regardless of case is one group; blanks come last.
    check(wb, "=GROUPBY(A1:A9,D1:D9,COUNT,,0)", &["Daegu|2", "부산|3", "서울|2", "|1"]);
    // Several functions, with their names above or in a column.
    check(
        wb,
        "=GROUPBY(B1:B9,E1:E9,HSTACK(SUM,COUNT,PERCENTOF),,1)",
        &["|SUM|COUNT|PERCENTOF", "감|8|2|0.077108434", "배|70.25|3|0.677108434", "사과|25.5|4|0.245783133", "Total|103.75|9|1"],
    );
    check(
        wb,
        "=GROUPBY(B1:B9,E1:E9,VSTACK(HSTACK(SUM,COUNT),{\"합계\",\"건수\"}),,0,,B1:B9<>\"배\")",
        &["|합계|건수", "감|8|2", "사과|25.5|4"],
    );
    check(
        wb,
        "=GROUPBY(B1:B9,E1:E9,VSTACK(SUM,COUNT),,0,,B1:B9<>\"배\")",
        &["감|SUM|8", "감|COUNT|2", "사과|SUM|25.5", "사과|COUNT|4"],
    );
    // Two fields: subtotals below or above, generated headers.
    check(
        wb,
        "=GROUPBY(B1:C9,D1:E9,SUM,2,2,,B1:B9<>\"감\")",
        &[
            "Row Field 1|Row Field 2|Value 1|Value 2",
            "배|2024|1|20", "배|2025|7|50.25", "배||8|70.25",
            "사과|2024|8|22.5", "사과|2025|10|3", "사과||18|25.5",
            "Grand Total||26|95.75",
        ],
    );
    check(
        wb,
        "=GROUPBY(B1:C9,E1:E9,SUM,0,-2,-3,B1:B9<>\"감\")",
        &["Grand Total||95.75", "배||70.25", "배|2025|50.25", "배|2024|20", "사과||25.5", "사과|2024|22.5", "사과|2025|3"],
    );
    // field_relationship 1 sorts every row on its own.
    check(
        wb,
        "=GROUPBY(B1:C9,E1:E9,SUM,0,0,3,,1)",
        &["감|2025|1", "사과|2025|3", "감|2024|7", "배|2024|20", "사과|2024|22.5", "배|2025|50.25"],
    );
    for (formula, error) in [
        ("=GROUPBY(B1:B9,E1:E8,SUM)", "#VALUE!"),
        ("=GROUPBY(B1:B9,E1:E9,SUM,,2)", "#VALUE!"),
        ("=GROUPBY(B1:C9,E1:E9,SUM,,2,,,1)", "#VALUE!"),
        ("=GROUPBY(B1:B9,E1:E9,SUM,,,3)", "#VALUE!"),
        ("=GROUPBY(B1:B9,E1:E9,SUM,4)", "#VALUE!"),
        ("=GROUPBY(B1:B9,E1:E9,SUM,,,,E1:E9>1000)", "#CALC!"),
        ("=GROUPBY(B1:B9,E1:E9,5)", "#VALUE!"),
        ("=GROUPBY(B1:B9,E1:E9,NOSUCH)", "#NAME?"),
    ] {
        check(wb, formula, &[error]);
    }
}

#[test]
fn headers_in_the_data() {
    let mut wb = Workbook::new().unwrap();
    let cells = ["지역|상품|금액", "서울|사과|1", "부산|배|2", "서울|배|3"];
    let cells: Vec<(i32, i32, String)> = cells
        .iter()
        .enumerate()
        .flat_map(|(r, line)| line.split('|').enumerate().map(move |(c, v)| (r as i32 + 1, c as i32 + 1, v.to_string())))
        .collect();
    wb.set_inputs(0, &cells).unwrap();
    let wb = &mut wb;
    // Found by a text above a number: left out, and shown with two fields.
    check(wb, "=GROUPBY(A1:A4,C1:C4,SUM)", &["부산|2", "서울|4", "Total|6"]);
    check(wb, "=GROUPBY(A1:B4,C1:C4,SUM,,0)", &["지역|상품|금액", "부산|배|2", "서울|배|3", "서울|사과|1"]);
    check(wb, "=GROUPBY(A1:A4,C1:C4,SUM,3,0)", &["지역|금액", "부산|2", "서울|4"]);
    check(wb, "=GROUPBY(A1:B4,C1:C4,SUM,1,0)", &["부산|배|2", "서울|배|3", "서울|사과|1"]);
    check(
        wb,
        "=GROUPBY(A1:A4,C1:C4,HSTACK(SUM,MAX),3,0)",
        &["|SUM|MAX", "지역|금액|금액", "부산|2|2", "서울|4|3"],
    );
    check(
        wb,
        "=PIVOTBY(A1:A4,B1:B4,C1:C4,SUM,3)",
        &["|상품", "|배|사과|Total", "지역|금액|금액|금액", "부산|2||2", "서울|3|1|4", "Total|5|1|6"],
    );
}

#[test]
fn pivotby_over_cells() {
    let mut wb = book();
    let wb = &mut wb;
    check(
        wb,
        "=PIVOTBY(B1:B9,C1:C9,E1:E9,SUM)",
        &["|2024|2025|Total", "감|7|1|8", "배|20|50.25|70.25", "사과|22.5|3|25.5", "Total|49.5|54.25|103.75"],
    );
    // An empty intersection is blank; rows by their total, columns descending.
    check(
        wb,
        "=PIVOTBY(B1:B9,A1:A9,E1:E9,SUM,0,0,-2,0,-1,A1:A9<>\"\")",
        &["|서울|부산|Daegu", "배|30.25|40|", "사과|18.5|12|-5", "감|||7"],
    );
    // relative_to: columns, rows, everything.
    check(wb, "=PIVOTBY(B1:B9,C1:C9,D1:D9,PERCENTOF,0,0,,0,,B1:B9<>\"감\")", &["|2024|2025", "배|0.111111111|0.411764706", "사과|0.888888889|0.588235294"]);
    check(wb, "=PIVOTBY(B1:B9,C1:C9,D1:D9,PERCENTOF,0,0,,0,,B1:B9<>\"감\",1)", &["|2024|2025", "배|0.125|0.875", "사과|0.444444444|0.555555556"]);
    check(wb, "=PIVOTBY(B1:B9,C1:C9,D1:D9,PERCENTOF,0,0,,0,,B1:B9<>\"감\",2)", &["|2024|2025", "배|0.038461538|0.269230769", "사과|0.307692308|0.384615385"]);
    check(
        wb,
        "=PIVOTBY(C1:C9,B1:B9,E1:E9,HSTACK(SUM,COUNT),,0,,0,,B1:B9<>\"감\")",
        &["|배|배|사과|사과", "|SUM|COUNT|SUM|COUNT", "2024|20|1|22.5|2", "2025|50.25|2|3|2"],
    );
    // Without column fields it is GROUPBY.
    check(wb, "=PIVOTBY(B1:B9,,E1:E9,SUM)", &["감|8", "배|70.25", "사과|25.5", "Total|103.75"]);
}

/// A function's name where a LAMBDA is expected, outside GROUPBY too.
#[test]
fn functions_passed_by_name() {
    let mut wb = book();
    let wb = &mut wb;
    check(wb, "=BYROW(D1:E2,SUM)", &["13.5", "21"]);
    check(wb, "=BYCOL(D1:E2,MAX)", &["3|20"]);
    check(wb, "=MAP(E4:E5,ABS)", &["5", "7"]);
    check(wb, "=REDUCE(0,D1:D2,SUM)", &["4"]);
    check(wb, "=SCAN(0,D1:D2,SUM)", &["3", "4"]);
    check(wb, "=MAKEARRAY(2,2,PRODUCT)", &["1|2", "2|4"]);
    // A variable of that name is the variable.
    check(wb, "=LET(SUM,LAMBDA(x,7),BYROW(D1:E2,SUM))", &["7", "7"]);
    check(wb, "=PERCENTOF(D1:D2,D1:D4)", &["0.5"]);
}

/// Everything SQL can do gives what the engine gives for the same rows.
#[test]
fn data_sheets_match_the_engine() {
    let mut wb = book();
    let functions = [
        "SUM", "AVERAGE", "COUNT", "COUNTA", "MAX", "MIN", "MEDIAN", "PRODUCT", "STDEV.S", "STDEV.P", "VAR.S", "VAR.P",
        "PERCENTOF", "HSTACK(SUM,COUNT)", "VSTACK(SUM,AVERAGE)", "VSTACK(HSTACK(SUM,PERCENTOF),{\"합계\",\"비율\"})",
        "HSTACK(VSTACK(SUM,MAX),{\"합계\";\"최대\"})",
    ];
    let mut formulas = Vec::new();
    for f in functions {
        for value in ["qty", "amount", "paid", "region"] {
            formulas.push(format!("=GROUPBY({{region}},{{{value}}},{f})"));
            formulas.push(format!("=PIVOTBY({{product}},{{year}},{{{value}}},{f})"));
        }
        formulas.push(format!("=GROUPBY(HSTACK({{region}},{{product}}),{{qty}},{f},2,2)"));
        formulas.push(format!("=GROUPBY({{region}},{{qty}},{f},,-1,-2,{{amount}}>7)"));
        formulas.push(format!("=PIVOTBY(HSTACK({{region}},{{paid}}),HSTACK({{year}},{{product}}),{{amount}},{f},2,-2,,2,-1)"));
    }
    for rest in [
        "SUM,0,0,{-1,2}", "SUM,0,0,-3", "SUM,0,2,3", "SUM,0,-2,-3", "SUM,0,0,{2,1},,1", "SUM,0,0,-3,,1", "SUM,0,1,2,,1",
        "SUM,2,2,,({region}=\"서울\")+({region}=\"부산\")", "SUM,,,,{paid}", "COUNTA,0,,,{region}<>\"\"",
        "SUM,,,,{amount}>1000",
    ] {
        formulas.push(format!("=GROUPBY(HSTACK({{region}},{{year}}),{{amount}},{rest})"));
    }
    for relative in 0..=4 {
        formulas.push(format!(
            "=PIVOTBY(HSTACK({{region}},{{product}}),HSTACK({{paid}},{{year}}),{{amount}},PERCENTOF,,2,,2,,,{relative})"
        ));
    }
    for formula in [
        "=GROUPBY({region},HSTACK({qty},{amount}),SUM)",
        "=GROUPBY({region},HSTACK({qty},{amount}),HSTACK(SUM,AVERAGE),2)",
        "=GROUPBY({region},HSTACK({qty},{amount}),VSTACK(SUM,AVERAGE),2,,-3)",
        "=PIVOTBY({region},{product},HSTACK({qty},{amount}),SUM,2,,-3,,-2)",
        "=PIVOTBY({region},,{amount},SUM)",
        "=GROUPBY({year}-2000,{qty}*{amount},SUM)",
        "=GROUPBY(LEFT({product},1),{qty}*2,HSTACK(AVERAGE,COUNT,COUNTA))",
        "=GROUPBY({qty}>3,{amount},SUM)",
        // Inside another function.
        "=SUM(GROUPBY({region},{amount},SUM,,0))",
        "=TAKE(GROUPBY({region},{amount},SUM,,0,-2),2)",
    ] {
        formulas.push(formula.to_string());
    }
    let mut spills = 0;
    for formula in formulas {
        let with = |f: &dyn Fn(&str, &str) -> String| {
            COLUMNS.iter().fold(formula.clone(), |t, (name, letter)| t.replace(&format!("{{{name}}}"), &f(name, letter)))
        };
        let cells = with(&|_, letter| format!("{letter}1:{letter}9"));
        let data = with(&|name, _| format!("orders[{name}]"));
        let expected = spill(&mut wb, &cells);
        assert_eq!(spill(&mut wb, &data), expected, "{data}");
        spills += usize::from(expected.len() > 1);
    }
    assert!(spills > 150, "{spills}");
}

#[test]
fn data_sheet_specifics() {
    let mut wb = book();
    // The column names are the headers.
    check(&mut wb, "=GROUPBY(orders[product],orders[amount],SUM,3,0,,orders[product]<>\"배\")", &["product|amount", "감|8", "사과|25.5"]);
    wb.data().create_table_from_sql(
        "many",
        "SELECT i::DOUBLE AS id, (i % 5)::DOUBLE AS k, 1.0::DOUBLE AS v, '그룹' || (i % 3) AS s FROM range(300000) t(i)",
    )
    .unwrap();
    check(&mut wb, "=GROUPBY(many[k],many[v],SUM,,,,many[s]=\"그룹1\")", &["0|20000", "1|20000", "2|20000", "3|20000", "4|20000", "Total|100000"]);
    for (formula, message) in [
        ("=GROUPBY(many[id],many[v],SUM)", "펼칠 수 없습니다"),
        ("=GROUPBY(many[id],many[v],SUM,,,,many[id]<20000)", "20001행"),
        ("=GROUPBY(orders[region],orders[amount],LAMBDA(x,SUM(x)))", "LAMBDA"),
        ("=GROUPBY(orders[region],orders[amount],ARRAYTOTEXT)", "ARRAYTOTEXT"),
        ("=GROUPBY(orders[region],many[v],SUM)", "같은 데이터 시트"),
        ("=GROUPBY(orders[region],E1:E9,SUM)", "값에는"),
        ("=GROUPBY(orders[region],orders[amount],SUM,,2)", "합계 깊이"),
        ("=GROUPBY(orders[region],orders[amount],SUM,,,5)", "정렬 순서"),
        ("=GROUPBY(orders[region],1/(orders[qty]-3),SUM)", "오류가 나는 행"),
        ("=GROUPBY(orders[nope],orders[amount],SUM)", "nope"),
    ] {
        wb.set_input(0, 1, 8, formula).unwrap();
        assert_eq!(wb.value(0, 1, 8).unwrap(), Scalar::Error("#VALUE!".into()), "{formula}");
        let error = wb.detail(0, 1, 8).unwrap().bridge_error.unwrap_or_default();
        assert!(error.contains(message), "{formula}: {error}");
    }
}

fn sheet_xml(path: &std::path::Path) -> String {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut xml = String::new();
    zip.by_name("xl/worksheets/sheet1.xml").unwrap().read_to_string(&mut xml).unwrap();
    xml
}

/// xlsx files have the prefixes Excel writes, and read back as they were typed.
#[test]
fn xlsx_round_trip() {
    let mut wb = book();
    let formulas = [
        (8, "=GROUPBY(B1:B9,E1:E9,SUM)", "_xlfn.GROUPBY(B1:B9,E1:E9,_xleta.SUM)"),
        (12, "=GROUPBY(B1:B9,E1:E9,HSTACK(STDEV.S,PERCENTOF))", "_xlfn.GROUPBY(B1:B9,E1:E9,_xlfn.HSTACK(_xleta.STDEV.S,_xleta.PERCENTOF))"),
        (18, "=PIVOTBY(B1:B9,C1:C9,E1:E9,MAX)", "_xlfn.PIVOTBY(B1:B9,C1:C9,E1:E9,_xleta.MAX)"),
        (24, "=BYROW(D1:E9,SUM)", "_xlfn.BYROW(D1:E9,_xleta.SUM)"),
        (26, "=PERCENTOF(D1:D2,D1:D9)", "_xlfn.PERCENTOF(D1:D2,D1:D9)"),
    ];
    for (column, formula, _) in formulas {
        wb.set_input(0, 1, column, formula).unwrap();
    }
    // The groups of a data sheet are saved as their values; a formula longer
    // than Excel accepts is not written.
    wb.data().create_table_from_sql("many", "SELECT i::DOUBLE AS id, 1.0::DOUBLE AS v FROM range(3000) t(i)").unwrap();
    wb.set_input(0, 1, 30, "=GROUPBY(many[id],many[v],SUM)").unwrap();
    assert_eq!(wb.value(0, 3001, 31).unwrap(), Scalar::Number(3000.0));

    let dir = std::env::temp_dir().join(format!("cellx-groupby-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("groupby.xlsx");
    wb.save_xlsx(&path).unwrap();
    let xml = sheet_xml(&path);
    for (_, _, saved) in formulas {
        assert!(xml.contains(&format!(">{saved}</f>")), "{saved}");
    }
    assert!(xml.split("<f").skip(1).all(|f| f.find("</f>").unwrap_or(0) < 9000));

    let mut back = Workbook::open_xlsx(&path).unwrap();
    back.recalc().unwrap();
    for (column, formula, _) in formulas {
        assert_eq!(back.input(0, 1, column).unwrap(), formula);
        for (r, c) in [(1, column), (2, column), (2, column + 1), (4, column + 1)] {
            assert_eq!(text(&back.value(0, r, c).unwrap()), text(&wb.value(0, r, c).unwrap()), "{formula} {r},{c}");
        }
    }
    assert_eq!(back.value(0, 1, 30).unwrap(), Scalar::Number(0.0));
    assert_eq!(back.value(0, 3001, 31).unwrap(), Scalar::Number(3000.0));
    std::fs::remove_dir_all(&dir).ok();
}

/// A change of a cell the function reads recalculates the groups.
#[test]
fn incremental_recalculation() {
    let mut wb = book();
    wb.set_input(0, 1, 8, "=GROUPBY(B1:B9,E1:E9,SUM)").unwrap();
    assert_eq!(wb.value(0, 4, 9).unwrap(), Scalar::Number(103.75));
    wb.set_input(0, 1, 5, "110.5").unwrap();
    assert_eq!(wb.value(0, 4, 9).unwrap(), Scalar::Number(203.75));
    wb.set_input(0, 1, 2, "귤").unwrap();
    assert_eq!(wb.value(0, 2, 8).unwrap(), Scalar::Text("귤".into()));
    assert_eq!(wb.value(0, 5, 9).unwrap(), Scalar::Number(203.75));
}
