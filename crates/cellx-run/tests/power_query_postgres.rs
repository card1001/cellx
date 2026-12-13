//! A Power Query database source imported through a real PostgreSQL server:
//! M code → connection draft → connector fetch → the query's steps. Runs when
//! CELLX_TEST_POSTGRES is set (with CELLX_TEST_POSTGRES_PASSWORD), as in the
//! connection tests of `cellx-connect`.

use std::collections::HashMap;

use cellx_core::powerquery::m::parse_section;
use cellx_core::powerquery::{
    convert_query, database_draft, source_sheet_name, ApplyOptions, ConvertContext, Mashup,
};
use cellx_core::Workbook;

#[tokio::test]
async fn a_database_query_is_fetched_and_its_steps_run() {
    let Ok(address) = std::env::var("CELLX_TEST_POSTGRES") else { return };
    let password = std::env::var("CELLX_TEST_POSTGRES_PASSWORD").ok();
    let source = cellx_connect::postgres::parse(&address).unwrap();
    // A catalog table every server has, so nothing needs to be written first.
    let m = format!(
        r#"section Section1; shared Types = let Source = PostgreSQL.Database("{}:{}", "{}"), t = Source{{[Schema="pg_catalog",Item="pg_type"]}}[Data], Kept = Table.SelectRows(t, each [typname] = "int4"), Cut = Table.SelectColumns(Kept, {{"typname"}}) in Cut;"#,
        source.host, source.port, source.database
    );
    let mashup = Mashup {
        part: String::new(),
        section: "Section1".into(),
        queries: parse_section(&m).unwrap(),
        settings: HashMap::new(),
    };
    let draft = database_draft(&convert_query(&mashup.queries[0], &ConvertContext::default()).source)
        .unwrap()
        .unwrap();

    let csv = std::env::temp_dir().join(format!("cellx-pq-pg-{}.csv", std::process::id()));
    cellx_connect::postgres::query_to_csv(
        &source,
        password.as_deref(),
        &draft.query,
        &csv,
        cellx_connect::Limits::default(),
        &cellx_connect::Cancel::default(),
    )
    .await
    .unwrap();
    let mut wb = Workbook::new().unwrap();
    let table = source_sheet_name("Types");
    wb.import_data_with_locale(&csv, &table, "en-US").unwrap();
    let _ = std::fs::remove_file(&csv);

    let options = ApplyOptions {
        database_sources: HashMap::from([("Types".to_string(), Ok(table))]),
        ..Default::default()
    };
    let results = wb.apply_power_queries(&mashup, &["Types".into()], &options).unwrap();
    assert!(results[0].is_complete(), "{results:?}");
    assert_eq!(results[0].rows, Some(1));
}
