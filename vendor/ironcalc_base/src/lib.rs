//! # IronCalcBase engine API
//!
//! This is the documentation for the base engine API.
//!
//! # Basic usage
//!
//! Add the dependency in Cargo.toml:
//!
//! ```toml
//! [dependencies]
//! ironcalc_base = { git = "https://github.com/ironcalc/IronCalc" }
//! ```
//!
//! <small> until version 1.0.0 you should use the git dependencies as stated </small>
//!
//! In this example we use the excel function `CONCAT` to concatenate strings in cells `A1` and `B1`:
//!
//! ```rust
#![doc = include_str!("../examples/hello_world.rs")]
//! ```
//!
//! In this example, we demonstrate our ability to handle formulas and errors:
//!
//! ```rust
#![doc = include_str!("../examples/formulas_and_errors.rs")]
//! ```

#![warn(clippy::print_stdout)]

pub mod builtin_styles;
pub mod calc_result;
pub mod cell;
pub mod cf_types;
pub mod colors;
pub mod expressions;
pub mod external;
pub mod formatter;
pub mod language;
pub mod locale;
pub mod new_empty;
pub mod number_format;
pub mod sheet_data;
pub mod stats;
pub mod themes;
pub mod types;
pub mod worksheet;

pub use crate::constants::{column_width_to_px, px_to_column_width, COLUMN_WIDTH_FACTOR};
pub use crate::constants::ROW_HEIGHT_FACTOR;

mod actions;
pub mod arg_count;
pub mod audit;
pub mod ets;
pub mod grouping;
mod structured;
mod parallel;
pub mod preview;
mod arithmetic;
mod cast;
mod cell_shift;
mod conditional_formatting;
mod dependencies;
mod constants;
mod cut_paste;
mod evaluation;
mod functions;
mod implicit_intersection;
pub mod links;
mod merged_cells;
mod rich_text;
mod row_insert;
mod model;
mod style_parts;
mod styles;
mod tz;
mod units;
mod user_model;
mod utils;
mod workbook;

#[cfg(test)]
mod test;

#[cfg(any(test, feature = "mock_time"))]
pub mod mock_time;

pub use cell_shift::CellShift;
pub use locale::get_supported_locales;
pub use merged_cells::MergeStructure;
pub use model::get_milliseconds_since_epoch;
pub use model::FmtSettings;
pub use model::Model;
pub use external::{error_from_text as external_error_from_text, ExternalBook, ExternalName, ExternalSheet, ExternalValue};
pub use functions::pivot::{PivotDateGroup, PivotGroupBy, PivotLayout, PivotLine, PivotRange, PivotTableLookup};
pub use user_model::BorderArea;
pub use user_model::{Clipboard, ClipboardCell, ClipboardData};
pub use user_model::UserModel;
pub use utils::get_all_timezones;

/// Names of every function the engine implements, as Excel spells them (CellX patch:
/// used for formula autocomplete).
pub fn supported_function_names() -> Vec<String> {
    let mut names: Vec<String> = functions::Function::into_iter()
        .map(|f| {
            let s = f.to_xlsx_string();
            s.trim_start_matches("_xlfn.").trim_start_matches("_xlws.").to_string()
        })
        .collect();
    names.sort();
    names.dedup();
    names
}
