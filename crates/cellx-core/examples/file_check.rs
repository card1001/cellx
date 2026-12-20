//! Disk checks for scripts/excel-roundtrip.ps1 and scripts/project-memory.sh.
use cellx_core::{project, Scalar, Workbook};
use std::error::Error;
use std::path::Path;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args().collect();
    if args.len() != 4 {
        return Err("expected roundtrip INPUT OUTPUT or create|open PROJECT ROWS".into());
    }
    let path = Path::new(&args[2]);
    if args[1] == "roundtrip" {
        let output = Path::new(&args[3]);
        if output.exists() {
            return Err("output already exists".into());
        }
        let mut book = Workbook::open_xlsx(path)?;
        assert!(!book.recalc()?.not_converged);
        assert_eq!(book.value(0, 4, 2)?, Scalar::Number(350.0));
        book.set_input(0, 2, 2, "150")?;
        assert_eq!(book.value(0, 4, 2)?, Scalar::Number(400.0));
        book.save_xlsx(output)?;
        return Ok(());
    }

    let rows = args[3].parse::<u64>()?;
    assert!((1..=100_000_000).contains(&rows));
    let mut book = match args[1].as_str() {
        "create" if !path.exists() => {
            let mut book = Workbook::new()?;
            book.persist_data_to(&project::new_work_dir()?.join("orders.duckdb"))?;
            book.data().create_table_from_sql(
                "orders",
                &format!("SELECT i AS id, i % 1000 AS amount, hash(i) AS ref_id FROM range({rows}) t(i)"),
            )?;
            book.set_input(0, 1, 1, "=SUM(orders[amount])")?;
            project::save_project(&mut book, path)?;
            book
        }
        "open" => project::open_project(path)?,
        _ => return Err("invalid action or project already exists".into()),
    };
    assert!(!book.recalc()?.not_converged);
    assert_eq!(book.tables()?[0].rows, rows);
    assert_eq!(book.bridge_formula_count(), 1);
    let tail = rows % 1000;
    let sum = rows / 1000 * 499_500 + tail * tail.saturating_sub(1) / 2;
    assert_eq!(book.value(0, 1, 1)?, Scalar::Number(sum as f64));
    println!("{} rows={rows} sum={sum} bytes={}", args[1], path.metadata()?.len());
    Ok(())
}
