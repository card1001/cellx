//! Times what a user waits for, one scenario per process, for comparing two
//! commits (`.github/workflows/bench.yml`, `scripts/perf/compare.py`):
//!
//!   perf <start|values|styles|cf|data> <fixture folder> <work folder>
//!
//! `open` and `save` do only that, several times, for a profiler.
//!
//! Prints `name<TAB>value` lines: milliseconds, or MB for `메모리`/`크기`.
//! The same file is built against older commits, so it only uses functions
//! that have been there for long, and makes arguments whose structs have
//! gained fields from JSON.
use std::fmt::Write as _;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::Instant;

use cellx_core::workbook::CellRange;
use cellx_core::{project, Result, Workbook};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

struct Report(&'static str);

impl Report {
    fn put(&self, name: &str, value: f64) {
        println!("{}: {name}\t{value:.4}", self.0);
    }

    fn time<T>(&self, name: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
        let t = Instant::now();
        let out = black_box(f()?);
        self.put(name, ms(t));
        Ok(out)
    }

    /// The median of `n` runs.
    fn median(&self, name: &str, n: i32, mut f: impl FnMut(i32) -> Result<()>) -> Result<()> {
        let mut times = Vec::new();
        for i in 0..n {
            let t = Instant::now();
            f(i)?;
            times.push(ms(t));
        }
        times.sort_by(f64::total_cmp);
        self.put(name, times[times.len() / 2]);
        Ok(())
    }

    /// The most memory the process has used so far.
    fn memory(&self, name: &str) {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let kb = status.lines().find_map(|l| l.strip_prefix("VmHWM:")?.trim().strip_suffix(" kB")?.trim().parse::<f64>().ok());
        if let Some(kb) = kb {
            self.put(name, kb / 1024.0);
        }
    }

    fn size(&self, name: &str, path: &Path) -> Result<()> {
        self.put(name, std::fs::metadata(path)?.len() as f64 / 1e6);
        Ok(())
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn of<T: DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).expect("argument of this shape")
}

/// What the screen reads again after an edit.
fn refresh(wb: &mut Workbook, row: i32) -> Result<()> {
    black_box(wb.viewport(0, row, 1, row + 63, 16)?);
    black_box((wb.layout(0)?, wb.memos(0)?, wb.outline(0), wb.tables_on(0), wb.protection(0), wb.page_setup(0)));
    black_box((wb.charts(0), wb.sparklines(0), wb.slicers(0), wb.auto_filter(0), wb.tables()?, wb.sheet_tabs()));
    black_box(wb.detail(0, row, 1)?);
    Ok(())
}

fn files(r: &Report, wb: &mut Workbook, work: &Path) -> Result<()> {
    let xlsx = work.join("out.xlsx");
    r.time("xlsx 저장", || wb.save_xlsx(&xlsx))?;
    r.size("xlsx 크기", &xlsx)?;
    let cellx = work.join("out.cellx");
    r.time(".cellx 저장", || project::save_project(wb, &cellx))?;
    r.size(".cellx 크기", &cellx)?;
    r.time(".cellx 열기", || project::open_project(&cellx))?;
    Ok(())
}

fn start(r: &Report) -> Result<()> {
    let mut wb = r.time("새 통합 문서", Workbook::new)?;
    r.time("함수 이름 목록", || Ok(Workbook::function_names()))?;
    r.time("첫 화면 읽기", || refresh(&mut wb, 1))?;
    r.time("첫 입력", || wb.set_input(0, 1, 1, "=SUM(B1:B10)"))?;
    r.memory("메모리");
    Ok(())
}

fn values(r: &Report, fixtures: &Path, work: &Path) -> Result<()> {
    let mut wb = r.time("xlsx 열기", || Workbook::open_xlsx(&fixtures.join("values.xlsx")))?;
    r.memory("연 뒤 메모리");
    r.time("전체 재계산", || wb.recalc())?;
    r.median("화면 읽기 (64×16)", 21, |i| wb.viewport(0, 1 + i * 4000, 1, 64 + i * 4000, 16).map(drop))?;
    r.median("레이아웃 읽기", 5, |_| wb.layout(0).map(drop))?;
    r.time("첫 수정", || wb.set_input(0, 2, 5, "7"))?;
    r.median("셀 수정 + 재계산", 21, |i| wb.set_input(0, 3 + i * 3000, 5, &format!("{}", i + 1)).map(drop))?;
    r.median("수정 뒤 화면 새로 고침", 5, |i| refresh(&mut wb, 1 + i * 4000))?;
    r.time("합계 수식 입력", || wb.set_input(0, 1, 12, "=SUM(I2:I100001)"))?;
    r.median("합계가 읽는 셀 수정", 7, |i| wb.set_input(0, 50 + i, 5, "3").map(drop))?;
    r.time("선택 영역 합계 (10만 행)", || wb.selection_stats(0, CellRange { r0: 2, c0: 9, r1: 100_001, c1: 9 }))?;
    let all = CellRange { r0: 1, c0: 1, r1: 100_001, c1: 10 };
    let keys: Vec<_> = of(json!([{ "col": 2, "descending": false }, { "col": 6, "descending": true }]));
    r.time("정렬 (2개 열)", || wb.sort_range(0, all, &keys, true))?;
    r.time("정렬 실행 취소", || wb.undo())?;
    wb.toggle_auto_filter(0, all)?;
    let filter = of(json!({ "col": 2, "values": ["서울"], "conditions": [], "and": true }));
    r.time("자동 필터", || wb.set_filter_column(0, filter))?;
    wb.toggle_auto_filter(0, all)?;
    r.time("행 삽입", || wb.insert_rows(0, 2, 1))?;
    r.time("행 삽입 실행 취소", || wb.undo())?;
    r.time("열 삽입", || wb.insert_columns(0, 1, 1))?;
    wb.undo()?;
    r.time("열 서식 (10만 셀)", || wb.set_style(0, CellRange { r0: 2, c0: 5, r1: 100_001, c1: 5 }, "font.b", "true"))?;
    let block = CellRange { r0: 2, c0: 1, r1: 10_001, c1: 8 };
    let text = r.time("복사 (8만 셀)", || wb.copy(0, block, false))?;
    r.time("붙여넣기 (8만 셀)", || wb.paste(0, 2, 20, &text))?;
    wb.undo()?;
    let pivot = of(json!({
        "id": 0, "source": { "kind": "Range", "range": "Sheet1!A1:J100001" }, "rows": ["지역", "고객"], "columns": "구분",
        "values": [{ "field": "금액", "agg": "Sum" }], "sheet": 0, "row": 1, "col": 1
    }));
    r.time("시트 피벗 만들기", || wb.save_pivot(pivot, true))?;
    r.time("시트 피벗 새로 고침", || wb.refresh_pivots())?;
    wb.undo()?;
    wb.undo()?;
    files(r, &mut wb, work)?;
    r.memory("메모리");
    Ok(())
}

fn styled(r: &Report, file: &Path, work: &Path) -> Result<()> {
    let mut wb = r.time("xlsx 열기", || Workbook::open_xlsx(file))?;
    r.memory("연 뒤 메모리");
    r.median("화면 읽기 (64×16)", 21, |i| wb.viewport(0, 1 + i * 200, 1, 64 + i * 200, 16).map(drop))?;
    r.time("첫 수정", || wb.set_input(0, 2, 5, "7"))?;
    r.median("셀 수정 + 재계산", 21, |i| wb.set_input(0, 3 + i * 200, 5, &format!("{}", i + 1)).map(drop))?;
    r.median("수정 뒤 화면 새로 고침", 5, |i| refresh(&mut wb, 1 + i * 200))?;
    r.time("서식 바꾸기 (1만 셀)", || wb.set_style(0, CellRange { r0: 1, c0: 1, r1: 1000, c1: 10 }, "font.b", "true"))?;
    r.time("행 삽입", || wb.insert_rows(0, 2, 1))?;
    wb.undo()?;
    files(r, &mut wb, work)?;
    r.memory("메모리");
    Ok(())
}

fn data(r: &Report, work: &Path) -> Result<()> {
    let mut wb = Workbook::new()?;
    let make = "SELECT i AS id, (i * 7919) % 50000 AS customer, DATE '2024-01-01' + CAST((i * 31) % 900 AS INTEGER) AS order_date, \
        (['서울','부산','대구','인천','광주','대전','울산','세종'])[(i * 13) % 8 + 1] AS region, \
        (['가전','의류','식품','도서','완구'])[(i * 17) % 5 + 1] AS category, (i * 11) % 20 + 1 AS quantity, ((i * 101) % 200) * 1000 AS amount \
        FROM range(1, 2000001) t(i)";
    r.time("표 만들기 (200만 행)", || wb.data().create_table_from_sql("orders", make))?;
    let csv = work.join("orders.csv");
    let mut lines = String::from("id,customer,region,quantity,amount\n");
    for i in 1..=1_000_000u64 {
        let region = ["서울", "부산", "대구", "인천"][(i * 13 % 4) as usize];
        let _ = writeln!(lines, "{i},{},{region},{},{}", i * 7919 % 50_000, i * 11 % 20 + 1, i * 101 % 200 * 1000);
    }
    std::fs::write(&csv, lines)?;
    r.time("CSV 가져오기 (100만 행)", || wb.import_data(&csv, "imported"))?;
    wb.drop_table("imported")?;
    let page = |wb: &mut Workbook, at: u64, sort: Option<&str>, filter: Option<(&str, &str)>| {
        let sort = sort.map(|c| of(json!({ "column": c, "descending": true })));
        let filters: Vec<_> = filter.map(|(c, v)| of(json!({ "column": c, "criterion": v }))).into_iter().collect();
        wb.data_page("orders", at, 256, sort.as_ref(), &filters).map(drop)
    };
    r.median("스크롤 한 쪽", 21, |i| page(&mut wb, i as u64 * 90_000, None, None))?;
    r.time("정렬 첫 쪽", || page(&mut wb, 0, Some("amount"), None))?;
    r.time("정렬 뒤 첫 깊은 쪽", || page(&mut wb, 1_000_000, Some("amount"), None))?;
    r.median("정렬 뒤 스크롤 한 쪽", 21, |i| page(&mut wb, 1_000_000 + i as u64 * 20_000, Some("amount"), None))?;
    r.time("필터 첫 쪽", || page(&mut wb, 0, None, Some(("region", "서울"))))?;
    r.time("필터 뒤 깊은 쪽", || page(&mut wb, 100_000, None, Some(("region", "서울"))))?;
    r.time("SUMIFS 수식", || wb.set_input(0, 1, 1, "=SUMIFS(orders[amount],orders[region],\"서울\",orders[quantity],\">5\")"))?;
    r.time("COUNTIFS 수식", || wb.set_input(0, 2, 1, "=COUNTIFS(orders[category],\"가전\")"))?;
    r.median("일반 셀 수정", 21, |i| wb.set_input(0, 10 + i, 1, "5").map(drop))?;
    let pivot = of(json!({
        "id": 0, "source": { "kind": "Table", "name": "orders" }, "rows": ["customer", "region"], "columns": "category",
        "values": [{ "field": "amount", "agg": "Sum" }, { "field": "quantity", "agg": "Average" }], "sheet": 0, "row": 1, "col": 1,
        "filters": [], "top": 5000
    }));
    r.time("피벗 만들기", || wb.save_pivot(pivot, true))?;
    r.median("피벗 새로 고침", 3, |_| wb.refresh_pivots().map(drop))?;
    let cellx = work.join("data.cellx");
    r.time(".cellx 저장", || project::save_project(&mut wb, &cellx))?;
    r.time(".cellx 다시 저장", || project::save_project(&mut wb, &cellx))?;
    r.size(".cellx 크기", &cellx)?;
    r.time(".cellx 열기", || project::open_project(&cellx))?;
    r.memory("메모리");
    Ok(())
}

/// Opens (or opens once and saves) each file several times.
fn repeat(fixtures: &Path, work: &Path, save: bool) -> Result<()> {
    for file in ["values.xlsx", "styles.xlsx", "cf.xlsx"] {
        let mut wb = Workbook::open_xlsx(&fixtures.join(file))?;
        for _ in 0..5 {
            if save {
                wb.save_xlsx(&work.join("out.xlsx"))?;
            } else {
                wb = black_box(Workbook::open_xlsx(&fixtures.join(file))?);
            }
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [scenario, fixtures, work] = &args[..] else {
        eprintln!("perf <start|values|styles|cf|data> <fixture folder> <work folder>");
        std::process::exit(2);
    };
    let (fixtures, work) = (PathBuf::from(fixtures), PathBuf::from(work));
    std::fs::create_dir_all(&work)?;
    match scenario.as_str() {
        "start" => start(&Report("시작")),
        "values" => values(&Report("값 100만 셀"), &fixtures, &work),
        "styles" => styled(&Report("서식 4,000가지"), &fixtures.join("styles.xlsx"), &work),
        "cf" => styled(&Report("조건부 서식 400개"), &fixtures.join("cf.xlsx"), &work),
        "data" => data(&Report("데이터 시트 200만 행"), &work),
        "open" => repeat(&fixtures, &work, false),
        "save" => repeat(&fixtures, &work, true),
        other => panic!("unknown scenario {other}"),
    }
}
