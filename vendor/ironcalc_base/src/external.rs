//! CellX: values of other workbooks, as the file saved them.
//!
//! A formula can read another workbook, `[1]Sheet1!A1` (`[1]` is the first
//! `<externalReference>` of the file) or `'[Book2.xlsx]Sheet1'!A1`. CellX does
//! not open that workbook: like Excel when the link is not updated, it uses
//! the values the file kept from the last time Excel read it
//! (`externalLink`'s `sheetDataSet`). The application reads them and hands
//! them to the model (`Model::external_books`).
//!
//! A cell the cache does not have is empty: Excel leaves empty cells out of
//! it (Apache POI's bug67784.xlsx: `=[1]Sheet1!A1` on a sheet with no cached
//! cells is 0). A sheet without values (`refreshError`, no `sheetData`), a
//! sheet or a book the links do not have, is #REF!.

use std::collections::HashMap;

use crate::expressions::parser::ArrayNode;
use crate::expressions::token::Error;

/// A value kept in the cache.
#[derive(Clone, Debug, PartialEq)]
pub enum ExternalValue {
    Number(f64),
    String(String),
    Boolean(bool),
    Error(Error),
}

/// One sheet of another workbook. `cells` is `None` when the file has no
/// values for it (`refreshError`, or no `sheetData`).
#[derive(Clone, Debug, Default)]
pub struct ExternalSheet {
    pub name: String,
    pub cells: Option<HashMap<(i32, i32), ExternalValue>>,
}

/// Another workbook a formula reads, in `<externalReferences>` order.
#[derive(Clone, Debug, Default)]
pub struct ExternalBook {
    /// The link's target as saved (`Book2.xlsx`, `file:///C:\x\Book2.xlsx`).
    pub target: String,
    pub sheets: Vec<ExternalSheet>,
}

/// Splits `[1]Sheet1` or `[Book2.xlsx]Sheet1` into the book and the sheet.
pub(crate) fn split_external_sheet(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix('[')?;
    let (book, sheet) = rest.split_once(']')?;
    if book.is_empty() || sheet.is_empty() || sheet.contains(':') {
        return None;
    }
    Some((book, sheet))
}

/// The file name at the end of a link target, `C:\x\Book2.xlsx` → `Book2.xlsx`.
fn file_name(target: &str) -> &str {
    target.rsplit(['/', '\\']).next().unwrap_or(target)
}

fn find_book<'b>(books: &'b [ExternalBook], book: &str) -> Option<&'b ExternalBook> {
    if book.bytes().all(|b| b.is_ascii_digit()) {
        let n: usize = book.parse().ok()?;
        return books.get(n.checked_sub(1)?);
    }
    let wanted = file_name(book).to_lowercase();
    books.iter().find(|b| file_name(&b.target).to_lowercase() == wanted)
}

/// The cached values of sheet `name` (`[1]Sheet1`), if the file has them.
pub(crate) fn external_cells<'b>(books: &'b [ExternalBook], name: &str) -> Option<&'b HashMap<(i32, i32), ExternalValue>> {
    let (book, sheet) = split_external_sheet(name)?;
    let book = find_book(books, book)?;
    let sheet = book.sheets.iter().find(|s| s.name.to_lowercase() == sheet.to_lowercase())?;
    sheet.cells.as_ref()
}

impl ExternalValue {
    pub(crate) fn to_array_node(&self) -> ArrayNode {
        match self {
            ExternalValue::Number(n) => ArrayNode::Number(*n),
            ExternalValue::String(s) => ArrayNode::String(s.clone()),
            ExternalValue::Boolean(b) => ArrayNode::Boolean(*b),
            ExternalValue::Error(e) => ArrayNode::Error(e.clone()),
        }
    }
}

/// The error a cache cell keeps as text (`#DIV/0!`), `None` for another text.
pub fn error_from_text(text: &str) -> Option<Error> {
    use Error::*;
    [NULL, REF, NAME, VALUE, DIV, NA, NUM, ERROR, NIMPL, SPILL, CALC, CIRC]
        .into_iter()
        .find(|e| e.to_string() == text)
}
