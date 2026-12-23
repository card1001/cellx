//! Synthetic data and performance measurements.

use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use anyhow::Result;
use cellx_core::bridge;
use cellx_core::Workbook;

/// Small deterministic PRNG so every run produces the same file.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

const REGIONS: &[&str] = &[
    "서울", "부산", "대구", "인천", "광주", "대전", "울산", "세종", "경기", "강원", "충북", "충남",
    "전북", "전남", "경북", "경남", "제주",
];
const CATEGORIES: &[&str] = &[
    "생활가전", "주방가전", "디지털", "패션", "뷰티", "식품", "도서", "스포츠", "완구", "가구",
    "반려동물", "자동차용품",
];

fn civil(days_since_epoch: i64) -> (i64, i64, i64) {
    let z = days_since_epoch + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Writes an orders CSV with mixed types, duplicates, NULLs, low- and high-cardinality columns.
pub fn generate(rows: u64, out: &Path) -> Result<()> {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut w = BufWriter::with_capacity(1 << 20, std::fs::File::create(out)?);
    writeln!(w, "id,customer_id,product_id,order_date,category,region,quantity,unit_price,amount,status")?;
    // 2024-01-01 is day 19723 since 1970-01-01.
    for id in 1..=rows {
        let (y, m, d) = civil(19723 + rng.below(900) as i64);
        let qty = 1 + rng.below(20);
        let price = 1000 + rng.below(199) * 1000;
        let status = match rng.below(100) {
            0..=89 => "정상",
            90..=96 => "취소",
            _ => "환불",
        };
        let amount = if rng.below(100) == 0 { String::new() } else { (qty * price).to_string() };
        writeln!(
            w,
            "{id},{},{},{y:04}-{m:02}-{d:02},{},{},{qty},{price},{amount},{status}",
            1 + rng.below(rows / 10 + 1),
            1 + rng.below(5000),
            CATEGORIES[rng.below(CATEGORIES.len() as u64) as usize],
            REGIONS[rng.below(REGIONS.len() as u64) as usize],
        )?;
    }
    w.flush()?;
    Ok(())
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n == 0 {
        0.0
    } else if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

fn p95(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    if v.is_empty() {
        return 0.0;
    }
    let idx = ((v.len() as f64) * 0.95).ceil() as usize;
    v[idx.saturating_sub(1).min(v.len() - 1)]
}

pub const DATA_FORMULAS: &[(&str, &str)] = &[
    ("SUM 전체", "=SUM(orders[amount])"),
    ("SUMIFS 조건 1개", "=SUMIFS(orders[amount], orders[region], \"서울\")"),
    (
        "SUMIFS 조건 2개(날짜)",
        "=SUMIFS(orders[amount], orders[region], \"서울\", orders[order_date], \">=2025-01-01\")",
    ),
    ("COUNTIFS 와일드카드", "=COUNTIFS(orders[status], \"취소\", orders[category], \"*가전\")"),
    ("AVERAGEIFS", "=AVERAGEIFS(orders[amount], orders[quantity], \">=10\")"),
    ("XLOOKUP", "=XLOOKUP(500000, orders[id], orders[amount], \"없음\")"),
    (
        "DQUERY 그룹 집계",
        "=DQUERY(\"SELECT region, SUM(amount) AS total FROM orders GROUP BY 1 ORDER BY 2 DESC\")",
    ),
];

/// Imports a CSV as the `orders` data sheet and times bridge formulas on it.
pub fn bench_data(csv: &Path, runs: usize) -> Result<()> {
    let mut wb = Workbook::new()?;
    println!("DuckDB {}", wb.data().duckdb_version()?);
    let size = std::fs::metadata(csv)?.len();
    let t = Instant::now();
    let info = wb.import_data(csv, "orders")?;
    let import_ms = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "가져오기: {} 행, {:.1} MB, {:.0} ms ({:.0} 만 행/초)",
        info.rows,
        size as f64 / 1e6,
        import_ms,
        info.rows as f64 / (import_ms / 1000.0) / 1e4
    );
    bench_formulas(&mut wb, runs)
}

/// SQL that makes the `orders` rows inside DuckDB, with the same columns and
/// distributions as [`generate`].
fn orders_sql(rows: u64) -> String {
    let list = |items: &[&str]| {
        items.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>().join(", ")
    };
    // hash(i, k) gives each column its own pseudo-random stream.
    format!(
        "SELECT id, customer_id, product_id, order_date, category, region, quantity, unit_price, \
                CASE WHEN hash(id, 9) % 100 = 0 THEN NULL ELSE quantity * unit_price END AS amount, status \
         FROM (SELECT i AS id, \
                      CAST(1 + hash(i, 1) % {cust} AS BIGINT) AS customer_id, \
                      CAST(1 + hash(i, 2) % 5000 AS BIGINT) AS product_id, \
                      DATE '2024-01-01' + CAST(hash(i, 3) % 900 AS INTEGER) AS order_date, \
                      [{cats}][CAST(1 + hash(i, 4) % {ncat} AS BIGINT)] AS category, \
                      [{regs}][CAST(1 + hash(i, 5) % {nreg} AS BIGINT)] AS region, \
                      CAST(1 + hash(i, 6) % 20 AS BIGINT) AS quantity, \
                      CAST(1000 + hash(i, 7) % 199 * 1000 AS BIGINT) AS unit_price, \
                      CASE WHEN hash(i, 8) % 100 < 90 THEN '정상' WHEN hash(i, 8) % 100 < 97 THEN '취소' ELSE '환불' END AS status \
               FROM range(1, {end}) t(i))",
        cust = rows / 10 + 1,
        cats = list(CATEGORIES),
        ncat = CATEGORIES.len(),
        regs = list(REGIONS),
        nreg = REGIONS.len(),
        end = rows + 1,
    )
}

/// Like `bench_data`, but the orders are generated inside a DuckDB file
/// (`db`), with the same columns and distributions as `generate`, so row
/// counts far beyond what fits on disk as CSV can be measured.
pub fn bench_data_generated(rows: u64, db: &Path, runs: usize) -> Result<()> {
    let mut wb = Workbook::new()?;
    println!("DuckDB {}", wb.data().duckdb_version()?);
    let _ = std::fs::remove_file(db);
    let _ = std::fs::remove_file(db.with_extension("duckdb.wal"));
    wb.persist_data_to(db)?;
    let sql = orders_sql(rows);
    let t = Instant::now();
    let info = wb.data().create_table_from_sql("orders", &sql)?;
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    wb.data().checkpoint()?;
    let size = std::fs::metadata(db).map(|m| m.len()).unwrap_or(0);
    println!(
        "생성: {} 행, {:.0} ms, 데이터 파일 {:.1} MB",
        info.rows,
        ms,
        size as f64 / 1e6
    );
    bench_sorted_page_view(&mut wb, runs)?;
    bench_formulas(&mut wb, runs)
}

/// Compares deep sorted OFFSET requests with keyset requests at the same page boundaries.
/// Cursor setup is deliberately outside the timed section; this measures per-page latency,
/// not the cumulative cost of traversing from the first page.
/// Measures the actual sorted-grid page path, including its saved row-order view
/// for deep offsets. Each depth is warmed before timing to separate setup from scrolling.
fn bench_sorted_page_view(wb: &mut Workbook, runs: usize) -> Result<()> {
    use cellx_core::data::Sort;
    const PAGE: u64 = 256;
    let sort = Sort { column: "amount".into(), descending: true, list: None };
    let total = wb.data_page("orders", 0, 1, Some(&sort), &[])?.total;
    let depths = [0_u64, 10, 100, 1_000, 10_000, 25_000];
    println!("\\n정렬된 표 페이지 조회 (저장 정렬 뷰 경로, 페이지 크기 {PAGE})");
    println!("{:<16} {:>12} {:>12} {:>12} {:>12}", "페이지", "준비 ms", "중앙값 ms", "P95 ms", "행 수");
    for page_index in depths {
        let offset = page_index.saturating_mul(PAGE);
        if offset >= total { continue; }
        let started = Instant::now();
        let expected = wb.data_page("orders", offset, PAGE, Some(&sort), &[])?;
        let warmup_ms = started.elapsed().as_secs_f64() * 1000.0;
        let mut times = Vec::with_capacity(runs.max(1));
        let mut last_ids = Vec::new();
        for _ in 0..runs.max(1) {
            let started = Instant::now();
            let result = wb.data_page("orders", offset, PAGE, Some(&sort), &[])?;
            times.push(started.elapsed().as_secs_f64() * 1000.0);
            last_ids = result.row_ids;
        }
        if expected.row_ids != last_ids { anyhow::bail!("정렬 페이지 결과가 반복 조회 간 일치하지 않습니다: page={page_index}"); }
        println!("{:<16} {:>12.2} {:>12.2} {:>12.2} {:>12}", page_index, warmup_ms, median(times.clone()), p95(times), last_ids.len());
    }
    Ok(())
}

/// What the data-sheet grid asks for while scrolling, sorting and filtering.
fn bench_grid(wb: &mut Workbook, runs: usize) -> Result<()> {
    use cellx_core::data::{ColumnFilter, Sort};
    let total = wb.data_page("orders", 0, 1, None, &[])?.total;
    let f = |c: &str, v: &str| ColumnFilter { column: c.into(), criterion: v.into() };
    let region_filter = vec![f("region", "서울")];
    let combined_filter = vec![f("region", "서울"), f("category", "*가전")];
    let region_total = wb.data_page("orders", 0, 1, None, &region_filter)?.total;
    let combined_total = wb.data_page(
        "orders", 0, 1, Some(&Sort { column: "order_date".into(), descending: false, list: None }), &combined_filter
    )?.total;
    let cases: Vec<(&str, u64, Option<Sort>, Vec<ColumnFilter>)> = vec![
        ("첫 화면 (100행)", 0, None, vec![]),
        ("가운데로 스크롤", total / 2, None, vec![]),
        ("금액 내림차순 정렬", 0, Some(Sort { column: "amount".into(), descending: true, list: None }), vec![]),
        ("정렬 후 가운데", total / 2, Some(Sort { column: "amount".into(), descending: true, list: None }), vec![]),
        ("정렬 후 깊은 위치", total.saturating_sub(100), Some(Sort { column: "amount".into(), descending: true, list: None }), vec![]),
        ("정렬 후 임의 점프", total.saturating_mul(3) / 4, Some(Sort { column: "amount".into(), descending: true, list: None }), vec![]),
        ("오름차순 깊은 위치", total.saturating_mul(3) / 4, Some(Sort { column: "amount".into(), descending: false, list: None }), vec![]),
        ("필터 지역=서울", 0, None, region_filter.clone()),
        ("필터 지역=서울 깊은 위치", region_total / 2, None, region_filter),
        ("필터 2개 + 정렬", 0, Some(Sort { column: "order_date".into(), descending: false, list: None }), combined_filter.clone()),
        ("필터 + 정렬 깊은 위치", combined_total / 2, Some(Sort { column: "order_date".into(), descending: false, list: None }), combined_filter),
    ];
    println!("\n{:<30} {:>12} {:>12} {:>12} {:>14}", "격자 작업", "첫 요청 ms", "중앙값 ms", "P95 ms", "일치 행");
    for (label, offset, sort, filters) in cases {
        let mut times = Vec::with_capacity(runs);
        let mut matched = 0;
        for _ in 0..runs.max(1) {
            let t = Instant::now();
            let page = wb.data_page("orders", offset, 100, sort.as_ref(), &filters)?;
            times.push(t.elapsed().as_secs_f64() * 1000.0);
            matched = page.total;
        }
        println!("{:<24} {:>12.1} {:>12.1} {:>14}", label, times[0], median(times.clone()), matched);
    }
    Ok(())
}

fn bench_formulas(wb: &mut Workbook, runs: usize) -> Result<()> {
    bench_grid(wb, runs)?;
    println!("\n{:<24} {:>12} {:>12} {:>12} {:>14}  결과", "수식", "첫 계산 ms", "중앙값 ms", "P95 ms", "캐시 적중 ms");
    for (i, (label, formula)) in DATA_FORMULAS.iter().enumerate() {
        let row = i as i32 + 1;
        let stats = wb.set_input(0, row, 1, formula)?;
        let first = stats.bridge_ms + stats.calc_ms;

        // Engine time without the cache, measured on the compiled SQL directly.
        let calls = bridge::find_calls(formula, &|n| n.eq_ignore_ascii_case("orders"));
        let call = calls.into_iter().next().expect("bridge call")?;
        struct NoCells;
        impl bridge::CellResolver for NoCells {
            fn cell_value(&self, _: &bridge::CellRef) -> cellx_core::Scalar {
                cellx_core::Scalar::Empty
            }
        }
        let compiled = bridge::compile(&call, wb.data(), &NoCells)?;
        let mut times = Vec::with_capacity(runs);
        for _ in 0..runs {
            let t = Instant::now();
            let v = bridge::execute(&compiled, wb.data())?;
            std::hint::black_box(&v);
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }

        // Same formula in another cell: served from the bridge cache.
        let cached = wb.set_input(0, row, 3, formula)?;
        let shown = wb.detail(0, row, 1)?.text;
        let shown = if shown.chars().count() > 28 {
            format!("{}…", shown.chars().take(28).collect::<String>())
        } else {
            shown
        };
        println!(
            "{:<24} {:>12.1} {:>12.1} {:>12.1} {:>14.2}  {}",
            label,
            first,
            median(times.clone()),
            p95(times),
            cached.bridge_ms + cached.calc_ms,
            shown
        );
    }
    Ok(())
}

/// Times the calculation engine on a generated sheet of ordinary formulas.
pub fn bench_calc(rows: i32) -> Result<()> {
    let mut wb = Workbook::new()?;
    let mut cells = Vec::with_capacity(rows as usize * 5);
    for r in 1..=rows {
        cells.push((r, 1, format!("{}", (r * 7919) % 1000)));
        cells.push((r, 2, format!("=A{r}*2+1")));
        cells.push((r, 3, format!("=IF(B{r}>1000,B{r},0)")));
        cells.push((r, 4, format!("=ROUND(C{r}/3,2)")));
        cells.push((r, 5, format!("=TEXT(D{r},\"0.00\")&\"원\"")));
    }
    let t = Instant::now();
    let stats = wb.set_inputs(0, &cells)?;
    let total = t.elapsed().as_secs_f64() * 1000.0;
    println!(
        "수식 {}개 입력 + 전체 계산: {:.0} ms (계산 {:.0} ms)",
        rows * 4,
        total,
        stats.calc_ms
    );
    let mut edits = Vec::new();
    for i in 0..5 {
        let s = wb.set_input(0, 1 + i * 10, 1, &format!("{}", 500 + i))?;
        edits.push(s.calc_ms);
    }
    println!("셀 하나 수정 후 재계산: 중앙값 {:.1} ms", median(edits));

    // Lookups: the pattern that makes large Excel workbooks slow.
    let lookups = (rows / 10).clamp(100, 5000);
    let mut cells = Vec::new();
    for r in 1..=lookups {
        cells.push((r, 7, format!("=VLOOKUP({},A$1:B${rows},2,FALSE)", (r * 31) % 1000)));
    }
    let s = wb.set_inputs(0, &cells)?;
    println!("VLOOKUP {lookups}개 (범위 {rows}행) 추가 후 전체 계산: {:.0} ms", s.calc_ms);
    Ok(())
}

/// Builds a sample project: an `orders` data sheet and a summary sheet of bridge formulas.
pub fn make_demo(csv: &Path, out: &Path) -> Result<()> {
    let mut wb = Workbook::new()?;
    let info = wb.import_data(csv, "orders")?;
    wb.rename_sheet(0, "요약")?;
    let mut cells: Vec<(i32, i32, String)> = vec![
        (1, 1, "지역별 매출 요약 — 데이터 시트 orders".into()),
        (2, 1, format!("원본 {}행 · 수식은 orders[열]을 참조하고 DuckDB에서 계산됩니다", info.rows)),
        (4, 1, "지역".into()),
        (4, 2, "매출 합계".into()),
        (4, 3, "주문 수".into()),
        (4, 4, "취소율(%)".into()),
        (4, 5, "기준일 이후 매출".into()),
        (4, 7, "기준일".into()),
        (4, 8, "2025-01-01".into()),
    ];
    for (i, region) in REGIONS.iter().enumerate() {
        let r = 5 + i as i32;
        cells.push((r, 1, region.to_string()));
        cells.push((r, 2, format!("=SUMIFS(orders[amount], orders[region], A{r})")));
        cells.push((r, 3, format!("=COUNTIFS(orders[region], A{r})")));
        cells.push((
            r,
            4,
            format!("=ROUND(COUNTIFS(orders[region], A{r}, orders[status], \"취소\") / C{r} * 100, 2)"),
        ));
        cells.push((r, 5, format!("=SUMIFS(orders[amount], orders[region], A{r}, orders[order_date], \">=\"&$H$4)")));
    }
    let last = 4 + REGIONS.len() as i32;
    cells.push((last + 1, 1, "합계".into()));
    cells.push((last + 1, 2, format!("=SUM(B5:B{last})")));
    cells.push((last + 1, 3, format!("=SUM(C5:C{last})")));
    cells.push((last + 1, 5, format!("=SUM(E5:E{last})")));
    cells.push((last + 3, 1, "카테고리별 주문 수 (DQUERY)".into()));
    cells.push((
        last + 4,
        1,
        "=DQUERY(\"SELECT category, COUNT(*) AS orders, SUM(amount) AS total FROM orders GROUP BY 1 ORDER BY 3 DESC\")".into(),
    ));
    let t = Instant::now();
    let stats = wb.set_inputs(0, &cells)?;
    for (col, w) in [(1, 150.0), (2, 150.0), (3, 110.0), (4, 100.0), (5, 160.0), (7, 70.0), (8, 100.0)] {
        wb.set_column_width(0, col, col, w)?;
    }
    println!(
        "수식 {}개 계산: {:.0} ms (데이터 엔진 {:.0} ms, 호출 {}회)",
        wb.bridge_formula_count(),
        t.elapsed().as_secs_f64() * 1000.0,
        stats.bridge_ms,
        stats.bridge_calls
    );
    cellx_core::project::save_project(&mut wb, out)?;
    println!("저장: {}", out.display());
    Ok(())
}

/// Pads `s` to `width` terminal columns (Hangul and other wide characters take two).
fn pad(s: &str, width: usize) -> String {
    let w: usize = s.chars().map(|c| if c >= '\u{1100}' { 2 } else { 1 }).sum();
    format!("{s}{}", " ".repeat(width.saturating_sub(w)))
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// Times what a person does with a large ordinary sheet: build, save and open xlsx,
/// scroll, sort, filter, insert rows, format, copy and paste, undo.
pub fn bench_sheet(rows: i32, dir: &Path) -> Result<()> {
    use cellx_core::datatools::{ColumnFilter, SortKey};
    use cellx_core::workbook::CellRange;
    let mut rng = Rng(0x2545_F491_4F6C_DD1D);
    let mut wb = Workbook::new()?;
    let header = ["주문번호", "지역", "카테고리", "주문일", "수량", "단가", "금액", "구분"];
    let mut cells = Vec::with_capacity(rows as usize * 8 + 8);
    for (i, h) in header.iter().enumerate() {
        cells.push((1, i as i32 + 1, h.to_string()));
    }
    for r in 2..=rows + 1 {
        let (y, m, d) = civil(19723 + rng.below(900) as i64);
        cells.push((r, 1, format!("{}", 100000 + r)));
        cells.push((r, 2, REGIONS[rng.below(REGIONS.len() as u64) as usize].to_string()));
        cells.push((r, 3, CATEGORIES[rng.below(CATEGORIES.len() as u64) as usize].to_string()));
        cells.push((r, 4, format!("{y:04}-{m:02}-{d:02}")));
        cells.push((r, 5, format!("{}", 1 + rng.below(20))));
        cells.push((r, 6, format!("{}", 1000 + rng.below(199) * 1000)));
        cells.push((r, 7, format!("=E{r}*F{r}")));
        cells.push((r, 8, format!("=IF(G{r}>=100000,\"대\",\"소\")")));
    }
    let last = rows + 1;
    let all = CellRange { r0: 1, c0: 1, r1: last, c1: 8 };
    println!("시트: {rows}행 × 8열 (값 {}개, 수식 {}개)\n", rows * 6, rows * 2);
    let report = |label: &str, v: f64| println!("{} {v:>9.0} ms", pad(label, 40));

    let t = Instant::now();
    wb.set_inputs(0, &cells)?;
    report("입력 + 전체 계산", ms(t));
    drop(cells);

    let path = dir.join(format!("bench-{rows}.xlsx"));
    let t = Instant::now();
    wb.save_xlsx(&path)?;
    let save = ms(t);
    let size = std::fs::metadata(&path)?.len();
    report(&format!("xlsx 저장 ({:.1} MB)", size as f64 / 1e6), save);

    let t = Instant::now();
    let mut wb = Workbook::open_xlsx(&path)?;
    report("xlsx 열기", ms(t));
    let t = Instant::now();
    wb.recalc()?;
    report("열고 나서 전체 재계산", ms(t));

    let mut times = Vec::new();
    for _ in 0..30 {
        let r0 = 1 + rng.below(last.max(2) as u64 - 1) as i32;
        let t = Instant::now();
        std::hint::black_box(wb.viewport(0, r0, 1, r0 + 50, 20)?);
        times.push(ms(t));
    }
    println!("{} {:>9.2} ms (P95 {:.2})", pad("화면 한 장(50행×20열) 그리기", 40), median(times.clone()), p95(times));

    let t = Instant::now();
    wb.set_input(0, 2, 5, "7")?;
    report("첫 수정 (의존성 인덱스 생성 포함)", ms(t));
    let mut edits = Vec::new();
    for i in 0..20 {
        let r = 3 + (rng.below(rows as u64) as i32);
        let t = Instant::now();
        wb.set_input(0, r, 5, &format!("{}", 1 + i % 9))?;
        edits.push(ms(t));
    }
    println!("{} {:>9.2} ms (계산한 수식 {}개)", pad("셀 하나 수정 + 재계산 (중앙값)", 40), median(edits), wb.last_recalc.evaluated.map_or("전체".into(), |n| n.to_string()));
    let t = Instant::now();
    wb.set_input(0, 2, 6, "=SUM(G3:G1000)")?;
    report("수식 하나 입력", ms(t));

    let t = Instant::now();
    wb.sort_range(0, all, &[SortKey { col: 2, descending: false, color: None, list: None }, SortKey { col: 6, descending: true, color: None, list: None }], true)?;
    report("정렬 (지역 오름차순, 단가 내림차순)", ms(t));
    let t = Instant::now();
    wb.undo()?;
    report("정렬 실행 취소", ms(t));

    let t = Instant::now();
    wb.toggle_auto_filter(0, all)?;
    wb.set_filter_column(0, ColumnFilter { col: 2, values: Some(vec!["서울".into()]), conditions: vec![], and: true, color: None })?;
    report("자동 필터 (지역 = 서울)", ms(t));
    wb.toggle_auto_filter(0, all)?;

    let t = Instant::now();
    wb.insert_rows(0, 2, 1)?;
    report("맨 위에 행 삽입 (아래 수식 전부 이동)", ms(t));
    let t = Instant::now();
    wb.undo()?;
    report("행 삽입 실행 취소", ms(t));
    let t = Instant::now();
    wb.delete_rows(0, 2, 1)?;
    report("맨 위 행 삭제", ms(t));
    wb.undo()?;

    let t = Instant::now();
    wb.insert_columns(0, 1, 1)?;
    report("맨 앞에 열 삽입", ms(t));
    wb.undo()?;
    let t = Instant::now();
    wb.delete_columns(0, 1, 1)?;
    report("맨 앞 열 삭제", ms(t));
    wb.undo()?;

    let t = Instant::now();
    wb.set_style(0, CellRange { r0: 2, c0: 7, r1: last, c1: 7 }, "num_fmt", "#,##0")?;
    report("열 전체 서식 (#,##0)", ms(t));

    let n = rows.min(10_000);
    let t = Instant::now();
    let text = wb.copy(0, CellRange { r0: 2, c0: 1, r1: n + 1, c1: 8 }, false)?;
    wb.paste(0, 2, 10, &text)?;
    report(&format!("{n}행 × 8열 복사 + 붙여넣기"), ms(t));

    let t = Instant::now();
    std::hint::black_box(wb.find(0, "환불없음", (1, 1), false)?);
    report("찾기 (없는 값, 시트 전체)", ms(t));
    if std::env::var_os("CELLX_KEEP_BENCH_FILE").is_none() {
        std::fs::remove_file(&path).ok();
    }
    Ok(())
}

/// Fixed-size measurements for tracking performance over time: for each row
/// count, a generated CSV is imported, then the grid's first page is read
/// plain, sorted and filtered, the table is grouped, and it is exported.
#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct ScaleResult {
    pub rows: u64,
    pub csv_mb: f64,
    pub import_ms: f64,
    pub first_page_ms: f64,
    pub sort_ms: f64,
    pub filter_ms: f64,
    pub group_ms: f64,
    pub export_ms: f64,
    /// The same table written as an Excel workbook (split into sheets of
    /// 1,048,575 rows). Missing in reports made before it was measured.
    #[serde(default)]
    pub xlsx_ms: f64,
    /// The data model measurements. Missing in older reports.
    #[serde(default)]
    pub model: ModelResult,
    /// Saving, opening and running a project on this table. Missing in older reports.
    #[serde(default)]
    pub project: ProjectResult,
    /// The SQL editor and the pipeline SQL step. Missing in older reports.
    #[serde(default)]
    pub sql: SqlResult,
}

/// SQL editor work on the `orders` table (`docs/design/sql-editor.md` section 8).
#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct SqlResult {
    /// The read-only check (parse and JSON walk) of a 20-line statement.
    pub check_ms: f64,
    /// Preview, first 200 rows of one filter.
    pub preview_filter_ms: f64,
    /// Preview of a GROUP BY region.
    pub preview_group_ms: f64,
    /// Saving a join plus `row_number() OVER (PARTITION BY …)`, all rows.
    pub save_window_ms: f64,
    /// Saving `SELECT *`, all rows.
    pub save_copy_ms: f64,
    /// Planning a pipeline with one SQL step (its `LIMIT 0` column probe).
    pub step_probe_ms: f64,
    /// Running that pipeline into a data sheet.
    pub step_run_ms: f64,
}

/// A project with the `orders` data sheet and one report, measured end to end.
#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct ProjectResult {
    pub save_ms: f64,
    pub open_ms: f64,
    /// `cellx run`'s whole run (pipelines, outputs, saving), without opening.
    pub run_ms: f64,
    /// The part of the run spent saving the project again.
    pub run_save_ms: f64,
    pub project_mb: f64,
}

/// Data model work on a fact table of `rows` rows with two dimension tables of
/// [`DIMENSION_ROWS`] rows (`docs/design/data-model.md` section 8).
#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct ModelResult {
    /// Adding a relationship to a one side of [`DIMENSION_ROWS`] rows.
    pub relate_ms: f64,
    /// Adding a relationship to a one side of `rows` rows.
    pub relate_big_ms: f64,
    /// Two row fields from two dimension tables, a column field, two values.
    pub pivot_ms: f64,
    /// A measure with one `CALCULATE` filter on a related table.
    pub measure_ms: f64,
    /// `SUMIFS` with one condition on the fact table.
    pub sumifs_ms: f64,
    /// `SUMIFS` with one condition on a related table.
    pub related_sumifs_ms: f64,
}

const DIMENSION_ROWS: u64 = 100_000;

const PROJECT_METRICS: [(&str, fn(&ScaleResult) -> f64); 4] = [
    ("프로젝트 저장", |r| r.project.save_ms),
    ("프로젝트 열기", |r| r.project.open_ms),
    ("보고서 실행", |r| r.project.run_ms),
    ("실행 중 저장", |r| r.project.run_save_ms),
];

const SQL_METRICS: [(&str, fn(&ScaleResult) -> f64); 7] = [
    ("SQL 검사", |r| r.sql.check_ms),
    ("미리 보기 필터", |r| r.sql.preview_filter_ms),
    ("미리 보기 GROUP BY", |r| r.sql.preview_group_ms),
    ("조인+윈도 저장", |r| r.sql.save_window_ms),
    ("SELECT * 저장", |r| r.sql.save_copy_ms),
    ("SQL 단계 탐침", |r| r.sql.step_probe_ms),
    ("SQL 단계 실행", |r| r.sql.step_run_ms),
];

const MODEL_METRICS: [(&str, fn(&ScaleResult) -> f64); 6] = [
    ("관계 만들기(10만)", |r| r.model.relate_ms),
    ("관계 만들기(전체 행)", |r| r.model.relate_big_ms),
    ("모델 피벗", |r| r.model.pivot_ms),
    ("측정값", |r| r.model.measure_ms),
    ("SUMIFS", |r| r.model.sumifs_ms),
    ("관련 표 SUMIFS", |r| r.model.related_sumifs_ms),
];

fn elapsed_ms<T>(f: impl FnOnce() -> cellx_core::Result<T>) -> Result<(T, f64)> {
    let t = Instant::now();
    let value = f()?;
    Ok((value, t.elapsed().as_secs_f64() * 1000.0))
}

/// Saves the `orders` data sheet as a project with a report (two pipelines,
/// xlsx and CSV outputs), opens it again and runs the report, as `cellx run` does.
fn bench_project(wb: &mut Workbook, dir: &Path, rows: u64) -> Result<ProjectResult> {
    use cellx_core::project::{self, ProjectAssets, SavedPipeline};
    use cellx_core::report::ReportSpec;
    let pipelines: Vec<SavedPipeline> = serde_json::from_value(serde_json::json!([
        {"id": "clean", "name": "정상 주문", "pipeline": {"source_table": "orders", "steps": [
            {"type": "filter", "predicate": {"op": "compare", "column": "status", "operator": "equal", "value": {"type": "text", "value": "정상"}}},
            {"type": "select_columns", "columns": ["id", "order_date", "region", "category", "quantity", "amount"]}
        ]}},
        {"id": "summary", "name": "지역별 합계", "pipeline": {"source_table": "orders", "steps": [
            {"type": "group_by", "columns": ["region", "category"], "aggregates": [
                {"function": "count", "column": null, "as_name": "건수"},
                {"function": "sum", "column": "amount", "as_name": "합계"}
            ]}
        ]}}
    ]))?;
    let report: ReportSpec = serde_json::from_value(serde_json::json!({
        "id": "bench", "name": "벤치마크",
        "refresh": {"mode": "none"},
        "pipelines": [
            {"pipeline_id": "clean", "output_table": "orders_clean"},
            {"pipeline_id": "summary", "output_table": "orders_summary"}
        ],
        "outputs": [
            {"kind": "data_sheet", "table": "orders_clean", "path": "out/clean.csv", "format": "csv"},
            {"kind": "data_sheet", "table": "orders_summary", "path": "out/summary.xlsx", "format": "xlsx"},
            {"kind": "workbook", "path": "out/book.xlsx"}
        ],
    }))?;
    let proj_dir = dir.join(format!("project-{rows}"));
    let _ = std::fs::remove_dir_all(&proj_dir);
    std::fs::create_dir_all(&proj_dir)?;
    let path = proj_dir.join("bench.cellx");
    let assets = ProjectAssets { pipelines, reports: vec![report], ..Default::default() };
    let (_, save_ms) = elapsed_ms(|| project::save_project_assets(wb, &path, &assets))?;
    let project_mb = std::fs::metadata(&path)?.len() as f64 / 1e6;
    let (opened, open_ms) = elapsed_ms(|| project::open_project_assets(&path))?;
    drop(opened);
    let mut options = cellx_run::runner::RunOptions::new();
    options.data_dir = Some(proj_dir.join("appdata"));
    options.timeout = std::time::Duration::from_secs(3 * 3600);
    let t = Instant::now();
    let record = cellx_run::runner::run(&path, &options);
    let run_ms = ms(t);
    anyhow::ensure!(record.exit_code == 0, "보고서 실행이 실패했습니다: {:?} {:?}", record.error, record.problems);
    let run_save_ms = record.steps.iter().filter(|s| s.kind == "save").map(|s| s.ms as f64).sum();
    let _ = std::fs::remove_dir_all(&proj_dir);
    Ok(ProjectResult { save_ms, open_ms, run_ms, run_save_ms, project_mb })
}

/// A 20-line statement for the read-only check (design 8: 10 ms).
const SQL_CHECK: &str = "WITH recent AS (
    SELECT id, customer_id, region, category, amount, status, order_date
    FROM orders
    WHERE order_date >= DATE '2024-06-01'
),
ranked AS (
    SELECT r.*,
           row_number() OVER (PARTITION BY region ORDER BY amount DESC) AS rn,
           sum(amount) OVER (PARTITION BY region) AS region_total
    FROM recent r
    WHERE status = '정상' AND amount IS NOT NULL
)
SELECT k.region, k.category, c.region AS customer_region,
       count(*) AS orders, sum(k.amount) AS total,
       avg(k.amount) AS average, max(k.region_total) AS region_total
FROM ranked k
LEFT JOIN customers c ON c.cid = k.customer_id % 100000 + 1
WHERE k.rn <= 1000
GROUP BY ALL
ORDER BY total DESC";

/// The SQL editor and pipeline SQL step on the imported `orders` table, after
/// [`bench_model`] made `customers` (`docs/design/sql-editor.md` section 8).
fn bench_sql(wb: &mut Workbook) -> Result<SqlResult> {
    use cellx_core::transform::{TransformPipeline, TransformStep};
    anyhow::ensure!(SQL_CHECK.lines().count() == 20);
    let (analysis, check_ms) = elapsed_ms(|| wb.data().analyze_user_select(SQL_CHECK))?;
    anyhow::ensure!(analysis.tables.len() == 2, "SQL 검사가 읽는 시트를 찾지 못했습니다: {:?}", analysis.tables);
    let (preview, preview_filter_ms) = elapsed_ms(|| wb.preview_sql("SELECT * FROM orders WHERE region = '서울'", 200))?;
    anyhow::ensure!(preview.rows.len() == 200 && preview.truncated, "미리 보기 행 수가 이상합니다: {}", preview.rows.len());
    let (preview, preview_group_ms) =
        elapsed_ms(|| wb.preview_sql("SELECT region, count(*) AS n, sum(amount) AS total FROM orders GROUP BY region", 200))?;
    anyhow::ensure!(preview.rows.len() == REGIONS.len(), "GROUP BY 미리 보기 행 수가 이상합니다: {}", preview.rows.len());
    let window = "SELECT o.id, o.region, o.category, o.amount, c.region AS customer_region, \
                  row_number() OVER (PARTITION BY o.region ORDER BY o.amount DESC) AS rn \
                  FROM orders o LEFT JOIN customers c ON c.cid = o.customer_id % 100000 + 1";
    let (run, save_window_ms) = elapsed_ms(|| wb.run_sql_to_table(window, "sql_window", true))?;
    let rows = wb.data().table_info("orders")?.rows;
    anyhow::ensure!(run.rows == rows, "조인+윈도 결과 행 수가 다릅니다: {} / {rows}", run.rows);
    let (run, save_copy_ms) = elapsed_ms(|| wb.run_sql_to_table("SELECT * FROM orders", "sql_copy", true))?;
    anyhow::ensure!(run.rows == rows, "SELECT * 결과 행 수가 다릅니다: {} / {rows}", run.rows);
    wb.drop_table("sql_window")?;
    wb.drop_table("sql_copy")?;

    let pipeline = TransformPipeline {
        source_table: "orders".into(),
        steps: vec![TransformStep::Sql {
            sql: "SELECT id, region, amount, row_number() OVER (PARTITION BY region ORDER BY amount DESC) AS rn \
                  FROM input WHERE status = '정상'"
                .into(),
            tables: Vec::new(),
        }],
    };
    let (_, step_probe_ms) = elapsed_ms(|| wb.data().plan_transform(&pipeline))?;
    let (info, step_run_ms) = elapsed_ms(|| wb.data().execute_transform("sql_step", &pipeline))?;
    anyhow::ensure!(info.rows > 0, "SQL 단계 결과가 비었습니다");
    wb.drop_table("sql_step")?;
    Ok(SqlResult { check_ms, preview_filter_ms, preview_group_ms, save_window_ms, save_copy_ms, step_probe_ms, step_run_ms })
}

/// Builds a star schema from the imported `orders` table and measures the data
/// model on it.
fn bench_model(wb: &mut Workbook) -> Result<ModelResult> {
    use cellx_core::extras::{Aggregate, PivotDef, PivotSource, PivotValue};
    use cellx_core::Scalar;
    let list = |items: &[&str]| items.iter().map(|i| format!("'{i}'")).collect::<Vec<_>>().join(", ");
    let n = DIMENSION_ROWS;
    for (table, sql) in [
        (
            "customers",
            format!("SELECT i AS cid, ([{}])[(i % {}) + 1] AS region FROM range(1, {}) t(i)", list(REGIONS), REGIONS.len(), n + 1),
        ),
        (
            "products",
            format!("SELECT i AS pid, ([{}])[(i % {}) + 1] AS category FROM range(1, {}) t(i)", list(CATEGORIES), CATEGORIES.len(), n + 1),
        ),
        (
            "sales",
            format!(
                "SELECT id AS sid, CAST(customer_id % {n} + 1 AS BIGINT) AS cid, CAST((id * 7919) % {n} + 1 AS BIGINT) AS pid, \
                 region, status, quantity, amount FROM orders"
            ),
        ),
        ("refs", "SELECT id AS order_id FROM orders ORDER BY id LIMIT 1000".to_string()),
    ] {
        wb.data().create_table_from_sql(table, &sql)?;
    }
    let (_, relate_ms) = elapsed_ms(|| wb.add_relationship("sales", "cid", "customers", "cid"))?;
    wb.add_relationship("sales", "pid", "products", "pid")?;
    let (_, relate_big_ms) = elapsed_ms(|| wb.add_relationship("refs", "order_id", "orders", "id"))?;

    let sum = |field: &str| PivotValue { field: field.to_string(), agg: Aggregate::Sum, measure: None, show_as: None };
    let pivot = PivotDef {
        id: 0,
        source: PivotSource::Model,
        rows: vec!["customers[region]".into(), "products[category]".into()],
        columns: Some("sales[status]".into()),
        values: vec![sum("sales[amount]"), sum("sales[quantity]")],
        calculated: Vec::new(),
        sheet: 0,
        row: 1,
        col: 5,
        extent: (0, 0),
        filters: Vec::new(),
        date_groups: Vec::new(),
        periods: Vec::new(),
        sort: None,
        top: None,
        subtotals: Vec::new(),
        collapsed: Vec::new(),
        excel_items: None,
        lookup: None,
    };
    let (_, pivot_ms) = elapsed_ms(|| wb.save_pivot(pivot, true))?;
    let (value, measure_ms) = elapsed_ms(|| wb.measure_preview("CALCULATE(SUM(sales[amount]), customers[region] = \"서울\")"))?;
    anyhow::ensure!(matches!(value, Scalar::Number(v) if v > 0.0), "측정값 결과가 이상합니다: {}", value.display());

    let mut formula = |row: i32, input: &str| -> Result<f64> {
        let (_, ms) = elapsed_ms(|| wb.set_input(0, row, 1, input))?;
        let value = wb.value(0, row, 1)?;
        anyhow::ensure!(matches!(value, Scalar::Number(v) if v > 0.0), "{input}의 결과가 이상합니다: {}", value.display());
        Ok(ms)
    };
    let sumifs_ms = formula(1, r#"=SUMIFS(sales[amount], sales[region], "서울")"#)?;
    let related_sumifs_ms = formula(2, r#"=SUMIFS(sales[amount], customers[region], "서울")"#)?;
    Ok(ModelResult { relate_ms, relate_big_ms, pivot_ms, measure_ms, sumifs_ms, related_sumifs_ms })
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct ScaleReport {
    pub duckdb: String,
    pub results: Vec<ScaleResult>,
}

const SCALE_METRICS: [(&str, fn(&ScaleResult) -> f64); 7] = [
    ("가져오기", |r| r.import_ms),
    ("첫 화면", |r| r.first_page_ms),
    ("정렬 첫 화면", |r| r.sort_ms),
    ("필터 첫 화면", |r| r.filter_ms),
    ("그룹 집계", |r| r.group_ms),
    ("CSV 내보내기", |r| r.export_ms),
    ("xlsx 내보내기", |r| r.xlsx_ms),
];

pub fn bench_scale(sizes: &[u64], dir: &Path) -> Result<ScaleReport> {
    use cellx_core::data::{ColumnFilter, Sort};
    std::fs::create_dir_all(dir)?;
    let mut results = Vec::new();
    let mut duckdb = String::new();
    for &rows in sizes {
        let csv = dir.join(format!("scale-{rows}.csv"));
        generate(rows, &csv)?;
        let csv_mb = std::fs::metadata(&csv)?.len() as f64 / 1e6;
        let mut wb = Workbook::new()?;
        duckdb = wb.data().duckdb_version()?;
        let timed = |f: &mut dyn FnMut() -> Result<()>| -> Result<f64> {
            let t = Instant::now();
            f()?;
            Ok(t.elapsed().as_secs_f64() * 1000.0)
        };
        let import_ms = timed(&mut || wb.import_data(&csv, "orders").map(|_| ()).map_err(Into::into))?;
        let first_page_ms = timed(&mut || wb.data_page("orders", 0, 100, None, &[]).map(|_| ()).map_err(Into::into))?;
        let sort = Sort { column: "amount".into(), descending: true, list: None };
        let sort_ms = timed(&mut || wb.data_page("orders", 0, 100, Some(&sort), &[]).map(|_| ()).map_err(Into::into))?;
        let filter = vec![ColumnFilter { column: "region".into(), criterion: "서울".into() }];
        let filter_ms = timed(&mut || wb.data_page("orders", 0, 100, None, &filter).map(|_| ()).map_err(Into::into))?;
        let group_ms = timed(&mut || {
            wb.data()
                .rows("SELECT region, category, count(*), sum(amount) FROM orders GROUP BY ALL", &[], 1000)
                .map(|_| ())
                .map_err(Into::into)
        })?;
        let out = dir.join(format!("scale-{rows}-out.csv"));
        let export_ms = timed(&mut || wb.data().export("orders", &out).map_err(Into::into))?;
        let xlsx = dir.join(format!("scale-{rows}-out.xlsx"));
        let xlsx_ms = timed(&mut || wb.data().export_view("orders", &xlsx, None, None, &[]).map_err(Into::into))?;
        let _ = std::fs::remove_file(&csv);
        let _ = std::fs::remove_file(&out);
        let _ = std::fs::remove_file(&xlsx);
        let project = bench_project(&mut wb, dir, rows)?;
        let model = bench_model(&mut wb)?;
        let sql = bench_sql(&mut wb)?;
        let r = ScaleResult { rows, csv_mb, import_ms, first_page_ms, sort_ms, filter_ms, group_ms, export_ms, xlsx_ms, model, project, sql };
        println!(
            "{rows:>11} 행 ({csv_mb:.0} MB): 가져오기 {:.0} ms · 첫 화면 {:.1} · 정렬 {:.1} · 필터 {:.1} · 집계 {:.1} · 내보내기 {:.0} ms · xlsx {:.0} ms",
            r.import_ms, r.first_page_ms, r.sort_ms, r.filter_ms, r.group_ms, r.export_ms, r.xlsx_ms
        );
        println!(
            "{:>11}    데이터 모델: {}",
            "",
            MODEL_METRICS.iter().map(|(name, get)| format!("{name} {:.1}", get(&r))).collect::<Vec<_>>().join(" · ")
        );
        println!(
            "{:>11}    프로젝트({:.0} MB): {}",
            "",
            r.project.project_mb,
            PROJECT_METRICS.iter().map(|(name, get)| format!("{name} {:.0}", get(&r))).collect::<Vec<_>>().join(" · ")
        );
        println!(
            "{:>11}    SQL: {}",
            "",
            SQL_METRICS.iter().map(|(name, get)| format!("{name} {:.1}", get(&r))).collect::<Vec<_>>().join(" · ")
        );
        results.push(r);
    }
    Ok(ScaleReport { duckdb, results })
}

/// Only the data model measurements, for row counts whose CSV would not fit the
/// disk or time limit of a CI runner: `orders` is generated inside a DuckDB file
/// in `dir`. Returns a Markdown table.
pub fn bench_model_only(sizes: &[u64], dir: &Path) -> Result<String> {
    std::fs::create_dir_all(dir)?;
    let mut md = String::new();
    for &rows in sizes {
        let db = dir.join(format!("model-{rows}.duckdb"));
        let remove = || {
            let _ = std::fs::remove_file(&db);
            let _ = std::fs::remove_file(db.with_extension("duckdb.wal"));
        };
        remove();
        let mut wb = Workbook::new()?;
        if md.is_empty() {
            md = format!("### 데이터 모델 벤치마크 (DuckDB {})\n\n| 행 수 | 생성 (ms) |", wb.data().duckdb_version()?);
            for (name, _) in MODEL_METRICS {
                md.push_str(&format!(" {name} (ms) |"));
            }
            md.push_str("\n|---:|---:|");
            md.push_str(&"---:|".repeat(MODEL_METRICS.len()));
            md.push('\n');
        }
        wb.persist_data_to(&db)?;
        let (_, generate_ms) = elapsed_ms(|| wb.data().create_table_from_sql("orders", &orders_sql(rows)))?;
        wb.data().checkpoint()?;
        let model = bench_model(&mut wb)?;
        let r = ScaleResult { rows, model, ..Default::default() };
        md.push_str(&format!("| {rows} | {generate_ms:.0} |"));
        for (_, get) in MODEL_METRICS {
            md.push_str(&format!(" {:.1} |", get(&r)));
        }
        md.push('\n');
        println!("{}", md.lines().last().unwrap_or_default());
        drop(wb);
        remove();
    }
    Ok(md)
}

/// A Markdown table of the report, with a ⚠ where a value is more than
/// `tolerance` times its baseline (runners vary, so this warns rather than fails).
pub fn scale_markdown(report: &ScaleReport, baseline: Option<&ScaleReport>, tolerance: f64) -> (String, usize) {
    let mut md = format!("### 대용량 처리 벤치마크 (DuckDB {})\n", report.duckdb);
    let mut slower = 0;
    let groups: [&[(&str, fn(&ScaleResult) -> f64)]; 4] = [&SCALE_METRICS, &PROJECT_METRICS, &MODEL_METRICS, &SQL_METRICS];
    for metrics in groups {
        md.push_str("\n| 행 수 | CSV |");
        for (name, _) in metrics {
            md.push_str(&format!(" {name} (ms) |"));
        }
        md.push_str("\n|---:|---:|");
        md.push_str(&"---:|".repeat(metrics.len()));
        md.push('\n');
        for r in &report.results {
            let base = baseline.and_then(|b| b.results.iter().find(|x| x.rows == r.rows));
            md.push_str(&format!("| {} | {:.0} MB |", r.rows, r.csv_mb));
            for (_, get) in metrics {
                let v = get(r);
                match base.map(get) {
                    // Sub-10 ms values are noise on shared runners.
                    Some(b) if b >= 10.0 && v > b * tolerance => {
                        slower += 1;
                        md.push_str(&format!(" ⚠ {v:.0} (기준 {b:.0}) |"));
                    }
                    _ => md.push_str(&format!(" {v:.1} |")),
                }
            }
            md.push('\n');
        }
    }
    if baseline.is_some() {
        md.push_str(&format!("\n기준보다 {tolerance:.1}배 넘게 느린 항목: {slower}개\n"));
    }
    (md, slower)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_only_run_generates_orders_and_cleans_up() {
        let dir = std::env::temp_dir().join(format!("cellx-bench-model-{}", std::process::id()));
        let md = bench_model_only(&[5000], &dir).unwrap();
        assert!(md.contains("모델 피벗 (ms)") && md.contains("| 5000 |"), "{md}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The whole scale run on a small table, including the SQL editor
    /// measurements, and a baseline without them for some sizes still compares.
    #[test]
    fn scale_run_measures_sql_and_reads_old_baseline() {
        let dir = std::env::temp_dir().join(format!("cellx-bench-test-{}", std::process::id()));
        let report = bench_scale(&[5000], &dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let sql = &report.results[0].sql;
        assert!(sql.save_window_ms > 0.0 && sql.save_copy_ms > 0.0 && sql.step_run_ms > 0.0);
        let baseline: ScaleReport =
            serde_json::from_str(include_str!("../../../docs/bench-baseline.json")).unwrap();
        let (md, _) = scale_markdown(&report, Some(&baseline), 2.0);
        assert!(md.contains("SQL 단계 실행 (ms)"), "{md}");
    }
}

/// Times `cellx compare` on a large sheet (통합 문서 비교 5단계): two
/// versions of a `rows` × 8 sheet (6 value columns, 2 formula columns) with
/// rows inserted and deleted through the sheet, values edited, formulas
/// overwritten and cells reformatted, then open, compare, report workbook
/// and colored copy.
pub fn bench_compare(rows: i32, dir: &Path) -> Result<()> {
    use cellx_core::compare::CompareOptions;
    use cellx_core::workbook::CellRange;
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut wb = Workbook::new()?;
    let header = ["주문번호", "지역", "카테고리", "주문일", "수량", "단가", "금액", "구분"];
    let mut cells = Vec::with_capacity(rows as usize * 8 + 8);
    for (i, h) in header.iter().enumerate() {
        cells.push((1, i as i32 + 1, h.to_string()));
    }
    for r in 2..=rows + 1 {
        let (y, m, d) = civil(19723 + rng.below(900) as i64);
        cells.push((r, 1, format!("{}", 100000 + r)));
        cells.push((r, 2, REGIONS[rng.below(REGIONS.len() as u64) as usize].to_string()));
        cells.push((r, 3, CATEGORIES[rng.below(CATEGORIES.len() as u64) as usize].to_string()));
        cells.push((r, 4, format!("{y:04}-{m:02}-{d:02}")));
        cells.push((r, 5, format!("{}", 1 + rng.below(20))));
        cells.push((r, 6, format!("{}", 1000 + rng.below(199) * 1000)));
        cells.push((r, 7, format!("=E{r}*F{r}")));
        cells.push((r, 8, format!("=IF(G{r}>=100000,\"대\",\"소\")")));
    }
    wb.set_inputs(0, &cells)?;
    drop(cells);
    let old_path = dir.join(format!("bench-compare-old-{rows}.xlsx"));
    let new_path = dir.join(format!("bench-compare-new-{rows}.xlsx"));
    wb.save_xlsx(&old_path)?;

    // The new version: 10 rows inserted and 10 deleted spread over the
    // sheet, 100 quantities edited, 20 totals typed over, 20 cells bold.
    let (ins, del, edits, typed, bold) = (10, 10, 100, 20, 20);
    for k in 0..ins {
        let r = 2 + (k + 1) * rows / (ins + 1);
        wb.insert_rows(0, r, 1)?;
        let row: Vec<(i32, i32, String)> = vec![
            (r, 1, format!("{}", 900000 + k)),
            (r, 2, "서울".into()),
            (r, 3, "도서".into()),
            (r, 4, "2026-01-01".into()),
            (r, 5, "3".into()),
            (r, 6, "5000".into()),
            (r, 7, format!("=E{r}*F{r}")),
            (r, 8, format!("=IF(G{r}>=100000,\"대\",\"소\")")),
        ];
        wb.set_inputs(0, &row)?;
    }
    let last = rows + 1 + ins;
    for k in 0..del {
        wb.delete_rows(0, 3 + (2 * k + 1) * (last - 4) / (2 * del + 1), 1)?;
    }
    let last = last - del;
    let mut cells = Vec::new();
    for i in 0..edits {
        cells.push((2 + rng.below(last as u64 - 1) as i32, 5, format!("{}", 21 + i % 9)));
    }
    for _ in 0..typed {
        cells.push((2 + rng.below(last as u64 - 1) as i32, 7, "12345".to_string()));
    }
    wb.set_inputs(0, &cells)?;
    for _ in 0..bold {
        let r = 2 + rng.below(last as u64 - 1) as i32;
        wb.set_style(0, CellRange { r0: r, c0: 2, r1: r, c1: 2 }, "font.b", "true")?;
    }
    wb.save_xlsx(&new_path)?;
    drop(wb);
    println!("시트: {rows}행 × 8열, 새 문서는 행 삽입 {ins}·삭제 {del}, 수량 수정 {edits}, 금액 덮어쓰기 {typed}, 굵게 {bold}\n");
    let report = |label: &str, v: f64| println!("{} {v:>9.0} ms", pad(label, 40));

    let t = Instant::now();
    let a = Workbook::open_xlsx(&old_path)?;
    let mut b = Workbook::open_xlsx(&new_path)?;
    report("두 파일 열기", ms(t));
    let mut cmp = None;
    for (label, opts) in [
        ("비교 (맞춤·서식·규칙, 기본)", CompareOptions::default()),
        ("비교 (서식 제외)", CompareOptions { formats: false, ..Default::default() }),
        ("비교 (맞춤 없이 위치로)", CompareOptions { align_rows: false, align_cols: false, ..Default::default() }),
    ] {
        let t = Instant::now();
        let r = a.compare_with(&b, &opts)?;
        let c = &r.counts;
        report(label, ms(t));
        println!(
            "  셀 차이 {} (값 {} 수식 {} 수식→상수 {} 서식 {} 추가 {} 삭제 {}), 행 +{} -{}, 맞춤 {}",
            c.total_cells(), c.values, c.formulas, c.formula_to_constant, c.formats, c.added, c.removed,
            c.inserted_rows, c.deleted_rows, r.sheets.iter().all(|s| s.aligned)
        );
        cmp.get_or_insert(r);
    }
    let r = cmp.expect("기본 비교");
    let t = Instant::now();
    let (rep, stats) = cellx_core::compare_export::report_workbook(&r, "old.xlsx", "new.xlsx")?;
    let build = ms(t);
    let rep_path = dir.join(format!("bench-compare-report-{rows}.xlsx"));
    let t = Instant::now();
    rep.save_xlsx(&rep_path)?;
    report(&format!("차이 보고서 만들기 (목록 {}줄)", stats.rows), build);
    report("차이 보고서 저장", ms(t));
    drop(a);
    let t = Instant::now();
    let m = b.mark_differences(&r, true)?;
    report(&format!("색칠한 사본 만들기 (셀 {}개)", m.cells), ms(t));
    let marked_path = dir.join(format!("bench-compare-marked-{rows}.xlsx"));
    let t = Instant::now();
    b.save_xlsx(&marked_path)?;
    report("색칠한 사본 저장", ms(t));
    if std::env::var_os("CELLX_KEEP_BENCH_FILE").is_none() {
        for p in [&old_path, &new_path, &rep_path, &marked_path] {
            std::fs::remove_file(p).ok();
        }
    }
    Ok(())
}
