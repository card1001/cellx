//! Writing a data sheet to an Excel workbook (xlsx).
//!
//! The rows go straight from DuckDB's streaming result into the compressed
//! sheet XML, one Arrow batch at a time, so memory stays flat however many
//! rows there are. Text is written inline (`t="inlineStr"`) instead of in a
//! shared-string table, which would have to hold every distinct string until
//! the end. A sheet holds at most 1,048,575 data rows under its header row;
//! the rest continue on the next sheet (`이름 (2)`, `이름 (3)`, …).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use duckdb::arrow::array::{Array, AsArray};
use duckdb::arrow::datatypes::DataType;
use duckdb::params_from_iter;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use super::{quote_ident, ColumnFilter, ColumnKind, DataStore, Sort};
use crate::error::{CellxError, Result};
use crate::job::JobPhase;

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
                    let x = if date {
                        format!("CAST({q} AS DATE)")
                    } else {
                        format!("CAST({q} AS TIMESTAMP)")
                    };
                    let shown = format!("(CASE WHEN isfinite({x}) THEN year({x}) BETWEEN 1900 AND 9999 ELSE false END)");
                    let serial = if date {
                        format!("CAST(date_diff('day', DATE '1899-12-30', {x}) AS DOUBLE)")
                    } else {
                        format!("epoch_us({x}) / 86400000000.0 + 25569")
                    };
                    outs.push(if date { Out::Date } else { Out::DateTime });
                    select.push(format!("CASE WHEN {shown} THEN {serial} END"));
                    select.push(format!(
                        "CASE WHEN {x} IS NOT NULL AND NOT {shown} THEN CAST({q} AS VARCHAR) END"
                    ));
                }
                ColumnKind::Other => {
                    outs.push(Out::Text);
                    select.push(format!("CAST({q} AS VARCHAR)"));
                }
            }
        }
        let names: Vec<String> = info.columns.iter().map(|c| c.name.clone()).collect();
        let letters: Vec<String> = (0..names.len()).map(column_letters).collect();

        let file = File::create(path)?;
        let mut zip = ZipWriter::new(BufWriter::with_capacity(1 << 20, file));
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(1));
        // A sheet's XML passes 4 GB only with very wide rows; Zip64 is used
        // only then because older readers reject it needlessly.
        let large = |rows: u64| {
            rows.saturating_mul(names.len().max(1) as u64)
                .saturating_mul(48)
                > 3_500_000_000
        };

        let base = sheet_base_name(table);
        let mut sheet_names = Vec::new();
        let mut written: u64 = 0;
        let mut in_sheet: u64 = 0;
        let mut row_text = String::new();
        let open_sheet =
            |zip: &mut ZipWriter<BufWriter<File>>, index: usize, remaining: u64| -> Result<()> {
                let rows = remaining.min(rows_per_sheet);
                zip.start_file(
                    format!("xl/worksheets/sheet{index}.xml"),
                    options.large_file(large(rows)),
                )
                .map_err(zip_error)?;
                zip.write_all(sheet_head(&names, &outs).as_bytes())?;
                Ok(())
            };
        sheet_names.push(sheet_name(&base, 1));
        open_sheet(&mut zip, 1, total)?;

        self.monitor.check()?;
        let sql = format!(
            "SELECT {} FROM {t} {where_clause} {order}",
            select.join(", ")
        );
        let mut stmt = self.conn.prepare(&sql)?;
        let stream = stmt.stream_arrow(params_from_iter(params.iter()))?;
        for batch in stream {
            let batch = batch?;
            self.monitor.check()?;
            let columns = batch.columns();
            for r in 0..batch.num_rows() {
                if in_sheet == rows_per_sheet {
                    zip.write_all(SHEET_TAIL.as_bytes())?;
                    let index = sheet_names.len() + 1;
                    sheet_names.push(sheet_name(&base, index));
                    open_sheet(&mut zip, index, total.saturating_sub(written))?;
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
                                number_cell(&mut row_text, &cell, n, 0);
                            }
                            k += 1;
                        }
                        Out::Bool => {
                            let a = columns[k].as_ref();
                            if a.is_valid(r) {
                                if let Some(b) = a.as_boolean_opt() {
                                    row_text.push_str(&format!(
                                        "<c r=\"{cell}\" t=\"b\"><v>{}</v></c>",
                                        u8::from(b.value(r))
                                    ));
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
                                number_cell(
                                    &mut row_text,
                                    &cell,
                                    n,
                                    if *out == Out::Date { 1 } else { 2 },
                                );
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

        self.monitor.set_phase(JobPhase::Finishing);
        let parts: [(&str, String); 5] = [
            ("[Content_Types].xml", content_types(sheet_names.len())),
            ("_rels/.rels", ROOT_RELS.to_string()),
            ("xl/workbook.xml", workbook_xml(&sheet_names)),
            (
                "xl/_rels/workbook.xml.rels",
                workbook_rels(sheet_names.len()),
            ),
            ("xl/styles.xml", STYLES.to_string()),
        ];
        for (name, body) in parts {
            zip.start_file(name, options).map_err(zip_error)?;
            zip.write_all(body.as_bytes())?;
        }
        let mut inner = zip.finish().map_err(zip_error)?;
        inner.flush()?;
        Ok(())
    }
}

fn zip_error(e: zip::result::ZipError) -> CellxError {
    CellxError::Io(std::io::Error::other(e.to_string()))
}

fn f64_at(a: &dyn Array, r: usize) -> Option<f64> {
    if !a.is_valid(r) {
        return None;
    }
    let v = a
        .as_primitive_opt::<duckdb::arrow::datatypes::Float64Type>()?
        .value(r);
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

fn number_cell(out: &mut String, cell: &str, n: f64, style: u8) {
    out.push_str("<c r=\"");
    out.push_str(cell);
    if style > 0 {
        out.push_str("\" s=\"");
        out.push((b'0' + style) as char);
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
    out.push_str(if edge_space {
        "<t xml:space=\"preserve\">"
    } else {
        "<t>"
    });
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
    let suffix = if index == 1 {
        String::new()
    } else {
        format!(" ({index})")
    };
    let room = MAX_SHEET_NAME - suffix.chars().count();
    let head: String = base.chars().take(room).collect();
    format!("{head}{suffix}")
}

fn xml_attr(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn sheet_head(names: &[String], outs: &[Out]) -> String {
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
            let header = name
                .chars()
                .map(|c| if c.is_ascii() { 1.0 } else { 2.0 })
                .sum::<f64>()
                + 2.0;
            let width = fit.max(header).min(60.0);
            s.push_str(&format!(
                "<col min=\"{n}\" max=\"{n}\" width=\"{width}\" customWidth=\"1\"/>",
                n = i + 1
            ));
        }
        s.push_str("</cols>");
    }
    s.push_str("<sheetData><row r=\"1\">");
    for (i, name) in names.iter().enumerate() {
        s.push_str(&format!(
            "<c r=\"{}1\" s=\"3\" t=\"inlineStr\"><is>",
            column_letters(i)
        ));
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
        s.push_str(&format!(
            "<sheet name=\"{}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>",
            xml_attr(name),
            n = i + 1
        ));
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
        assert_eq!(
            sheet_name(&sheet_base_name("매출/2026:Q1"), 1),
            "매출2026Q1"
        );
        let long = "a".repeat(40);
        assert_eq!(sheet_name(&long, 1).len(), 31);
        assert_eq!(sheet_name(&long, 12), format!("{} (12)", "a".repeat(26)));
    }

    #[test]
    fn text_is_escaped() {
        let mut s = String::new();
        push_t(&mut s, " a<b>&\u{1}_x0041_");
        assert_eq!(
            s,
            "<t xml:space=\"preserve\"> a&lt;b&gt;&amp;_x0001__x005F_x0041_</t>"
        );
    }
}
