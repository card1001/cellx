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
    /// The book's defined names, for `[1]!Name` and `[1]Sheet1!Name`.
    pub names: Vec<ExternalName>,
}

/// A defined name of another workbook (`externalBook`'s `definedName`).
#[derive(Clone, Debug, Default)]
pub struct ExternalName {
    pub name: String,
    /// The sheet the name is scoped to, an index into `ExternalBook::sheets`
    /// (`sheetId`); `None` for a workbook name.
    pub sheet: Option<usize>,
    /// What the name stands for, as saved (`='Defines'!$B$2`).
    pub refers_to: String,
}

/// The area of a cache a name of another workbook stands for: the sheet as a
/// formula names it (`[1]Defines`) and its rows and columns.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ExternalArea {
    pub sheet: String,
    pub row1: i32,
    pub column1: i32,
    pub row2: i32,
    pub column2: i32,
}

/// Where `[1]!Name` or `[1]Sheet1!Name` points. `None` when the book, the
/// name, or a reference it stands for is not there (Excel: #REF!).
pub(crate) fn external_name_area(books: &[ExternalBook], name: &str) -> Option<ExternalArea> {
    let rest = name.strip_prefix('[')?;
    let (book_name, rest) = rest.split_once(']')?;
    let (sheet, local) = rest.rsplit_once('!')?;
    let book = find_book(books, book_name)?;
    let local = local.to_lowercase();
    let same = |n: &&ExternalName| n.name.to_lowercase() == local;
    let found = if sheet.is_empty() {
        book.names.iter().filter(same).find(|n| n.sheet.is_none())
    } else {
        let sheet = sheet.to_lowercase();
        let index = book.sheets.iter().position(|s| s.name.to_lowercase() == sheet)?;
        book.names
            .iter()
            .filter(same)
            .find(|n| n.sheet == Some(index))
            .or_else(|| book.names.iter().filter(same).find(|n| n.sheet.is_none()))
    }?;
    // `='Defines'!$B$2` or `=Defines!$A$1:$B$3`.
    let text = found.refers_to.trim().trim_start_matches('=');
    let (sheet, area) = text.rsplit_once('!')?;
    let sheet = match sheet.strip_prefix('\'').and_then(|q| q.strip_suffix('\'')) {
        Some(q) => q.replace("''", "'"),
        None => sheet.to_string(),
    };
    let cell = |r: &str| -> Option<(i32, i32)> {
        let p = crate::expressions::utils::parse_reference_a1(&r.replace('$', "").to_uppercase())?;
        Some((p.row, p.column))
    };
    let (first, last) = area.split_once(':').unwrap_or((area, area));
    let ((r1, c1), (r2, c2)) = (cell(first)?, cell(last)?);
    Some(ExternalArea {
        sheet: format!("[{book_name}]{sheet}"),
        row1: r1.min(r2),
        column1: c1.min(c2),
        row2: r1.max(r2),
        column2: c1.max(c2),
    })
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
