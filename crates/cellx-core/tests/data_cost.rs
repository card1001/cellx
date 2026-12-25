//! What data sheets cost: time and peak memory of each step, for a plain and
//! a protected workbook. Only public calls, so that it also runs on older code.
//!
//! `CARGO_PROFILE_TEST_OPT_LEVEL=2 CARGO_PROFILE_DEV_OPT_LEVEL=2 cargo test
//! -p cellx-core --test data_cost -- --ignored --nocapture` with `CELLX_COST`
//! = `steps` or `big`, `CELLX_ROWS`, and `CELLX_PROTECTED=1`.

use std::io::Write;
use std::path::Path;
use std::time::Instant;

use cellx_core::{crypt::Password, data::DataStore, project, Workbook};

/// The most memory used since the last call, in MB (Linux).
fn peak() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kb = status.lines().find_map(|l| l.strip_prefix("VmHWM:")?.split_whitespace().next()?.parse::<u64>().ok());
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    kb.unwrap_or(0) / 1024
}

/// Processor seconds used by all threads so far (Linux): steadier than the
/// clock when other programs run.
fn cpu() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let fields: Vec<&str> = stat.rsplit(')').next().unwrap_or_default().split_whitespace().collect();
    let ticks = |i: usize| fields.get(i).and_then(|t| t.parse::<f64>().ok()).unwrap_or(0.0);
    (ticks(11) + ticks(12)) / 100.0
}

/// Prints each step: seconds, processor seconds, peak MB.
struct Steps(Instant, f64);

impl Steps {
    fn new() -> Steps {
        Steps(Instant::now(), cpu())
    }

    fn done(&mut self, what: &str) {
        println!("{what}\t{:.2}\t{:.2}\t{}", self.0.elapsed().as_secs_f64(), cpu() - self.1, peak());
        *self = Steps::new();
    }
}

fn write_csv(path: &Path, rows: u64, city: &[u8]) {
    if path.exists() {
        return;
    }
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    out.write_all(b"id,city,name,k,amount\n").unwrap();
    for i in 0..rows {
        write!(out, "{i},").unwrap();
        out.write_all(city).unwrap();
        writeln!(out, ",name-{:016x},{},{}.5", i.wrapping_mul(0x9E37_79B9_7F4A_7C15), i * 7919 % 100_003, i % 9973).unwrap();
    }
}

#[test]
#[ignore = "a measurement"]
fn measure() {
    let what = std::env::var("CELLX_COST").unwrap_or_else(|_| "steps".into());
    let rows: u64 = std::env::var("CELLX_ROWS").ok().and_then(|v| v.parse().ok()).unwrap_or(5_000_000);
    let protected = std::env::var("CELLX_PROTECTED").is_ok();
    let password = protected.then_some("암호");
    // Kept between runs.
    let inputs = std::env::temp_dir().join("cellx-cost-inputs");
    std::fs::create_dir_all(&inputs).unwrap();
    let (utf8, cp949) = (inputs.join(format!("utf8-{rows}.csv")), inputs.join(format!("cp949-{rows}.csv")));
    if what == "steps" {
        write_csv(&utf8, rows, "서울".as_bytes());
        write_csv(&cp949, rows, &[0xBC, 0xAD, 0xBF, 0xEF]);
    }
    let dir = std::env::temp_dir().join(format!("cellx-cost-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("m.cellx");
    peak();

    let mut steps = Steps::new();
    for _ in 0..50 {
        DataStore::open_in_memory().unwrap();
    }
    steps.done("open 50 empty stores");

    let mut wb = Workbook::new().unwrap();
    if protected {
        wb.set_password(Some(Password::new("암호"))).unwrap();
    }
    steps = Steps::new();
    if what == "steps" {
        wb.import_data_with_locale(&utf8, "t", "ko-KR").unwrap();
        steps.done("import UTF-8 CSV");
        wb.import_data_with_locale(&cp949, "u", "ko-KR").unwrap();
        steps.done("import CP949 CSV");
        wb.data().drop_table("u").unwrap();
    } else {
        // Text that hardly compresses, about 130 bytes a row.
        let text = (0..4).map(|n| format!("md5((i * 4 + {n})::VARCHAR)")).collect::<Vec<_>>().join(" || ");
        wb.data().create_table_from_sql("t", &format!("SELECT i AS id, {text} AS name, i % 100003 AS k, i * 1.5 AS amount FROM range({rows}) r(i)")).unwrap();
        steps.done("create");
    }
    project::save_project(&mut wb, &path).unwrap();
    steps.done("first save");
    project::save_project(&mut wb, &path).unwrap();
    steps.done("save unchanged");
    wb.data().create_table_from_sql("extra", "SELECT 1 AS a").unwrap();
    project::save_project(&mut wb, &path).unwrap();
    steps.done("save after a change");
    drop(wb);
    steps.done("close");
    println!("file size (MB)\t{}\t\t", std::fs::metadata(&path).unwrap().len() >> 20);
    let (mut wb, _) = project::open_project_with_password(&path, password).unwrap();
    steps.done("open");
    if what == "steps" {
        wb.data().create_table_from_sql("a", "SELECT k, sum(amount) AS s, max(name) AS m FROM t GROUP BY k").unwrap();
        steps.done("aggregate, from disk");
        wb.data().create_table_from_sql("b", "SELECT k, sum(amount) AS s, max(name) AS m FROM t GROUP BY k").unwrap();
        steps.done("aggregate, in memory");
        wb.data().create_table_from_sql("c", "SELECT id, name FROM t ORDER BY name").unwrap();
        steps.done("sort");
    }
    drop(wb);
    std::fs::remove_dir_all(&dir).unwrap();
}
