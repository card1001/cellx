//! CellX core.
//!
//! * [`workbook::Workbook`] — the spreadsheet: IronCalc for cells and formulas,
//!   DuckDB for large data sheets.
//! * [`bridge`] — turns `SUMIFS(sales[amount], …)` and friends into SQL.
//! * [`data::DataStore`] — the DuckDB side: imports, paging, safe user SQL.
//! * [`transform`] — typed, validated data-transformation recipes and SQL plans.
//! * [`model`] — relationships between data sheets (the data model) and their joins.
//! * [`measure`] — measures (a DAX subset) evaluated over the data model.
//! * [`project`] — the `.cellx` project file.

pub mod bridge;
pub mod calcfield;
pub mod cell_format;
pub mod cell_move;
pub mod cell_styles;
pub mod color_filter;
pub mod criteria;
pub mod dashboard;
pub mod data;
pub mod consolidate;
pub mod datatools;
pub mod compare;
pub mod compare_export;
pub mod crypt;
mod duck_secure;
pub mod sealed;
pub mod custom_lists;
pub mod entry_assist;
pub mod error;
pub mod error_check;
pub mod errorbars;
pub mod extras;
pub mod fill_series;
pub mod funcargs;
pub mod stockfunnel;
pub mod treemap;
pub mod find_all;
pub mod folder;
pub mod forecast;
pub mod format_paint;
pub mod formula_audit;
pub mod go_to_special;
pub mod inspect;
pub mod job;
mod keep;
pub mod measure;
pub mod model;
pub mod multi_range;
pub mod objects;
pub mod outline;
pub mod paste;
pub mod ai;
pub mod analysis;
pub mod audit;
pub mod book;
pub mod bubblebox;
pub mod chartkeep;
pub mod chartkinds;
pub mod checkbox;
pub mod page_view;
pub mod linked_picture;
pub mod pictures;
pub mod pivot_drill;
pub mod pivot_subtotals;
pub mod pivotchart;
mod print_objects;
pub mod pivotxml;
pub mod powerquery;
pub mod quality;
pub mod ooxml;
pub mod project;
pub mod refs;
pub mod report;
pub mod rich_text;
pub mod sheet_csv;
mod sheet_kinds;
pub mod sheet_group;
pub mod sheet_pick;
pub mod sheetopts;
pub mod shapes;
pub mod sheets;
pub mod slicers;
pub mod sort_state;
pub mod spell;
pub mod timeline;
pub mod solver;
pub mod solver_math;
pub mod sql_guard;
pub mod strict;
pub mod sparklines;
pub mod threads;
pub mod transform;
pub mod value;
pub mod tempdir;
pub mod watch;
pub mod whatif;
pub mod workbook;
mod xmltree;

pub use error::{CellxError, Result};
pub use value::Scalar;
pub use workbook::Workbook;
#[cfg(test)]
mod inspect_tests;
#[cfg(test)]
mod keep_tests;
