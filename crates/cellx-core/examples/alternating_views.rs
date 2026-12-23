//! CELLX_MEMORY_LIMIT=4GB cargo run -p cellx-core --example alternating_views -- 100000000
use cellx_core::{data::{DataStore, Sort}, project::new_work_dir, Scalar};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let n: u64 = std::env::args().nth(1).unwrap_or_else(|| "1000000".into()).parse()?;
    assert!((50_000..=100_000_000).contains(&n));
    let dir = new_work_dir()?;
    let mut db = DataStore::open(&dir.join("bench.duckdb"))?;
    for (name, delta) in [("alpha", 0), ("beta", 1)] {
        db.create_table_from_sql(name, &format!("SELECT i + {delta} AS id FROM range({n}) r(i)"))?;
    }
    let sort = Sort { column: "id".into(), descending: true, list: None };
    let offset = n / 2;
    for (step, name) in ["alpha", "beta", "alpha", "beta", "alpha", "beta"].iter().enumerate() {
        let start = Instant::now();
        let page = db.page(name, offset, 256, Some(&sort), &[])?;
        let elapsed = start.elapsed();
        assert_eq!(page.rows.len(), 256);
        for (i, row) in page.rows.iter().enumerate() {
            let expected = n - offset - 1 - i as u64 + (step % 2) as u64;
            assert_eq!(row[0], Scalar::Number(expected as f64));
        }
        println!("{name} {elapsed:?} hits/misses={:?}", db.order_cache_stats());
    }
    assert_eq!(db.order_cache_stats(), (4, 2));
    drop(db);
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
