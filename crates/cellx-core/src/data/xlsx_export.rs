//! Writing a data sheet to an Excel workbook (xlsx).
//!
//! The rows go straight from DuckDB's streaming result into the compressed
//! sheet XML, one Arrow batch at a time, so memory stays flat however many
//! rows there are. Text is written inline (`t="inlineStr"`) instead of in a
//! shared-string table, which would have to hold every distinct string until
//! the end. A sheet holds at most 1,048,575 data rows under its header row;
//! the rest continue on the next sheet (`이름 (2)`, `이름 (3)`, …).

use std::fs::File;
use std::io::{BufWriter, Seek, Write};
use std::path::Path;

use duckdb::arrow::array::{Array, AsArray};
use duckdb::arrow::datatypes::DataType;
use duckdb::params_from_iter;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::{quote_ident, ColumnFilter, ColumnKind, DataStore, Sort};
use crate::error::{CellxError, Result};
use crate::job::JobPhase;
use crate::sealed::Sealed;

/// Rows of one Excel worksheet (1,048,576) less the header row.
pub const XLSX_DATA_ROWS_PER_SHEET: u64 = 1_048_575;
/// The longest text an Excel cell holds.
const MAX_CELL_CHARS: usize = 32_767;
/// Excel sheet names are at most 31 characters.
const MAX_SHEET_NAME: usize = 31;

/// How one data-sheet column is written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Out {
    Number,
    Bool,
    Text,
    /// An Excel date serial, or text for a date Excel cannot show
    /// (before 1900 or after 9999).
    Date,
    DateTime,
}

/// Cell style numbers a data sheet is written with: general, date, date and
/// time, bold header. A workbook of its own uses [`STYLES`]; one appended to
/// another workbook uses the styles added to that workbook's `styles.xml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SheetStyles {
    pub general: u32,
    pub date: u32,
    pub date_time: u32,
    pub header: u32,
}

/// The style numbers of [`STYLES`].
const OWN_STYLES: SheetStyles = SheetStyles { general: 0, date: 1, date_time: 2, header: 3 };

impl DataStore {
    /// Writes `table` as it is shown in the grid — only the rows its filters
    /// keep, in its sort order — to an xlsx workbook.
    pub(super) fn export_xlsx_file(
        &mut self,
        table: &str,
        path: &Path,
        sort: Option<&Sort>,
        filters: &[ColumnFilter],
        rows_per_sheet: u64,
    ) -> Result<()> {
        let file = File::create(path)?;
        let mut zip = ZipWriter::new(BufWriter::with_capacity(1 << 20, file));
        let mut taken = Vec::new();
        let sheet_names = self.stream_xlsx_sheets(&mut zip, table, sort, filters, rows_per_sheet, 1, OWN_STYLES, &mut taken)?;

        self.monitor.set_phase(JobPhase::Finishing);
        let parts: [(&str, String); 5] = [
            ("[Content_Types].xml", content_types(sheet_names.len())),
            ("_rels/.rels", ROOT_RELS.to_string()),
            ("xl/workbook.xml", workbook_xml(&sheet_names)),
            ("xl/_rels/workbook.xml.rels", workbook_rels(sheet_names.len())),
            ("xl/styles.xml", STYLES.to_string()),
        ];
        for (name, body) in parts {
            zip.start_file(name, part_options()).map_err(zip_error)?;
            zip.write_all(body.as_bytes())?;
        }
        let mut inner = zip.finish().map_err(zip_error)?;
        inner.flush()?;
        Ok(())
    }

    /// Writes `table` (filtered and sorted as given) as worksheet parts
    /// `xl/worksheets/sheet{first_file}.xml`, `sheet{first_file + 1}.xml`, …
    /// of `zip`, at most `rows_per_sheet` rows under the header of each.
    /// Returns the sheets' names: the table's name, then `이름 (2)`, …,
    /// skipping any name in `taken` (compared ignoring case); the names
    /// used are added to `taken`. The rows are streamed, so memory does not
    /// grow with their number.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn stream_xlsx_sheets<W: Write + Seek>(
        &mut self,
        zip: &mut ZipWriter<W>,
        table: &str,
        sort: Option<&Sort>,
        filters: &[ColumnFilter],
        rows_per_sheet: u64,
        first_file: usize,
        styles: SheetStyles,
        taken: &mut Vec<String>,
    ) -> Result<Vec<String>> {
        let rows_per_sheet = rows_per_sheet.max(1);
        let info = self.table_info(table)?;
        let (where_clause, order, params) = self.view_clauses(table, sort, filters)?;
        let t = quote_ident(table);
        self.monitor.set_phase(JobPhase::Querying);
        let total = if where_clause.is_empty() {
            info.rows
        } else {
            self.monitor.check()?;
            self.conn.query_row(
                &format!("SELECT count(*) FROM {t} {where_clause}"),
                params_from_iter(params.iter()),
                |r| r.get::<_, i64>(0),
            )? as u64
        };

        let mut outs = Vec::new();
        let mut select = Vec::new();
        for c in &info.columns {
            let q = quote_ident(&c.name);
            match c.kind {
                ColumnKind::Number => {
                    outs.push(Out::Number);
                    select.push(format!("TRY_CAST({q} AS DOUBLE)"));
                }
                ColumnKind::Bool => {
                    outs.push(Out::Bool);
                    select.push(q);
                }
                ColumnKind::Text => {
                    outs.push(Out::Text);
                    select.push(format!("CAST({q} AS VARCHAR)"));
                }
                ColumnKind::Date | ColumnKind::Timestamp => {
                    let date = c.kind == ColumnKind::Date;
                    let x = if date { format!("CAST({q} AS DATE)") } else { format!("CAST({q} AS TIMESTAMP)") };
                    let shown = format!("(CASE WHEN isfinite({x}) THEN year({x}) BETWEEN 1900 AND 9999 ELSE false END)");
                    let serial = if date {
                        format!("CAST(date_diff('day', DATE '1899-12-30', {x}) AS DOUBLE)")
                    } else {
                        format!("epoch_us({x}) / 86400000000.0 + 25569")
                    };
                    outs.push(if date { Out::Date } else { Out::DateTime });
                    select.push(format!("CASE WHEN {shown} THEN {serial} END"));
                    select.push(format!("CASE WHEN {x} IS NOT NULL AND NOT {shown} THEN CAST({q} AS VARCHAR) END"));
                }
                ColumnKind::Other => {
                    outs.push(Out::Text);
                    select.push(format!("CAST({q} AS VARCHAR)"));
                }
            }
        }
        let names: Vec<String> = info.columns.iter().map(|c| c.name.clone()).collect();
        let letters: Vec<String> = (0..names.len()).map(column_letters).collect();
        // A sheet's XML passes 4 GB only with very wide rows; Zip64 is used
        // only then because older readers reject it needlessly.
        let large = |rows: u64| rows.saturating_mul(names.len().max(1) as u64).saturating_mul(48) > 3_500_000_000;
        let head = sheet_head(&names, &outs, styles.header);
        let date_style = styles.date.to_string();
        let date_time_style = styles.date_time.to_string();
        let general_style = (styles.general != 0).then(|| styles.general.to_string());

        let base = sheet_base_name(table);
        let mut next = 1;
        let mut new_name = |taken: &mut Vec<String>| -> String {
            loop {
                let candidate = sheet_name(&base, next);
                next += 1;
                if !taken.iter().any(|t| t.to_lowercase() == candidate.to_lowercase()) {
                    taken.push(candidate.clone());
                    return candidate;
                }
            }
        };
        let mut sheet_names = Vec::new();
        let mut written: u64 = 0;
        let mut in_sheet: u64 = 0;
        let mut row_text = String::new();
        let open_sheet = |zip: &mut ZipWriter<W>, file: usize, remaining: u64| -> Result<()> {
            let rows = remaining.min(rows_per_sheet);
            zip.start_file(format!("xl/worksheets/sheet{file}.xml"), part_options().large_file(large(rows)))
                .map_err(zip_error)?;
            zip.write_all(head.as_bytes())?;
            Ok(())
        };
        sheet_names.push(new_name(taken));
        open_sheet(zip, first_file, total)?;

        self.monitor.check()?;
        let sql = format!("SELECT {} FROM {t} {where_clause} {order}", select.join(", "));
        let mut stmt = self.conn.prepare(&sql)?;
        let stream = stmt.stream_arrow(params_from_iter(params.iter()))?;
        for batch in stream {
            let batch = batch?;
            self.monitor.check()?;
            let columns = batch.columns();
            for r in 0..batch.num_rows() {
                if in_sheet == rows_per_sheet {
                    zip.write_all(SHEET_TAIL.as_bytes())?;
                    sheet_names.push(new_name(taken));
                    open_sheet(zip, first_file + sheet_names.len() - 1, total.saturating_sub(written))?;
                    in_sheet = 0;
                }
                in_sheet += 1;
                written += 1;
                let row = in_sheet + 1;
                row_text.clear();
                row_text.push_str("<row r=\"");
                row_text.push_str(&row.to_string());
                row_text.push_str("\">");
                let mut k = 0;
                for (i, out) in outs.iter().enumerate() {
                    let cell = format!("{}{row}", letters[i]);
                    match out {
                        Out::Number => {
                            if let Some(n) = f64_at(columns[k].as_ref(), r) {
                                number_cell(&mut row_text, &cell, n, general_style.as_deref());
                            }
                            k += 1;
                        }
                        Out::Bool => {
                            let a = columns[k].as_ref();
                            if a.is_valid(r) {
                                if let Some(b) = a.as_boolean_opt() {
                                    row_text.push_str(&format!("<c r=\"{cell}\" t=\"b\"><v>{}</v></c>", u8::from(b.value(r))));
                                }
                            }
                            k += 1;
                        }
                        Out::Text => {
                            if let Some(s) = str_at(columns[k].as_ref(), r) {
                                text_cell(&mut row_text, &cell, s);
                            }
                            k += 1;
                        }
                        Out::Date | Out::DateTime => {
                            if let Some(mut n) = f64_at(columns[k].as_ref(), r) {
                                // Excel counts a 29 February 1900 that never
                                // was, so its serials before March 1900 are one less.
                                if n < 61.0 {
                                    n -= 1.0;
                                }
                                let style = if *out == Out::Date { &date_style } else { &date_time_style };
                                number_cell(&mut row_text, &cell, n, Some(style));
                            } else if let Some(s) = str_at(columns[k + 1].as_ref(), r) {
                                text_cell(&mut row_text, &cell, s);
                            }
                            k += 2;
                        }
                    }
                }
                row_text.push_str("</row>");
                zip.write_all(row_text.as_bytes())?;
            }
            self.monitor.set_rows(written, total);
        }
        drop(stmt);
        zip.write_all(SHEET_TAIL.as_bytes())?;
        Ok(sheet_names)
    }
}

impl DataStore {
    /// Writes the xlsx `book` to `path` with each data sheet of `tables`
    /// added as tabs after its sheets — every row, in row order, as values.
    /// A data sheet with more rows than a worksheet holds continues on
    /// `이름 (2)`, `이름 (3)`, …; a name a sheet of `book` already has is
    /// skipped. The parts of `book` are copied as they are, except the
    /// sheet list, its relationships, the content types and the styles
    /// (which gain a date, a date-and-time and a bold header style). The
    /// rows are streamed, so memory grows with `book`, not with the rows.
    pub fn write_xlsx_with_data_sheets(&mut self, book: &[u8], tables: &[String], path: &Path) -> Result<()> {
        self.write_xlsx_with_data_sheets_split(book, tables, path, XLSX_DATA_ROWS_PER_SHEET)
    }

    pub(crate) fn write_xlsx_with_data_sheets_split(
        &mut self,
        book: &[u8],
        tables: &[String],
        path: &Path,
        rows_per_sheet: u64,
    ) -> Result<()> {
        let monitor = self.monitor.clone();
        monitor.begin();
        let result = File::create(path)
            .map_err(CellxError::from)
            .and_then(|file| {
                let mut out = self.append_data_sheets(book, tables, BufWriter::with_capacity(1 << 20, file), rows_per_sheet)?;
                Ok(out.flush()?)
            });
        let result = monitor.map_err(result);
        monitor.end();
        result
    }

    /// The same into an encrypted file, for a protected workbook.
    pub(crate) fn write_sealed_xlsx_with_data_sheets(&mut self, book: &[u8], tables: &[String], out: Sealed<File>) -> Result<Sealed<File>> {
        let monitor = self.monitor.clone();
        monitor.begin();
        let result = monitor.map_err(self.append_data_sheets(book, tables, out, XLSX_DATA_ROWS_PER_SHEET));
        monitor.end();
        result
    }

    fn append_data_sheets<W: Write + Seek>(&mut self, book: &[u8], tables: &[String], out: W, rows_per_sheet: u64) -> Result<W> {
        let mut src = zip::ZipArchive::new(std::io::Cursor::new(book)).map_err(zip_error)?;
        let mut part = |name: &str| -> Result<String> {
            let mut text = String::new();
            std::io::Read::read_to_string(&mut src.by_name(name).map_err(zip_error)?, &mut text)?;
            Ok(text)
        };
        let workbook = part(WORKBOOK)?;
        let rels = part(WORKBOOK_RELS)?;
        let types = part(CONTENT_TYPES)?;
        let (styles, sheet_styles) = add_data_styles(&part(STYLES_PART)?)?;
        let sheets = sheet_tags(&workbook);
        let mut taken: Vec<String> = sheets.iter().map(|(name, _)| name.clone()).collect();
        let mut sheet_id = sheets.iter().map(|(_, id)| *id).max().unwrap_or(0);
        let mut file_no = src
            .file_names()
            .filter_map(|n| n.ok()?.strip_prefix("xl/worksheets/sheet")?.strip_suffix(".xml")?.parse::<usize>().ok())
            .max()
            .unwrap_or(0);

        let mut zip = ZipWriter::new(out);
        let replaced = [WORKBOOK, WORKBOOK_RELS, CONTENT_TYPES, STYLES_PART];
        for i in 0..src.len() {
            let entry = src.by_index_raw(i).map_err(zip_error)?;
            let name = entry.name().map_err(zip_error)?.to_string();
            if replaced.contains(&name.as_str()) {
                continue;
            }
            zip.raw_copy_file(entry).map_err(zip_error)?;
        }

        let (mut sheet_list, mut rel_list, mut type_list) = (String::new(), String::new(), String::new());
        for table in tables {
            let names = self.stream_xlsx_sheets(&mut zip, table, None, &[], rows_per_sheet, file_no + 1, sheet_styles, &mut taken)?;
            for name in names {
                file_no += 1;
                sheet_id += 1;
                sheet_list.push_str(&format!(
                    "<sheet name=\"{}\" sheetId=\"{sheet_id}\" r:id=\"rIdCellxData{file_no}\"/>",
                    xml_attr(&name)
                ));
                rel_list.push_str(&format!(
                    "<Relationship Id=\"rIdCellxData{file_no}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{file_no}.xml\"/>"
                ));
                type_list.push_str(&format!(
                    "<Override PartName=\"/xl/worksheets/sheet{file_no}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
                ));
            }
        }

        self.monitor.set_phase(JobPhase::Finishing);
        let parts = [
            (WORKBOOK, insert_before(&workbook, "</sheets>", &sheet_list)?),
            (WORKBOOK_RELS, insert_before(&rels, "</Relationships>", &rel_list)?),
            (CONTENT_TYPES, insert_before(&types, "</Types>", &type_list)?),
            (STYLES_PART, styles),
        ];
        for (name, body) in parts {
            zip.start_file(name, part_options()).map_err(zip_error)?;
            zip.write_all(body.as_bytes())?;
        }
        zip.finish().map_err(zip_error)
    }
}

const WORKBOOK: &str = "xl/workbook.xml";
const WORKBOOK_RELS: &str = "xl/_rels/workbook.xml.rels";
const CONTENT_TYPES: &str = "[Content_Types].xml";
const STYLES_PART: &str = "xl/styles.xml";

fn broken(part: &str) -> CellxError {
    CellxError::Xlsx(format!("통합 문서의 {part}를 해석하지 못했습니다"))
}

/// `text` with `insert` put just before the last `end`.
fn insert_before(text: &str, end: &str, insert: &str) -> Result<String> {
    let at = text.rfind(end).ok_or_else(|| broken(end))?;
    Ok(format!("{}{insert}{}", &text[..at], &text[at..]))
}

/// The value of attribute `name` in the tag `tag` (`<x a="1" …>`), unescaped.
fn attr_value(tag: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = tag[from..].find(name) {
        let at = from + i;
        let before = tag[..at].chars().last();
        let rest = &tag[at + name.len()..];
        if before.is_some_and(char::is_whitespace) {
            if let Some(rest) = rest.trim_start().strip_prefix('=') {
                let rest = rest.trim_start();
                let quote = rest.chars().next()?;
                let body = &rest[1..];
                let end = body.find(quote)?;
                return Some(
                    body[..end]
                        .replace("&lt;", "<")
                        .replace("&gt;", ">")
                        .replace("&quot;", "\"")
                        .replace("&apos;", "'")
                        .replace("&amp;", "&"),
                );
            }
        }
        from = at + name.len();
    }
    None
}

/// The opening tags `<name …>` / `<name …/>` in `xml` (not `<names…>`).
fn tags<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let open = format!("<{name}");
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = xml[from..].find(&open) {
        let at = from + i;
        let after = xml[at + open.len()..].chars().next();
        let Some(end) = xml[at..].find('>') else { break };
        if matches!(after, Some(c) if c.is_whitespace() || c == '>' || c == '/') {
            out.push(&xml[at..at + end + 1]);
        }
        from = at + end + 1;
    }
    out
}

/// The sheets of a `workbook.xml`: their names and `sheetId`s.
fn sheet_tags(workbook: &str) -> Vec<(String, u32)> {
    tags(workbook, "sheet")
        .into_iter()
        .filter_map(|t| Some((attr_value(t, "name")?, attr_value(t, "sheetId").and_then(|v| v.parse().ok()).unwrap_or(0))))
        .collect()
}

/// The element `<name …>…</name>` of `xml`: where its opening tag starts,
/// where its content starts, and where its closing tag starts.
fn element(xml: &str, name: &str) -> Option<(usize, usize, usize)> {
    let open = format!("<{name}");
    let mut from = 0;
    loop {
        let at = from + xml[from..].find(&open)?;
        let after = xml[at + open.len()..].chars().next()?;
        if after.is_whitespace() || after == '>' {
            let inner = at + xml[at..].find('>')? + 1;
            let close = inner + xml[inner..].find(&format!("</{name}>"))?;
            return Some((at, inner, close));
        }
        from = at + open.len();
    }
}

/// `xml` with `count="…"` of the opening tag at `at` set to `n`.
fn set_count(xml: &mut String, at: usize, n: usize) {
    let end = at + xml[at..].find('>').unwrap_or(0);
    let tag = &xml[at..end];
    let value = format!("count=\"{n}\"");
    if let Some(i) = tag.find(" count=\"") {
        let start = at + i + 1;
        let close = start + 7 + xml[start + 7..].find('"').unwrap_or(0) + 1;
        xml.replace_range(start..close, &value);
    } else {
        let name_end = at + 1 + tag[1..].find(|c: char| c.is_whitespace() || c == '/').unwrap_or(tag.len() - 1);
        xml.insert_str(name_end, &format!(" {value}"));
    }
}

/// A workbook's `styles.xml` with the styles a data sheet needs added: a
/// date (built-in format 14), a date and time (`yyyy-mm-dd hh:mm:ss`) and a
/// bold header, like [`STYLES`] of an exported data sheet. Returns the new
/// styles and their numbers.
fn add_data_styles(styles: &str) -> Result<(String, SheetStyles)> {
    let mut s = styles.to_string();
    let fmt_id = tags(&s, "numFmt")
        .into_iter()
        .filter_map(|t| attr_value(t, "numFmtId")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        .max(163)
        + 1;
    let fmt = format!("<numFmt numFmtId=\"{fmt_id}\" formatCode=\"yyyy\\-mm\\-dd\\ hh:mm:ss\"/>");
    if let Some((at, inner, close)) = element(&s, "numFmts") {
        let n = tags(&s[inner..close], "numFmt").len();
        s.insert_str(close, &fmt);
        set_count(&mut s, at, n + 1);
    } else {
        let at = s.find("<styleSheet").ok_or_else(|| broken("styles.xml"))?;
        let inner = at + s[at..].find('>').ok_or_else(|| broken("styles.xml"))? + 1;
        s.insert_str(inner, &format!("<numFmts count=\"1\">{fmt}</numFmts>"));
    }

    let (at, inner, close) = element(&s, "fonts").ok_or_else(|| broken("styles.xml"))?;
    let bold = tags(&s[inner..close], "font").len();
    s.insert_str(close, "<font><b/><sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/></font>");
    set_count(&mut s, at, bold + 1);

    let (at, inner, close) = element(&s, "cellXfs").ok_or_else(|| broken("styles.xml"))?;
    let base = tags(&s[inner..close], "xf").len() as u32;
    s.insert_str(
        close,
        &format!(
            "<xf numFmtId=\"14\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>\
             <xf numFmtId=\"{fmt_id}\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>\
             <xf numFmtId=\"0\" fontId=\"{bold}\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/>"
        ),
    );
    set_count(&mut s, at, base as usize + 3);
    Ok((s, SheetStyles { general: 0, date: base, date_time: base + 1, header: base + 2 }))
}

fn part_options() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).compression_level(Some(1))
}

fn zip_error(e: zip::result::ZipError) -> CellxError {
    CellxError::Io(std::io::Error::other(e.to_string()))
}

fn f64_at(a: &dyn Array, r: usize) -> Option<f64> {
    if !a.is_valid(r) {
        return None;
    }
    let v = a.as_primitive_opt::<duckdb::arrow::datatypes::Float64Type>()?.value(r);
    v.is_finite().then_some(v)
}

fn str_at(a: &dyn Array, r: usize) -> Option<&str> {
    if !a.is_valid(r) {
        return None;
    }
    match a.data_type() {
        DataType::Utf8 => Some(a.as_string::<i32>().value(r)),
        DataType::LargeUtf8 => Some(a.as_string::<i64>().value(r)),
        DataType::Utf8View => Some(a.as_string_view().value(r)),
        _ => None,
    }
}

fn number_cell(out: &mut String, cell: &str, n: f64, style: Option<&str>) {
    out.push_str("<c r=\"");
    out.push_str(cell);
    if let Some(style) = style {
        out.push_str("\" s=\"");
        out.push_str(style);
    }
    out.push_str("\"><v>");
    // Rust prints the shortest text that reads back as the same double.
    out.push_str(&n.to_string());
    out.push_str("</v></c>");
}

fn text_cell(out: &mut String, cell: &str, text: &str) {
    out.push_str("<c r=\"");
    out.push_str(cell);
    out.push_str("\" t=\"inlineStr\"><is>");
    push_t(out, text);
    out.push_str("</is></c>");
}

/// A `<t>` element: XML-escaped, cut to Excel's 32,767 characters, with
/// characters XML cannot hold written as Excel's `_xHHHH_` escapes.
fn push_t(out: &mut String, text: &str) {
    let edge_space = text.starts_with(char::is_whitespace) || text.ends_with(char::is_whitespace);
    out.push_str(if edge_space { "<t xml:space=\"preserve\">" } else { "<t>" });
    for (i, ch) in text.chars().enumerate() {
        if i == MAX_CELL_CHARS {
            break;
        }
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\t' | '\n' | '\r' => out.push(ch),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {
                out.push_str(&format!("_x{:04X}_", c as u32));
            }
            // Text that already looks like an escape keeps its underscore.
            '_' if looks_like_escape(text, i) => out.push_str("_x005F_"),
            c => out.push(c),
        }
    }
    out.push_str("</t>");
}

fn looks_like_escape(text: &str, at: usize) -> bool {
    let rest: Vec<char> = text.chars().skip(at).take(7).collect();
    rest.len() == 7
        && rest[1] == 'x'
        && rest[2..6].iter().all(|c| c.is_ascii_hexdigit())
        && rest[6] == '_'
}

/// `A`, `B`, …, `Z`, `AA`, … for a 0-based column index.
fn column_letters(mut i: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

/// The table name as an Excel sheet name: without `[]:*?/\`, at most 31 characters.
fn sheet_base_name(table: &str) -> String {
    let cleaned: String = table
        .chars()
        .filter(|c| !matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\'))
        .collect();
    let cleaned = cleaned.trim_matches('\'').trim().to_string();
    if cleaned.is_empty() {
        "Sheet1".to_string()
    } else {
        cleaned
    }
}

/// The name of the `index`th sheet (1-based): `name`, then `name (2)`, …
fn sheet_name(base: &str, index: usize) -> String {
    let suffix = if index == 1 { String::new() } else { format!(" ({index})") };
    let room = MAX_SHEET_NAME - suffix.chars().count();
    let head: String = base.chars().take(room).collect();
    format!("{head}{suffix}")
}

fn xml_attr(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn sheet_head(names: &[String], outs: &[Out], header_style: u32) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">\
         <sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/>\
         <selection pane=\"bottomLeft\"/></sheetView></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/>",
    );
    if !names.is_empty() {
        s.push_str("<cols>");
        for (i, (name, out)) in names.iter().zip(outs).enumerate() {
            let fit: f64 = match out {
                Out::Date => 11.0,
                Out::DateTime => 19.0,
                _ => 9.0,
            };
            let header = name.chars().map(|c| if c.is_ascii() { 1.0 } else { 2.0 }).sum::<f64>() + 2.0;
            let width = fit.max(header).min(60.0);
            s.push_str(&format!("<col min=\"{n}\" max=\"{n}\" width=\"{width}\" customWidth=\"1\"/>", n = i + 1));
        }
        s.push_str("</cols>");
    }
    s.push_str("<sheetData><row r=\"1\">");
    for (i, name) in names.iter().enumerate() {
        s.push_str(&format!("<c r=\"{}1\" s=\"{header_style}\" t=\"inlineStr\"><is>", column_letters(i)));
        push_t(&mut s, name);
        s.push_str("</is></c>");
    }
    s.push_str("</row>");
    s
}

const SHEET_TAIL: &str = "</sheetData></worksheet>";

fn content_types(sheets: usize) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>\
         <Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>",
    );
    for i in 1..=sheets {
        s.push_str(&format!(
            "<Override PartName=\"/xl/worksheets/sheet{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>"
        ));
    }
    s.push_str("</Types>");
    s
}

const ROOT_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument\" Target=\"xl/workbook.xml\"/>\
</Relationships>";

fn workbook_xml(names: &[String]) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets>",
    );
    for (i, name) in names.iter().enumerate() {
        s.push_str(&format!("<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>", xml_attr(name), n = i + 1));
    }
    s.push_str("</sheets></workbook>");
    s
}

fn workbook_rels(sheets: usize) -> String {
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
    );
    for i in 1..=sheets {
        s.push_str(&format!(
            "<Relationship Id=\"rId{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>"
        ));
    }
    s.push_str(&format!(
        "<Relationship Id=\"rId{}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/></Relationships>",
        sheets + 1
    ));
    s
}

/// Cell styles: 0 general, 1 date (built-in format 14), 2 date and time,
/// 3 bold header.
const STYLES: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<styleSheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">\
<numFmts count=\"1\"><numFmt numFmtId=\"164\" formatCode=\"yyyy\\-mm\\-dd\\ hh:mm:ss\"/></numFmts>\
<fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/></font>\
<font><b/><sz val=\"11\"/><name val=\"Calibri\"/><family val=\"2\"/></font></fonts>\
<fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills>\
<borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders>\
<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>\
<cellXfs count=\"4\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>\
<xf numFmtId=\"14\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>\
<xf numFmtId=\"164\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>\
<xf numFmtId=\"0\" fontId=\"1\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyFont=\"1\"/></cellXfs>\
<cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles>\
</styleSheet>";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_and_names() {
        assert_eq!(column_letters(0), "A");
        assert_eq!(column_letters(25), "Z");
        assert_eq!(column_letters(26), "AA");
        assert_eq!(column_letters(16_383), "XFD");
        assert_eq!(sheet_name(&sheet_base_name("매출/2026:Q1"), 1), "매출2026Q1");
        let long = "a".repeat(40);
        assert_eq!(sheet_name(&long, 1).len(), 31);
        assert_eq!(sheet_name(&long, 12), format!("{} (12)", "a".repeat(26)));
    }

    #[test]
    fn text_is_escaped() {
        let mut s = String::new();
        push_t(&mut s, " a<b>&\u{1}_x0041_");
        assert_eq!(s, "<t xml:space=\"preserve\"> a&lt;b&gt;&amp;_x0001__x005F_x0041_</t>");
    }

    #[test]
    fn data_styles_follow_the_workbook_styles() {
        let styles = "<?xml version=\"1.0\"?>\n<styleSheet xmlns=\"x\"><numFmts count=\"1\"><numFmt numFmtId=\"170\" formatCode=\"0.0\"/></numFmts>\
            <fonts count=\"2\"><font><sz val=\"11\"/></font><font><i/></font></fonts>\
            <cellXfs count=\"2\"><xf numFmtId=\"0\"/><xf numFmtId=\"170\"><alignment/></xf></cellXfs></styleSheet>";
        let (out, ids) = add_data_styles(styles).unwrap();
        assert_eq!(ids, SheetStyles { general: 0, date: 2, date_time: 3, header: 4 });
        assert!(out.contains("<numFmts count=\"2\">"), "{out}");
        assert!(out.contains("numFmtId=\"171\" formatCode=\"yyyy"), "{out}");
        assert!(out.contains("<fonts count=\"3\">"), "{out}");
        assert!(out.contains("<cellXfs count=\"5\">"), "{out}");
        assert!(out.contains("<xf numFmtId=\"0\" fontId=\"2\""), "{out}");

        // No number formats of its own: the list is made.
        let (out, ids) = add_data_styles("<styleSheet xmlns=\"x\"><fonts><font/></fonts><cellXfs><xf/></cellXfs></styleSheet>").unwrap();
        assert_eq!(ids.date, 1);
        assert!(out.starts_with("<styleSheet xmlns=\"x\"><numFmts count=\"1\"><numFmt numFmtId=\"164\""), "{out}");
        assert!(out.contains("<fonts count=\"2\">") && out.contains("<cellXfs count=\"4\">"), "{out}");
    }

    #[test]
    fn sheet_list_is_read_with_escapes() {
        let xml = "<workbook><sheets><sheet name=\"a &amp; b\" sheetId=\"3\" r:id=\"rId1\"/><sheet name=\"c\" sheetId=\"7\" r:id=\"rId2\"/></sheets></workbook>";
        assert_eq!(sheet_tags(xml), vec![("a & b".to_string(), 3), ("c".to_string(), 7)]);
        assert_eq!(insert_before("<a></b></b>", "</b>", "x").unwrap(), "<a></b>x</b>");
    }
}
