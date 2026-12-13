//! Excel Power Query import: reading the queries an xlsx keeps in
//! `customXml` (the DataMashup package), parsing their M code and turning
//! their steps into CellX data-cleaning steps. Design: `docs/design/power-query.md`.

pub mod apply;
pub mod convert;
pub mod database;
pub mod m;
pub mod mashup;
pub mod preserve;

pub use apply::{query_dependencies, query_order, source_sheet_name, AppliedQuery, ApplyOptions};
pub use convert::{
    convert_query, data_sheet_name, ConvertContext, ConvertedQuery, ConvertedStep, PendingPivot, QuerySource,
    UnconvertedStep, NEEDS_COLUMNS, NEEDS_DATA,
};
pub use database::{database_draft, DatabaseDraft};
pub use preserve::{read_power_query_parts, PowerQueryParts};
pub use mashup::{read_data_mashup, read_mashup_from_xlsx, Mashup, QuerySettings, SavedMashup};
