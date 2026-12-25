//! xlsx parts IronCalc does not write: memos (legacy comments with their VML) and charts.
//!
//! [`add_extras`] rewrites an xlsx produced by IronCalc, adding the parts and the
//! relationships to them. [`read_charts`] reads charts back from any xlsx.

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;

use crate::datatools::{AutoFilter, ColumnFilter, ErrorStyle, FilterCondition, FilterOp, Validation, ValidationKind, ValidationOp};
use crate::error::{CellxError, Result};
use crate::chartkeep::{format::ChartFormat, Frame, RelatedPart};
use crate::chartkinds::ChartSource;
use crate::extras::{ChartData, ChartGrouping, ChartKind};
use crate::sheetopts::{FitMode, PageSetup, SheetProtection};
use crate::workbook::CellRange;
use crate::refs::column_name;

/// EMU per pixel at 96 dpi.
pub const EMU_PER_PX: f64 = 9525.0;

pub struct MemoXml {
    pub row: i32,
    pub col: i32,
    pub text: String,
    pub author: String,
    /// The thread this note stands in for (Excel 2019 and older show it).
    pub uid: Option<String>,
}

/// A cell position with an offset in EMU, 0-based as in DrawingML.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Marker {
    pub col: i32,
    pub col_off: i64,
    pub row: i32,
    pub row_off: i64,
}

pub struct ChartXml {
    /// Leave the object off the printed sheet.
    pub no_print: bool,
    /// The chart part of the file it came from, written instead of
    /// `chart_xml` with the parts it refers to.
    pub original: Option<(String, std::sync::Arc<crate::chartkeep::ChartFile>)>,
    pub trendline: bool,
    pub kind: ChartKind,
    /// What the user set in 차트 서식.
    pub format: Option<ChartFormat>,
    pub series_kinds: Vec<Option<ChartKind>>,
    pub secondary_axis_series: Vec<usize>,
    pub secondary_axis_min: Option<f64>,
    pub secondary_axis_max: Option<f64>,
    /// Draw hidden rows and columns (`plotVisOnly` 0).
    pub show_hidden: bool,
    pub grouping: ChartGrouping,
    pub data_labels: bool,
    pub category_axis_title: String,
    pub value_axis_title: String,
    /// 오차 막대 of the series.
    pub(crate) error_bars: Vec<crate::errorbars::ErrorBarsXml>,
    /// What a histogram or waterfall is made from; `data` is then what it draws.
    pub source: Option<ChartSource>,
    pub legend: bool,
    /// The pivot table of a pivot chart, `Sheet1!피벗 테이블1`, when the file has it.
    pub pivot_source: Option<String>,
    pub data: ChartData,
    /// Name of the sheet the data comes from (for references).
    pub data_sheet: String,
    pub from: Marker,
    pub to: Marker,
}

/// A picture for the drawing part of a sheet.
pub struct PictureXml {
    /// Leave the object off the printed sheet.
    pub no_print: bool,
    pub name: String,
    /// Extension of its media part: png, jpeg, gif or bmp.
    pub ext: &'static str,
    pub data: std::sync::Arc<Vec<u8>>,
    pub from: Marker,
    pub to: Marker,
    /// Size in EMU.
    pub cx: i64,
    pub cy: i64,
    /// `cellRange` of the camera tool (a linked picture).
    pub camera: Option<String>,
}

/// A shape or text box for the drawing part of a sheet.
pub struct ShapeXml {
    /// Leave the object off the printed sheet.
    pub no_print: bool,
    pub from: Marker,
    pub to: Marker,
    /// The `<xdr:sp>` element; its `cNvPr id="0"` is numbered when written.
    pub sp: String,
}

/// A table slicer for the drawing, slicer and slicer cache parts.
pub struct SlicerXml {
    /// Leave the object off the printed sheet.
    pub no_print: bool,
    pub name: String,
    /// The cache's name, also a defined name of the workbook.
    pub cache: String,
    pub caption: String,
    pub column: String,
    pub table: String,
    /// The `tableColumn` id of its column.
    pub column_id: u32,
    pub columns: u32,
    pub from: Marker,
    pub to: Marker,
    pub cx: i64,
    pub cy: i64,
    /// A pivot table slicer (Excel 2010) instead of a table slicer.
    pub pivot: Option<PivotSlicerXml>,
}

/// What a pivot table slicer's cache holds.
pub struct PivotSlicerXml {
    /// (`sheetId`, name) of the pivot tables it filters.
    pub tables: Vec<(u32, String)>,
    /// The `pivotCacheId` of their cache.
    pub cache_id: u32,
    /// Whether each shared item of the field is selected.
    pub items: Vec<bool>,
}

#[derive(Default)]
pub struct SheetParts {
    pub memos: Vec<MemoXml>,
    /// The threaded comments part of the sheet.
    pub threads: Option<String>,
    pub charts: Vec<ChartXml>,
    pub pictures: Vec<PictureXml>,
    pub shapes: Vec<ShapeXml>,
    pub slicers: Vec<SlicerXml>,
    /// `<ignoredErrors>` of the sheet.
    pub ignored_errors: String,
    /// `<scenarios>` of the sheet.
    pub scenarios: String,
    /// (first result cell, `<f t="dataTable" …/>`) of each data table.
    pub data_tables: Vec<(String, String)>,
    /// `<customSheetViews>` of the sheet.
    pub views: String,
    /// (cache index, pivot table definition) of the sheet's pivot tables.
    pub pivots: Vec<(usize, String)>,
    /// `<ext>` elements for the worksheet's `<extLst>` (sparklines).
    pub ext: String,
    pub filter: Option<AutoFilter>,
    pub validations: Vec<Validation>,
    pub outline_rows: Vec<(i32, u8)>,
    pub outline_cols: Vec<(i32, u8)>,
    /// Hidden rows (written even when they hold no cells).
    pub hidden_rows: Vec<i32>,
    /// IronCalc's column records, to rewrite `<cols>` with outline levels.
    pub cols: Vec<ironcalc_base::types::Col>,
    pub tables: Vec<TableXml>,
    pub protection: Option<SheetProtection>,
    pub unlocked: Vec<CellRange>,
    pub page: Option<PageSetup>,
    /// 페이지 나누기 미리 보기.
    pub view: Option<crate::page_view::SheetPageView>,
    /// The sheet tab's color, as IronCalc keeps it.
    pub tab_color: Option<ironcalc_base::types::Color>,
}

pub struct TableXml {
    pub table: ironcalc_base::types::Table,
    /// The AutoFilter of the table's data, when the sheet's filter is the table's.
    pub filter: Option<AutoFilter>,
}

impl SheetParts {
    pub(crate) fn is_empty(&self) -> bool {
        self.memos.is_empty()
            && self.threads.is_none()
            && self.charts.is_empty()
            && self.pictures.is_empty()
            && self.shapes.is_empty()
            && self.ext.is_empty()
            && self.slicers.is_empty()
            && self.scenarios.is_empty()
            && self.ignored_errors.is_empty()
            && self.data_tables.is_empty()
            && self.views.is_empty()
            && self.pivots.is_empty()
            && self.filter.is_none()
            && self.validations.is_empty()
            && self.outline_rows.is_empty()
            && self.outline_cols.is_empty()
            && self.tables.is_empty()
            && self.protection.is_none()
            && self.unlocked.is_empty()
            && self.page.is_none()
            && self.view.is_none()
            && self.tab_color.is_none()
    }
}

/// Adds `outlineLevel` to rows, writing the rows that hold no cells.
fn patch_rows(xml: &str, levels: &[(i32, u8)], hidden: &[i32]) -> String {
    use std::collections::BTreeMap;
    let mut want: BTreeMap<i32, (u8, bool)> = BTreeMap::new();
    for (r, l) in levels {
        want.entry(*r).or_insert((0, false)).0 = *l;
    }
    for r in hidden {
        want.entry(*r).or_insert((0, false)).1 = true;
    }
    if want.is_empty() {
        return xml.to_string();
    }
    let (Some(start), Some(end)) = (xml.find("<sheetData"), xml.find("</sheetData>").or_else(|| xml.find("<sheetData/>"))) else {
        return xml.to_string();
    };
    let self_closing = xml[start..].starts_with("<sheetData/>");
    let body_start = if self_closing { start + "<sheetData/>".len() } else { xml[start..].find('>').map(|i| start + i + 1).unwrap_or(start) };
    let body = if self_closing { "" } else { &xml[body_start..end] };
    // Existing rows: split the body at each `<row `.
    let mut pieces: Vec<(i32, String)> = Vec::new();
    let mut rest = body;
    while let Some(i) = rest.find("<row ") {
        let after = &rest[i..];
        let close = after.find("</row>").map(|k| k + 6).or_else(|| after.find("/>").map(|k| k + 2)).unwrap_or(after.len());
        let elem = &after[..close];
        let r = elem
            .split("r=\"")
            .nth(1)
            .and_then(|x| x.split('"').next())
            .and_then(|x| x.parse::<i32>().ok())
            .unwrap_or(0);
        pieces.push((r, elem.to_string()));
        rest = &after[close..];
    }
    for (r, (level, hide)) in &want {
        let extra = format!(
            "{}{}",
            if *level > 0 { format!(r#" outlineLevel="{level}""#) } else { String::new() },
            if *hide { r#" hidden="1""# } else { "" }
        );
        match pieces.iter_mut().find(|(pr, _)| pr == r) {
            Some((_, elem)) => {
                let head_end = elem.find('>').unwrap_or(elem.len());
                let head = &elem[..head_end];
                let mut add = String::new();
                if *level > 0 && !head.contains("outlineLevel") {
                    add.push_str(&format!(r#" outlineLevel="{level}""#));
                }
                if *hide && !head.contains("hidden=") {
                    add.push_str(r#" hidden="1""#);
                }
                let at = if head.ends_with('/') { head_end - 1 } else { head_end };
                elem.insert_str(at, &add);
            }
            None => pieces.push((*r, format!(r#"<row r="{r}"{extra}/>"#))),
        }
    }
    pieces.sort_by_key(|(r, _)| *r);
    let new_body: String = pieces.into_iter().map(|(_, e)| e).collect();
    let tail_start = if self_closing { start + "<sheetData/>".len() } else { end + "</sheetData>".len() };
    format!("{}<sheetData>{new_body}</sheetData>{}", &xml[..start], &xml[tail_start..])
}

/// Rewrites `<cols>` with outline levels on the grouped columns.
fn patch_cols(xml: &str, cols: &[ironcalc_base::types::Col], levels: &[(i32, u8)]) -> String {
    if levels.is_empty() {
        return xml.to_string();
    }
    #[derive(Clone)]
    struct C {
        min: i32,
        max: i32,
        width: f64,
        custom: bool,
        style: Option<i32>,
        hidden: bool,
        level: u8,
    }
    let mut list: Vec<C> = cols
        .iter()
        .map(|c| C { min: c.min, max: c.max, width: c.width, custom: c.custom_width, style: c.style, hidden: c.hidden, level: 0 })
        .collect();
    for (col, level) in levels {
        match list.iter().position(|c| c.min <= *col && *col <= c.max) {
            Some(i) => {
                let c = list.remove(i);
                if c.min < *col {
                    list.push(C { max: col - 1, ..c.clone() });
                }
                if c.max > *col {
                    list.push(C { min: col + 1, ..c.clone() });
                }
                list.push(C { min: *col, max: *col, level: *level, ..c });
            }
            None => list.push(C { min: *col, max: *col, width: 8.43, custom: false, style: None, hidden: false, level: *level }),
        }
    }
    list.sort_by_key(|c| c.min);
    let body: String = list
        .iter()
        .map(|c| {
            format!(
                r#"<col min="{}" max="{}" width="{}" customWidth="{}"{}{}{}/>"#,
                c.min,
                c.max,
                c.width,
                c.custom as u8,
                c.style.map(|s| format!(r#" style="{s}""#)).unwrap_or_default(),
                if c.hidden { r#" hidden="1""# } else { "" },
                if c.level > 0 { format!(r#" outlineLevel="{}""#, c.level) } else { String::new() }
            )
        })
        .collect();
    let new_cols = format!("<cols>{body}</cols>");
    if let (Some(a), Some(b)) = (xml.find("<cols>"), xml.find("</cols>")) {
        format!("{}{new_cols}{}", &xml[..a], &xml[b + "</cols>".len()..])
    } else if let Some(a) = xml.find("<sheetData") {
        format!("{}{new_cols}{}", &xml[..a], &xml[a..])
    } else {
        xml.to_string()
    }
}

/// The attributes of `<sheetProtection>` that [`SheetProtection`] has a field for.
const PROTECTION_READ: [&str; 11] =
    ["password", "sheet", "formatCells", "formatColumns", "formatRows", "insertColumns", "insertRows", "deleteColumns", "deleteRows", "sort", "autoFilter"];

fn protection_xml(p: &SheetProtection, unlocked: &[CellRange]) -> String {
    let o = &p.options;
    // Objects and scenarios are protected unless the file said otherwise.
    let mut other: String = p.other.iter().map(|(n, v)| format!(r#" {n}="{}""#, esc(v))).collect();
    for name in ["objects", "scenarios"] {
        if p.other.is_empty() {
            other.push_str(&format!(r#" {name}="1""#));
        }
    }
    // In xlsx a "1" means the action is *protected*.
    let flag = |allowed: bool| if allowed { "0" } else { "1" };
    let mut xml = format!(
        r#"<sheetProtection{}{other} sheet="1" formatCells="{}" formatColumns="{}" formatRows="{}" insertColumns="{}" insertRows="{}" deleteColumns="{}" deleteRows="{}" sort="{}" autoFilter="{}"/>"#,
        p.password_hash.as_ref().map(|h| format!(r#" password="{h}""#)).unwrap_or_default(),
        flag(o.format_cells),
        flag(o.format_columns),
        flag(o.format_rows),
        flag(o.insert_columns),
        flag(o.insert_rows),
        flag(o.delete_columns),
        flag(o.delete_rows),
        flag(o.sort),
        flag(o.auto_filter),
    );
    if !unlocked.is_empty() {
        let items: String = unlocked
            .iter()
            .enumerate()
            .map(|(i, r)| format!(r#"<protectedRange sqref="{}" name="편집 가능 {}"/>"#, a1(*r), i + 1))
            .collect();
        xml.push_str(&format!("<protectedRanges>{items}</protectedRanges>"));
    }
    xml
}

/// A page setup's elements, each possibly empty: `printOptions`, `pageMargins`,
/// `pageSetup`, `headerFooter`, `rowBreaks` and `colBreaks`.
pub(crate) fn page_xml_parts(p: &PageSetup) -> [String; 6] {
    let options = if p.gridlines || p.headings || p.center_h || p.center_v {
        format!(
            "<printOptions{}{}{}{}/>",
            if p.center_h { r#" horizontalCentered="1""# } else { "" },
            if p.center_v { r#" verticalCentered="1""# } else { "" },
            if p.gridlines { r#" gridLines="1""# } else { "" },
            if p.headings { r#" headings="1""# } else { "" }
        )
    } else {
        String::new()
    };
    let m = p.margins.unwrap_or(crate::sheetopts::PageMargins::NORMAL);
    let margins = format!(
        r#"<pageMargins left="{}" right="{}" top="{}" bottom="{}" header="{}" footer="{}"/>"#,
        m.left, m.right, m.top, m.bottom, m.header, m.footer
    );
    let fit = match (p.fit, p.fit_pages) {
        (FitMode::None, _) => String::new(),
        (_, Some((w, h))) => format!(r#" fitToWidth="{w}" fitToHeight="{h}""#),
        (FitMode::Width, None) => r#" fitToWidth="1" fitToHeight="0""#.into(),
        (FitMode::Page, None) => r#" fitToWidth="1" fitToHeight="1""#.into(),
    };
    let scale = match p.scale {
        Some(n) if p.fit == FitMode::None && n != 100 => format!(r#" scale="{}""#, n.clamp(10, 400)),
        _ => String::new(),
    };
    let first = p.first_page_number.map(|n| format!(r#" firstPageNumber="{n}" useFirstPageNumber="1""#)).unwrap_or_default();
    let order = if p.over_then_down { r#" pageOrder="overThenDown""# } else { "" };
    let setup = format!(
        r#"<pageSetup paperSize="{}"{scale} orientation="{}"{fit}{order}{first}/>"#,
        p.paper_size.unwrap_or(9),
        if p.landscape { "landscape" } else { "portrait" }
    );
    // In the schema's order: odd, even, first.
    let mut texts = vec![("oddHeader", p.header.clone()), ("oddFooter", p.effective_footer())];
    if p.different_odd_even {
        texts.extend([("evenHeader", p.even_header.clone()), ("evenFooter", p.even_footer.clone())]);
    }
    if p.different_first {
        texts.extend([("firstHeader", p.first_header.clone()), ("firstFooter", p.first_footer.clone())]);
    }
    let body: String = texts
        .iter()
        .map(|(tag, parts)| (tag, crate::sheetopts::header_footer_code(parts)))
        .filter(|(_, code)| !code.is_empty())
        .map(|(tag, code)| format!("<{tag}>{}</{tag}>", esc(&code)))
        .collect();
    let flags = format!(
        "{}{}",
        if p.different_odd_even { r#" differentOddEven="1""# } else { "" },
        if p.different_first { r#" differentFirst="1""# } else { "" }
    );
    let hf = if body.is_empty() && flags.is_empty() { String::new() } else { format!("<headerFooter{flags}>{body}</headerFooter>") };
    let mut rows = String::new();
    if !p.row_breaks.is_empty() {
        let b: String = p.row_breaks.iter().map(|r| format!(r#"<brk id="{}" max="16383" man="1"/>"#, r - 1)).collect();
        rows = format!(r#"<rowBreaks count="{0}" manualBreakCount="{0}">{b}</rowBreaks>"#, p.row_breaks.len());
    }
    let mut cols = String::new();
    if !p.col_breaks.is_empty() {
        let b: String = p.col_breaks.iter().map(|c| format!(r#"<brk id="{}" max="1048575" man="1"/>"#, c - 1)).collect();
        cols = format!(r#"<colBreaks count="{0}" manualBreakCount="{0}">{b}</colBreaks>"#, p.col_breaks.len());
    }
    [options, margins, setup, hf, rows, cols]
}

/// In a worksheet's order.
fn page_xml(p: &PageSetup) -> String {
    page_xml_parts(p).concat()
}

/// A page setup from the children of a `worksheet` or `customSheetView`
/// (print area and titles are names, set by the caller).
pub(crate) fn parse_page(root: roxmltree::Node, sheet: u32, fit_to_page: bool) -> PageSetup {
    let mut page = PageSetup::new(sheet);
    if let Some(po) = root.children().find(|n| n.has_tag_name("printOptions")) {
        page.gridlines = matches!(po.attribute("gridLines"), Some("1") | Some("true"));
        page.headings = matches!(po.attribute("headings"), Some("1") | Some("true"));
        page.center_h = matches!(po.attribute("horizontalCentered"), Some("1") | Some("true"));
        page.center_v = matches!(po.attribute("verticalCentered"), Some("1") | Some("true"));
    }
    if let Some(pm) = root.children().find(|n| n.has_tag_name("pageMargins")) {
        let get = |a: &str, d: f64| pm.attribute(a).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(d);
        let n = crate::sheetopts::PageMargins::NORMAL;
        let m = crate::sheetopts::PageMargins {
            left: get("left", n.left),
            right: get("right", n.right),
            top: get("top", n.top),
            bottom: get("bottom", n.bottom),
            header: get("header", n.header),
            footer: get("footer", n.footer),
        };
        if m != n {
            page.margins = Some(m);
        }
    }
    if let Some(ps) = root.children().find(|n| n.has_tag_name("pageSetup")) {
        page.landscape = ps.attribute("orientation") == Some("landscape");
        page.paper_size = ps.attribute("paperSize").and_then(|v| v.parse::<u32>().ok()).filter(|n| *n != 9 && *n > 0);
        if !fit_to_page {
            page.scale = ps.attribute("scale").and_then(|v| v.parse::<u32>().ok()).filter(|n| *n != 100 && (10..=400).contains(n));
        }
        if fit_to_page {
            // Both default to 1; 0 is 「자동」.
            let pages = |a: &str| ps.attribute(a).and_then(|v| v.parse::<u32>().ok()).unwrap_or(1).min(32767);
            let (w, h) = (pages("fitToWidth"), pages("fitToHeight"));
            page.fit = if (w, h) == (1, 0) { FitMode::Width } else { FitMode::Page };
            page.fit_pages = (!matches!((w, h), (1, 0) | (1, 1))).then_some((w, h));
        }
        page.over_then_down = ps.attribute("pageOrder") == Some("overThenDown");
        if matches!(ps.attribute("useFirstPageNumber"), Some("1") | Some("true")) {
            // Negative numbers are stored as unsigned 32-bit values.
            page.first_page_number = ps.attribute("firstPageNumber").and_then(|v| v.parse::<i64>().ok()).map(|n| n as i32).or(Some(1));
        }
    }
    if let Some(hf) = root.children().find(|n| n.has_tag_name("headerFooter")) {
        let part = |tag: &str| hf.children().find(|n| n.has_tag_name(tag)).and_then(|n| n.text()).map(crate::sheetopts::parse_header_footer);
        let flag = |a: &str| matches!(hf.attribute(a), Some("1") | Some("true"));
        page.different_first = flag("differentFirst");
        page.different_odd_even = flag("differentOddEven");
        if page.different_first {
            page.first_header = part("firstHeader").unwrap_or_default();
            page.first_footer = part("firstFooter").unwrap_or_default();
        }
        if page.different_odd_even {
            page.even_header = part("evenHeader").unwrap_or_default();
            page.even_footer = part("evenFooter").unwrap_or_default();
        }
        if let Some(h) = part("oddHeader") {
            page.header = h;
        }
        if let Some(f) = part("oddFooter") {
            // CellX's own 「페이지 번호」 comes back as that switch.
            if f[0].is_empty() && f[1] == "&P / &N" && f[2].is_empty() {
                page.page_numbers = true;
            } else {
                page.footer = f;
            }
        }
    }
    let brks = |tag: &str| -> Vec<i32> {
        root.children()
            .find(|n| n.has_tag_name(tag))
            .map(|b| b.children().filter(|n| n.has_tag_name("brk")).filter_map(|n| n.attribute("id")?.parse::<i32>().ok()).map(|i| i + 1).collect())
            .unwrap_or_default()
    };
    page.row_breaks = brks("rowBreaks");
    page.col_breaks = brks("colBreaks");
    page
}

/// `Sheet1!$A$1:$D$20` (the first area when there are several: Excel prints
/// each on its own pages, CellX keeps the first).
pub(crate) fn parse_print_area(text: &str) -> Option<CellRange> {
    let first = text.split(',').next().unwrap_or("").replace('$', "");
    crate::extras::parse_range(first.trim()).map(|(_, r0, c0, r1, c1)| CellRange { r0, c0, r1, c1 })
}

/// The areas of `Sheet1!$A$1:$B$3,'a,b'!$D$1`: at the commas outside quotes.
fn split_areas(text: &str) -> Vec<&str> {
    let mut quoted = false;
    text.split(|c: char| {
        quoted ^= c == '\'';
        c == ',' && !quoted
    })
    .collect()
}

/// The row part of `Sheet1!$A:$B,Sheet1!$1:$2` (rows repeated at the top).
pub(crate) fn parse_title_rows(text: &str) -> Option<(i32, i32)> {
    title_span(text, |s| s.parse().ok())
}

/// Its column part (columns repeated at the left).
pub(crate) fn parse_title_cols(text: &str) -> Option<(i32, i32)> {
    title_span(text, |s| {
        (!s.is_empty() && s.len() <= 3 && s.bytes().all(|b| b.is_ascii_alphabetic()))
            .then(|| s.bytes().fold(0, |n, b| n * 26 + i32::from(b.to_ascii_uppercase() - b'A' + 1)))
    })
}

fn title_span(text: &str, line: impl Fn(&str) -> Option<i32>) -> Option<(i32, i32)> {
    let mut out = None;
    for part in text.split(',') {
        let span = part.rsplit('!').next().unwrap_or("").replace('$', "");
        if let Some((a, b)) = span.split_once(':') {
            if let (Some(a), Some(b)) = (line(a), line(b)) {
                out = Some((a, b));
            }
        }
    }
    out
}

/// What `_xlnm.Print_Titles` (or a view's `PrintTitles`) holds, columns first as
/// Excel writes it; `None` when nothing repeats.
pub(crate) fn print_titles_text(sheet: &str, rows: Option<(i32, i32)>, cols: Option<(i32, i32)>) -> Option<String> {
    let cols = cols.map(|(a, b)| format!("{sheet}!${}:${}", column_name(a), column_name(b)));
    let rows = rows.map(|(a, b)| format!("{sheet}!${a}:${b}"));
    let parts: Vec<String> = cols.into_iter().chain(rows).collect();
    (!parts.is_empty()).then(|| parts.join(","))
}

fn table_xml(id: usize, t: &TableXml, dxfs: &crate::color_filter::ColorDxfs, qt: Option<&crate::powerquery::preserve::QueryTablePart>) -> String {
    let tb = &t.table;
    let filter_ref = crate::extras::parse_range(&tb.reference).map(|(_, r0, c0, r1, c1)| CellRange {
        r0,
        c0,
        r1: r1 - tb.totals_row_count as i32,
        c1,
    });
    let auto = match (&t.filter, filter_ref) {
        (Some(f), Some(r)) => {
            let mut f = f.clone();
            f.range = r;
            // A table keeps its sort next to the filter, not inside it.
            let sort = crate::sort_state::xml(&f, dxfs);
            f.sort = None;
            format!("{}{sort}", auto_filter_xml(&f, dxfs))
        }
        (None, Some(r)) if tb.has_filters => format!(r#"<autoFilter ref="{}"/>"#, a1(r)),
        _ => String::new(),
    };
    let cols: String = tb
        .columns
        .iter()
        .map(|c| {
            format!(
                r#"<tableColumn id="{}"{} name="{}"{}{}/>"#,
                c.id,
                qt.map(|q| crate::powerquery::preserve::column_attrs(q, c.id)).unwrap_or_default(),
                esc(&c.name),
                c.totals_row_label.as_ref().map(|l| format!(r#" totalsRowLabel="{}""#, esc(l))).unwrap_or_default(),
                c.totals_row_function.as_ref().map(|f| format!(r#" totalsRowFunction="{}""#, esc(f))).unwrap_or_default(),
            )
        })
        .collect();
    let si = &tb.style_info;
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><table xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" id="{id}" name="{}" displayName="{}" ref="{}"{}{}{}<tableColumns count="{}">{cols}</tableColumns><tableStyleInfo name="{}" showFirstColumn="{}" showLastColumn="{}" showRowStripes="{}" showColumnStripes="{}"/></table>"#,
        esc(&tb.name),
        esc(&tb.display_name),
        esc(&tb.reference),
        qt.map(crate::powerquery::preserve::table_attrs).unwrap_or_default(),
        format!(
            "{}{}",
            // Without it Excel looks for the column names in the first row of data.
            if tb.header_row_count == 0 { r#" headerRowCount="0""# } else { "" },
            if tb.totals_row_count > 0 { format!(r#" totalsRowCount="{}""#, tb.totals_row_count) } else { String::new() }
        ),
        format!(">{auto}"),
        tb.columns.len(),
        esc(si.name.as_deref().unwrap_or("TableStyleMedium2")),
        si.show_first_column as u8,
        si.show_last_column as u8,
        si.show_row_stripes as u8,
        si.show_column_stripes as u8,
    )
}

fn a1(r: CellRange) -> String {
    format!("{}{}:{}{}", column_name(r.c0), r.r0, column_name(r.c1), r.r1)
}

pub(crate) fn auto_filter_xml(f: &AutoFilter, dxfs: &crate::color_filter::ColorDxfs) -> String {
    let mut cols = String::new();
    for cf in &f.columns {
        let id = cf.col - f.range.c0;
        if id < 0 {
            continue;
        }
        let mut inner = String::new();
        if let Some(key) = &cf.color {
            inner.extend(dxfs.filter_xml(key));
        } else if let Some(vals) = &cf.values {
            let blank = vals.iter().any(|v| v.trim().is_empty());
            let items: String = vals.iter().filter(|v| !v.trim().is_empty()).map(|v| format!(r#"<filter val="{}"/>"#, esc(v))).collect();
            inner.push_str(&format!("<filters{}>{items}</filters>", if blank { r#" blank="1""# } else { "" }));
        } else if !cf.conditions.is_empty() {
            let items: String = cf
                .conditions
                .iter()
                .map(|c| {
                    let (op, val) = match c.op {
                        FilterOp::Equal => ("equal", c.value.clone()),
                        FilterOp::NotEqual => ("notEqual", c.value.clone()),
                        FilterOp::GreaterThan => ("greaterThan", c.value.clone()),
                        FilterOp::GreaterThanOrEqual => ("greaterThanOrEqual", c.value.clone()),
                        FilterOp::LessThan => ("lessThan", c.value.clone()),
                        FilterOp::LessThanOrEqual => ("lessThanOrEqual", c.value.clone()),
                        FilterOp::Contains => ("equal", format!("*{}*", c.value)),
                        FilterOp::NotContains => ("notEqual", format!("*{}*", c.value)),
                        FilterOp::BeginsWith => ("equal", format!("{}*", c.value)),
                        FilterOp::EndsWith => ("equal", format!("*{}", c.value)),
                    };
                    format!(r#"<customFilter operator="{op}" val="{}"/>"#, esc(&val))
                })
                .collect();
            inner.push_str(&format!("<customFilters{}>{items}</customFilters>", if cf.and && cf.conditions.len() > 1 { r#" and="1""# } else { "" }));
        }
        if !inner.is_empty() {
            cols.push_str(&format!(r#"<filterColumn colId="{id}">{inner}</filterColumn>"#));
        }
    }
    let sort = crate::sort_state::xml(f, dxfs);
    format!(r#"<autoFilter ref="{}">{cols}{sort}</autoFilter>"#, a1(f.range))
}

fn validations_xml(vs: &[Validation]) -> String {
    let items: String = vs
        .iter()
        .map(|v| {
            let kind = match v.kind {
                ValidationKind::Any => "none",
                ValidationKind::WholeNumber => "whole",
                ValidationKind::Decimal => "decimal",
                ValidationKind::List => "list",
                ValidationKind::Date => "date",
                ValidationKind::Time => "time",
                ValidationKind::TextLength => "textLength",
                ValidationKind::Custom => "custom",
            };
            let op = match v.op {
                ValidationOp::Between => "between",
                ValidationOp::NotBetween => "notBetween",
                ValidationOp::Equal => "equal",
                ValidationOp::NotEqual => "notEqual",
                ValidationOp::GreaterThan => "greaterThan",
                ValidationOp::LessThan => "lessThan",
                ValidationOp::GreaterThanOrEqual => "greaterThanOrEqual",
                ValidationOp::LessThanOrEqual => "lessThanOrEqual",
            };
            let style = match v.error_style {
                ErrorStyle::Stop => "stop",
                ErrorStyle::Warning => "warning",
                ErrorStyle::Information => "information",
            };
            let uses_op = !matches!(v.kind, ValidationKind::List | ValidationKind::Custom | ValidationKind::Any);
            let f2 = if uses_op && matches!(v.op, ValidationOp::Between | ValidationOp::NotBetween) && !v.formula2.is_empty() {
                format!("<formula2>{}</formula2>", esc(&v.formula2))
            } else {
                String::new()
            };
            let f1 = if v.formula1.is_empty() { String::new() } else { format!("<formula1>{}</formula1>", esc(&v.formula1)) };
            format!(
                r#"<dataValidation type="{kind}" errorStyle="{style}"{op_attr} allowBlank="{}" showDropDown="{}" showInputMessage="{}" showErrorMessage="{}" errorTitle="{}" error="{}" promptTitle="{}" prompt="{}" sqref="{}">{f1}{f2}</dataValidation>"#,
                v.allow_blank as u8,
                // In xlsx showDropDown="1" *hides* the in-cell arrow.
                (!v.in_cell_dropdown) as u8,
                v.show_input as u8,
                v.show_error as u8,
                esc(&v.error_title),
                esc(&v.error_message),
                esc(&v.input_title),
                esc(&v.input_message),
                esc(&v.range),
                op_attr = if uses_op { format!(r#" operator="{op}""#) } else { String::new() },
            )
        })
        .collect();
    format!(r#"<dataValidations count="{}">{items}</dataValidations>"#, vs.len())
}

fn zerr<T>(r: std::result::Result<T, zip::result::ZipError>) -> Result<T> {
    r.map_err(|e| CellxError::Xlsx(e.to_string()))
}

/// Where the worksheet's own `<extLst>` starts (its last child), if it has one —
/// not an extLst inside a rule or a custom view.
fn top_ext_start(xml: &str) -> Option<usize> {
    let end = xml.rfind("</worksheet>")?;
    if !xml[..end].trim_end().ends_with("</extLst>") {
        return None;
    }
    let close = xml[..end].rfind("</extLst>")?;
    let mut depth = 1;
    let mut at = close;
    while depth > 0 {
        let open = xml[..at].rfind("<extLst")?;
        let inner_close = xml[..at].rfind("</extLst>");
        match inner_close {
            Some(c) if c > open => {
                depth += 1;
                at = c;
            }
            _ => {
                depth -= 1;
                at = open;
            }
        }
    }
    Some(at)
}

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        // A line break or tab in an attribute is read back as a space otherwise.
        .replace('\n', "&#10;")
        .replace('\r', "&#13;")
        .replace('\t', "&#9;")
}

pub(crate) fn sheet_ref(sheet: &str) -> String {
    if sheet.chars().all(|c| c.is_alphanumeric() || c == '_') && !sheet.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        sheet.to_string()
    } else {
        format!("'{}'", sheet.replace('\'', "''"))
    }
}

pub(crate) fn abs_range(sheet: &str, (a, b): ((i32, i32), (i32, i32))) -> String {
    let cell = |(r, c): (i32, i32)| format!("${}${}", column_name(c), r);
    if a == b {
        format!("{}!{}", sheet_ref(sheet), cell(a))
    } else {
        format!("{}!{}:{}", sheet_ref(sheet), cell(a), cell(b))
    }
}

/// What the workbook part gets besides its sheets.
#[derive(Default)]
pub struct BookParts {
    /// What the opened file said that CellX has no place for.
    pub(crate) kept: std::sync::Arc<crate::keep::Kept>,
    /// The sheet the file opens on.
    pub active: u32,
    /// The formats the colour filters of the sheets and views name.
    pub color_dxfs: crate::color_filter::ColorDxfs,
    /// `<workbookProtection>`.
    pub protection: String,
    /// `<customWorkbookViews>`.
    pub views: String,
    /// More `<definedName>`s: the custom views' print areas, print titles and
    /// hidden rows and columns (`Z_<guid>_.wvu.PrintArea` and the like).
    pub names: String,
    /// Pivot cache definitions, in the order the tables refer to them.
    pub pivot_caches: Vec<String>,
    /// Links to other workbooks (`[1]Sheet1!A1`), as read: the part and its relationships.
    pub external_links: Vec<ExternalLinkPart>,
    /// Power Query parts kept from the opened file (DataMashup, connections, query tables).
    pub power_query: crate::powerquery::PowerQueryParts,
    /// `xl/persons/person.xml`: who the threaded comments are by.
    pub persons: Option<String>,
    /// (name, `localSheetId`) of the defined names to mark hidden.
    pub hidden_names: Vec<(String, Option<usize>)>,
}

/// An `xl/externalLinks/externalLinkN.xml` part kept from the opened file.
#[derive(Clone, Debug, Default)]
pub struct ExternalLinkPart {
    pub xml: Vec<u8>,
    pub rels: Option<Vec<u8>>,
}

/// The external link parts of an xlsx, in the order of `<externalReferences>`
/// (the first is `[1]`).
pub fn read_external_links(xlsx: &[u8]) -> Vec<ExternalLinkPart> {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(xlsx)) else { return Vec::new() };
    let Some(wb) = read_part(&mut zip, "xl/workbook.xml") else { return Vec::new() };
    let Ok(doc) = roxmltree::Document::parse(&wb) else { return Vec::new() };
    let rels = rels_of(&mut zip, "xl/workbook.xml");
    let mut out = Vec::new();
    for n in doc.descendants().filter(|n| n.has_tag_name("externalReference")) {
        let Some(id) = n.attribute((R_NS, "id")) else { continue };
        let Some((_, target)) = rels.get(id) else { continue };
        let Some(xml) = read_part_bytes(&mut zip, target) else { continue };
        let (dir, file) = target.rsplit_once('/').unwrap_or(("", target));
        let rels = read_part_bytes(&mut zip, &format!("{dir}/_rels/{file}.rels"));
        out.push(ExternalLinkPart { xml, rels });
    }
    out
}

/// The values the links kept (`sheetDataSet`), for formulas that read other
/// workbooks (`[1]Sheet1!A1`). The book list stays in link order, so `[n]` is
/// the n-th whatever a part holds.
pub fn external_books(links: &[ExternalLinkPart]) -> Vec<ironcalc_base::ExternalBook> {
    links.iter().map(external_book).collect()
}

fn external_book(link: &ExternalLinkPart) -> ironcalc_base::ExternalBook {
    use ironcalc_base::{ExternalBook, ExternalSheet, ExternalValue};
    let mut out = ExternalBook::default();
    let Ok(text) = std::str::from_utf8(&link.xml) else { return out };
    let Ok(doc) = roxmltree::Document::parse(text) else { return out };
    let Some(book) = doc.descendants().find(|n| n.has_tag_name("externalBook")) else { return out };
    if let (Some(id), Some(rels)) = (book.attribute((R_NS, "id")), link.rels.as_deref()) {
        if let Some(rels) = std::str::from_utf8(rels).ok().and_then(|t| roxmltree::Document::parse(t).ok()) {
            if let Some(target) = rels
                .descendants()
                .find(|n| n.has_tag_name("Relationship") && n.attribute("Id") == Some(id))
                .and_then(|n| n.attribute("Target"))
            {
                out.target = target.to_string();
            }
        }
    }
    if let Some(names) = child(book, "sheetNames") {
        out.sheets = names
            .children()
            .filter(|n| n.has_tag_name("sheetName"))
            .map(|n| ExternalSheet { name: n.attribute("val").unwrap_or("").to_string(), cells: None })
            .collect();
    }
    if let Some(names) = child(book, "definedNames") {
        out.names = names
            .children()
            .filter(|n| n.has_tag_name("definedName"))
            .filter_map(|n| {
                Some(ironcalc_base::ExternalName {
                    name: n.attribute("name")?.to_string(),
                    sheet: n.attribute("sheetId").and_then(|v| v.parse().ok()),
                    refers_to: n.attribute("refersTo").unwrap_or("").to_string(),
                })
            })
            .collect();
    }
    let Some(data) = child(book, "sheetDataSet") else { return out };
    for sheet in data.children().filter(|n| n.has_tag_name("sheetData")) {
        let Some(index) = sheet.attribute("sheetId").and_then(|v| v.parse::<usize>().ok()) else { continue };
        if index >= out.sheets.len() || sheet.attribute("refreshError").is_some_and(|v| v == "1" || v == "true") {
            continue;
        }
        let mut cells = HashMap::new();
        for cell in sheet.descendants().filter(|n| n.has_tag_name("cell")) {
            let Some((row, column)) = cell.attribute("r").and_then(parse_a1) else { continue };
            let Some(v) = child(cell, "v").map(|v| v.text().unwrap_or("")) else { continue };
            let value = match cell.attribute("t").unwrap_or("n") {
                "b" => ExternalValue::Boolean(v == "1" || v.eq_ignore_ascii_case("true")),
                "e" => match ironcalc_base::external_error_from_text(v) {
                    Some(e) => ExternalValue::Error(e),
                    None => ExternalValue::String(v.to_string()),
                },
                "s" | "str" | "inlineStr" => ExternalValue::String(v.to_string()),
                _ => match v.trim().parse::<f64>() {
                    Ok(n) => ExternalValue::Number(n),
                    Err(_) => ExternalValue::String(v.to_string()),
                },
            };
            cells.insert((row, column), value);
        }
        out.sheets[index].cells = Some(cells);
    }
    out
}

fn child<'a, 'i>(n: roxmltree::Node<'a, 'i>, tag: &str) -> Option<roxmltree::Node<'a, 'i>> {
    n.children().find(|c| c.has_tag_name(tag))
}

/// `B12` → (12, 2).
fn parse_a1(r: &str) -> Option<(i32, i32)> {
    let split = r.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = r.split_at(split);
    if letters.is_empty() || !letters.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let column = letters.bytes().fold(0i32, |acc, b| acc * 26 + (b.to_ascii_uppercase() - b'A' + 1) as i32);
    let row = digits.parse().ok()?;
    Some((row, column))
}

pub(crate) fn workbook_xml(xlsx: &[u8]) -> Option<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(xlsx)).ok()?;
    read_part(&mut zip, "xl/workbook.xml")
}

/// Adds memos and charts (`parts[i]` belongs to sheet i+1) to an xlsx made by IronCalc.
pub fn add_extras(xlsx: &[u8], parts: &[SheetParts], sheet_names: &[String]) -> Result<Vec<u8>> {
    add_extras_with(xlsx, parts, sheet_names, &BookParts::default())
}

pub fn add_extras_with(xlsx: &[u8], parts: &[SheetParts], sheet_names: &[String], book: &BookParts) -> Result<Vec<u8>> {
    if parts.iter().all(SheetParts::is_empty)
        && book.protection.is_empty()
        && book.views.is_empty()
        && book.pivot_caches.is_empty()
        && book.external_links.is_empty()
        && book.power_query.is_empty()
        && book.persons.is_none()
        && book.color_dxfs.is_empty()
        && book.hidden_names.is_empty()
    {
        return Ok(xlsx.to_vec());
    }
    let mut zin = zerr(zip::ZipArchive::new(Cursor::new(xlsx)))?;
    // Only the parts that may change are read; the others are copied as they
    // are, still compressed, when the package is written again.
    let mut order: Vec<String> = Vec::new();
    for i in 0..zin.len() {
        let f = zerr(zin.by_index_raw(i))?;
        if !f.is_dir() {
            order.push(zerr(f.name())?.to_string());
        }
    }
    let sheets: std::collections::HashSet<String> = parts
        .iter()
        .enumerate()
        .filter(|(_, p)| !p.is_empty())
        .flat_map(|(i, _)| {
            [format!("xl/worksheets/sheet{}.xml", i + 1), format!("xl/worksheets/_rels/sheet{}.xml.rels", i + 1)]
        })
        .collect();
    let wanted = |name: &str| {
        name == "[Content_Types].xml" || name == "xl/workbook.xml" || name == "xl/_rels/workbook.xml.rels" || sheets.contains(name)
            || (name == "xl/styles.xml" && !book.color_dxfs.is_empty())
    };
    let mut map: HashMap<String, Vec<u8>> = HashMap::new();
    for name in order.iter().filter(|n| wanted(n)) {
        let mut f = zerr(zin.by_name(name))?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf)?;
        map.insert(name.clone(), buf);
    }
    let loaded: std::collections::HashSet<String> = map.keys().cloned().collect();
    let mut changed: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut put = |map: &mut HashMap<String, Vec<u8>>, order: &mut Vec<String>, name: String, data: Vec<u8>| {
        if !order.contains(&name) {
            order.push(name.clone());
        }
        changed.insert(name.clone());
        map.insert(name, data);
    };

    let mut overrides = String::new();
    let mut chart_no = 0;
    let mut drawing_no = 0;
    let mut memo_no = 0;
    let mut thread_no = 0;
    let mut table_no = 0;
    let mut query_table_no = 0;
    let mut image_no = 0;
    let mut media_types: Vec<&'static str> = Vec::new();
    // Table ids as written, for slicer caches; and the caches to write.
    let mut table_ids: HashMap<String, usize> = HashMap::new();
    let mut caches: Vec<&SlicerXml> = Vec::new();
    let mut slicer_no = 0;
    let mut pivot_no = 0;
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() {
            continue;
        }
        let sheet_path = format!("xl/worksheets/sheet{}.xml", i + 1);
        let rels_path = format!("xl/worksheets/_rels/sheet{}.xml.rels", i + 1);
        let Some(sheet_xml) = map.get(&sheet_path).map(|b| String::from_utf8_lossy(b).to_string()) else {
            continue;
        };
        let mut rels = Vec::new();
        let mut tags = String::new();

        for (cache, table) in &p.pivots {
            pivot_no += 1;
            put(&mut map, &mut order, format!("xl/pivotTables/pivotTable{pivot_no}.xml"), table.clone().into_bytes());
            put(
                &mut map,
                &mut order,
                format!("xl/pivotTables/_rels/pivotTable{pivot_no}.xml.rels"),
                relationships(&[format!(
                    r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotCacheDefinition" Target="../pivotCache/pivotCacheDefinition{}.xml"/>"#,
                    cache + 1
                )])
                .into_bytes(),
            );
            overrides.push_str(&format!(
                r#"<Override PartName="/xl/pivotTables/pivotTable{pivot_no}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.pivotTable+xml"/>"#
            ));
            rels.push(format!(
                r#"<Relationship Id="rIdCxPivot{pivot_no}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotTable" Target="../pivotTables/pivotTable{pivot_no}.xml"/>"#
            ));
        }
        let mut ext = p.ext.clone();
        // Table slicers (Excel 2013) and pivot table slicers (Excel 2010) are
        // listed in separate slicer parts, each in its own worksheet extension.
        for pivot_kind in [false, true] {
            let group: Vec<&SlicerXml> = p.slicers.iter().filter(|x| x.pivot.is_some() == pivot_kind).collect();
            if group.is_empty() {
                continue;
            }
            slicer_no += 1;
            let rid = if pivot_kind { "rIdCxSlicerPivot" } else { "rIdCxSlicer" };
            let items: String = group
                .iter()
                .map(|x| {
                    format!(
                        r#"<slicer name="{}" cache="{}" caption="{}"{} rowHeight="241300"/>"#,
                        esc(&x.name),
                        esc(&x.cache),
                        esc(&x.caption),
                        if x.columns > 1 { format!(r#" columnCount="{}""#, x.columns) } else { String::new() }
                    )
                })
                .collect();
            put(
                &mut map,
                &mut order,
                format!("xl/slicers/slicer{slicer_no}.xml"),
                format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><slicers xmlns="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="x" xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{items}</slicers>"#).into_bytes(),
            );
            overrides.push_str(&format!(r#"<Override PartName="/xl/slicers/slicer{slicer_no}.xml" ContentType="application/vnd.ms-excel.slicer+xml"/>"#));
            rels.push(format!(
                r#"<Relationship Id="{rid}" Type="http://schemas.microsoft.com/office/2007/relationships/slicer" Target="../slicers/slicer{slicer_no}.xml"/>"#
            ));
            if pivot_kind {
                ext.push_str(r#"<ext uri="{A8765BA9-456A-4dab-B4F3-ACF838C121DE}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:slicerList><x14:slicer r:id="rIdCxSlicerPivot"/></x14:slicerList></ext>"#);
            } else {
                ext.push_str(r#"<ext uri="{3A4CF648-6AED-40f4-86FF-DC5316D8AED3}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:slicerList xmlns:x15="http://schemas.microsoft.com/office/spreadsheetml/2010/11/main"><x14:slicer r:id="rIdCxSlicer"/></x14:slicerList></ext>"#);
            }
            caches.extend(group);
        }

        if !p.charts.is_empty() || !p.pictures.is_empty() || !p.shapes.is_empty() || !p.slicers.is_empty() {
            drawing_no += 1;
            let mut anchors = String::new();
            let mut drels = Vec::new();
            for (k, pic) in p.pictures.iter().enumerate() {
                image_no += 1;
                let rid = format!("rIdPic{}", k + 1);
                let media = format!("xl/media/cellx_image{image_no}.{}", pic.ext);
                drels.push(format!(
                    r#"<Relationship Id="{rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/cellx_image{image_no}.{}"/>"#,
                    pic.ext
                ));
                anchors.push_str(&picture_anchor_xml(pic, 1000 + k as u32, &rid));
                put(&mut map, &mut order, media, pic.data.as_ref().clone());
                if !media_types.contains(&pic.ext) {
                    media_types.push(pic.ext);
                }
            }
            for (k, x) in p.slicers.iter().enumerate() {
                let m = |tag: &str, k: &Marker| {
                    format!(
                        "<xdr:{tag}><xdr:col>{}</xdr:col><xdr:colOff>{}</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>{}</xdr:rowOff></xdr:{tag}>",
                        k.col, k.col_off, k.row, k.row_off
                    )
                };
                // Pivot table slicers came with Excel 2010, table slicers with 2013.
                let (choice, note) = if x.pivot.is_some() {
                    (r#"<mc:Choice xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" Requires="a14">"#, "이 도형은 피벗 테이블 슬라이서를 나타냅니다. 피벗 테이블 슬라이서는 Excel 2010 이상에서 지원됩니다.")
                } else {
                    (r#"<mc:Choice xmlns:sle15="http://schemas.microsoft.com/office/drawing/2012/slicer" Requires="sle15">"#, "이 도형은 테이블 슬라이서를 나타냅니다. 테이블 슬라이서는 Excel 2013 이상에서 지원됩니다.")
                };
                anchors.push_str(&format!(
                    r#"<xdr:twoCellAnchor editAs="oneCell">{}{}<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">{choice}<xdr:graphicFrame macro=""><xdr:nvGraphicFramePr><xdr:cNvPr id="{}" name="{}"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/drawing/2010/slicer"><sle:slicer xmlns:sle="http://schemas.microsoft.com/office/drawing/2010/slicer" name="{}"/></a:graphicData></a:graphic></xdr:graphicFrame></mc:Choice><mc:Fallback><xdr:sp macro="" textlink=""><xdr:nvSpPr><xdr:cNvPr id="0" name=""/><xdr:cNvSpPr><a:spLocks noTextEdit="1"/></xdr:cNvSpPr></xdr:nvSpPr><xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:prstClr val="white"/></a:solidFill><a:ln w="1"><a:solidFill><a:prstClr val="green"/></a:solidFill></a:ln></xdr:spPr><xdr:txBody><a:bodyPr vertOverflow="clip" horzOverflow="clip"/><a:lstStyle/><a:p><a:r><a:rPr lang="ko-KR" sz="1100"/><a:t>{note}</a:t></a:r></a:p></xdr:txBody></xdr:sp></mc:Fallback></mc:AlternateContent>{}</xdr:twoCellAnchor>"#,
                    m("from", &x.from),
                    m("to", &x.to),
                    3000 + k,
                    esc(&x.name),
                    esc(&x.name),
                    x.cx,
                    x.cy,
                    client_data(x.no_print)
                ));
            }
            for (k, sh) in p.shapes.iter().enumerate() {
                let m = |tag: &str, k: &Marker| {
                    format!(
                        "<xdr:{tag}><xdr:col>{}</xdr:col><xdr:colOff>{}</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>{}</xdr:rowOff></xdr:{tag}>",
                        k.col, k.col_off, k.row, k.row_off
                    )
                };
                let sp = sh.sp.replacen(r#"cNvPr id="0""#, &format!(r#"cNvPr id="{}""#, 2000 + k), 1);
                anchors.push_str(&format!(r#"<xdr:twoCellAnchor>{}{}{sp}{}</xdr:twoCellAnchor>"#, m("from", &sh.from), m("to", &sh.to), client_data(sh.no_print)));
            }
            for (k, ch) in p.charts.iter().enumerate() {
                chart_no += 1;
                let rid = format!("rId{}", k + 1);
                drels.push(format!(
                    r#"<Relationship Id="{rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart{chart_no}.xml"/>"#
                ));
                anchors.push_str(&anchor_xml(ch, k as u32 + 2, &rid));
                match &ch.original {
                    Some((xml, file)) => {
                        put(&mut map, &mut order, format!("xl/charts/chart{chart_no}.xml"), xml.clone().into_bytes());
                        let mut files = Vec::new();
                        related_files(&file.parts, &format!("chart{chart_no}.xml"), &format!("cellx_c{chart_no}"), &mut files);
                        for (name, bytes, content_type) in files {
                            if let Some(t) = content_type {
                                overrides.push_str(&format!(r#"<Override PartName="/xl/charts/{name}" ContentType="{}"/>"#, esc(&t)));
                            }
                            put(&mut map, &mut order, format!("xl/charts/{name}"), bytes);
                        }
                    }
                    None => put(&mut map, &mut order, format!("xl/charts/chart{chart_no}.xml"), chart_xml(ch).into_bytes()),
                }
                overrides.push_str(&format!(
                    r#"<Override PartName="/xl/charts/chart{chart_no}.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>"#
                ));
            }
            let drawing = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">{anchors}</xdr:wsDr>"#
            );
            put(&mut map, &mut order, format!("xl/drawings/drawing{drawing_no}.xml"), drawing.into_bytes());
            put(
                &mut map,
                &mut order,
                format!("xl/drawings/_rels/drawing{drawing_no}.xml.rels"),
                relationships(&drels).into_bytes(),
            );
            overrides.push_str(&format!(
                r#"<Override PartName="/xl/drawings/drawing{drawing_no}.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/>"#
            ));
            rels.push(format!(
                r#"<Relationship Id="rIdCxDrawing" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing{drawing_no}.xml"/>"#
            ));
            tags.push_str(r#"<drawing r:id="rIdCxDrawing"/>"#);
        }

        if !p.memos.is_empty() {
            memo_no += 1;
            put(&mut map, &mut order, format!("xl/comments{memo_no}.xml"), comments_xml(&p.memos).into_bytes());
            put(
                &mut map,
                &mut order,
                format!("xl/drawings/vmlDrawing{memo_no}.vml"),
                vml_xml(&p.memos, memo_no).into_bytes(),
            );
            overrides.push_str(&format!(
                r#"<Override PartName="/xl/comments{memo_no}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml"/>"#
            ));
            rels.push(format!(
                r#"<Relationship Id="rIdCxComments" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="../comments{memo_no}.xml"/>"#
            ));
            rels.push(format!(
                r#"<Relationship Id="rIdCxVml" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/vmlDrawing" Target="../drawings/vmlDrawing{memo_no}.vml"/>"#
            ));
            tags.push_str(r#"<legacyDrawing r:id="rIdCxVml"/>"#);
        }

        if let Some(threads) = &p.threads {
            thread_no += 1;
            put(&mut map, &mut order, format!("xl/threadedComments/threadedComment{thread_no}.xml"), threads.clone().into_bytes());
            overrides.push_str(&format!(
                r#"<Override PartName="/xl/threadedComments/threadedComment{thread_no}.xml" ContentType="{}"/>"#,
                crate::threads::THREAD_TYPE
            ));
            rels.push(format!(
                r#"<Relationship Id="rIdCxThreads" Type="{}" Target="../threadedComments/threadedComment{thread_no}.xml"/>"#,
                crate::threads::THREAD_REL
            ));
        }

        let mut sheet_xml = patch_rows(&sheet_xml, &p.outline_rows, &p.hidden_rows);
        // 데이터 표: the formula goes in the first result cell, before its value.
        for (cell, f) in &p.data_tables {
            let key = format!("<c r=\"{cell}\"");
            let Some(i) = sheet_xml.find(&key) else { continue };
            let Some(e) = sheet_xml[i..].find('>') else { continue };
            let end = i + e;
            if sheet_xml[..end].ends_with('/') {
                sheet_xml.replace_range(end - 1..end + 1, &format!(">{f}</c>"));
            } else {
                sheet_xml.insert_str(end + 1, f);
            }
        }
        if !p.scenarios.is_empty() {
            // After sheetData and its protection, before autoFilter and the rest.
            let from = sheet_xml.find("</sheetData>").or_else(|| sheet_xml.find("<sheetData/>")).unwrap_or(0);
            let at = ["<autoFilter", "<sortState", "<dataConsolidate", "<customSheetViews", "<mergeCells", "<phoneticPr", "<conditionalFormatting", "<dataValidations", "<hyperlinks", "<printOptions", "<pageMargins", "<pageSetup", "<headerFooter", "<rowBreaks", "<colBreaks", "<drawing", "<legacyDrawing", "<tableParts", "<extLst", "</worksheet>"]
                .iter()
                .filter_map(|t| sheet_xml[from..].find(t).map(|i| from + i))
                .min()
                .unwrap_or(sheet_xml.len());
            let at = match sheet_xml[from..at].rfind("</protectedRanges>") {
                Some(k) => from + k + "</protectedRanges>".len(),
                None => at,
            };
            sheet_xml.insert_str(at, &p.scenarios);
        }
        if !p.views.is_empty() {
            let from = sheet_xml.find("</sheetData>").or_else(|| sheet_xml.find("<sheetData/>")).unwrap_or(0);
            let at = ["<mergeCells", "<phoneticPr", "<conditionalFormatting", "<dataValidations", "<hyperlinks", "<printOptions", "<pageMargins", "<pageSetup", "<headerFooter", "<rowBreaks", "<colBreaks", "<drawing", "<legacyDrawing", "<tableParts", "<extLst", "</worksheet>"]
                .iter()
                .filter_map(|t| sheet_xml[from..].find(t).map(|i| from + i))
                .min()
                .unwrap_or(sheet_xml.len());
            sheet_xml.insert_str(at, &p.views);
        }
        sheet_xml = patch_cols(&sheet_xml, &p.cols, &p.outline_cols);
        if let (Some(view), Some(at)) = (p.view, sheet_xml.find("<sheetView ")) {
            sheet_xml.insert_str(at + "<sheetView".len(), &crate::page_view::view_attributes(view));
        }
        if !p.outline_rows.is_empty() || !p.outline_cols.is_empty() {
            let lr = p.outline_rows.iter().map(|x| x.1).max().unwrap_or(0);
            let lc = p.outline_cols.iter().map(|x| x.1).max().unwrap_or(0);
            if !sheet_xml.contains("<sheetFormatPr") {
                if let Some(at) = sheet_xml.find("<cols>").or_else(|| sheet_xml.find("<sheetData")) {
                    sheet_xml.insert_str(at, &format!(r#"<sheetFormatPr defaultRowHeight="16.5" outlineLevelRow="{lr}" outlineLevelCol="{lc}"/>"#));
                }
            }
        }
        let fit = p.page.as_ref().is_some_and(|pg| pg.fit != FitMode::None);
        let tab = match &p.tab_color {
            Some(ironcalc_base::types::Color::Rgb(rgb)) => format!(r#"<tabColor rgb="FF{}"/>"#, rgb.trim_start_matches('#').to_uppercase()),
            Some(ironcalc_base::types::Color::Theme(t, tint)) => format!(r#"<tabColor theme="{t}" tint="{tint}"/>"#),
            _ => String::new(),
        };
        if (fit || !tab.is_empty()) && !sheet_xml.contains("<sheetPr") {
            if let Some(at) = sheet_xml.find("<dimension").or_else(|| sheet_xml.find("<sheetViews")) {
                let fit_xml = if fit { r#"<pageSetUpPr fitToPage="1"/>"# } else { "" };
                sheet_xml.insert_str(at, &format!("<sheetPr>{tab}{fit_xml}</sheetPr>"));
            }
        }
        let after_data = |xml: &String| {
            xml.find("</sheetData>")
                .map(|i| i + "</sheetData>".len())
                .or_else(|| xml.find("<sheetData/>").map(|i| i + "<sheetData/>".len()))
        };
        if let Some(pr) = &p.protection {
            let xml = protection_xml(pr, &p.unlocked);
            if let Some(at) = after_data(&sheet_xml) {
                sheet_xml.insert_str(at, &xml);
            }
        }
        let mut table_tags = String::new();
        for (k, t) in p.tables.iter().enumerate() {
            table_no += 1;
            table_ids.insert(t.table.name.to_lowercase(), table_no);
            let cols: Vec<(u32, &str)> = t.table.columns.iter().map(|c| (c.id, c.name.as_str())).collect();
            let qt = book.power_query.query_table_for(&t.table.name, &cols);
            put(&mut map, &mut order, format!("xl/tables/table{table_no}.xml"), table_xml(table_no, t, &book.color_dxfs, qt).into_bytes());
            overrides.push_str(&format!(
                r#"<Override PartName="/xl/tables/table{table_no}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.table+xml"/>"#
            ));
            if let Some(qt) = qt {
                query_table_no += 1;
                let q = query_table_no;
                put(&mut map, &mut order, format!("xl/queryTables/queryTable{q}.xml"), qt.xml.clone());
                put(
                    &mut map,
                    &mut order,
                    format!("xl/tables/_rels/table{table_no}.xml.rels"),
                    relationships(&[format!(
                        r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/queryTable" Target="../queryTables/queryTable{q}.xml"/>"#
                    )])
                    .into_bytes(),
                );
                overrides.push_str(&format!(
                    r#"<Override PartName="/xl/queryTables/queryTable{q}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.queryTable+xml"/>"#
                ));
            }
            rels.push(format!(
                r#"<Relationship Id="rIdCxTable{k}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/table" Target="../tables/table{table_no}.xml"/>"#
            ));
            table_tags.push_str(&format!(r#"<tablePart r:id="rIdCxTable{k}"/>"#));
        }
        let page_tags = p.page.as_ref().map(page_xml).unwrap_or_default();
        let tags = format!(
            // After pageSetup and the breaks, before the drawing and table parts.
            "{page_tags}{}{tags}{}",
            p.ignored_errors,
            if table_tags.is_empty() { String::new() } else { format!(r#"<tableParts count="{}">{table_tags}</tableParts>"#, p.tables.len()) }
        );
        // autoFilter comes right after sheetData (and its protection), dataValidations before hyperlinks.
        if let Some(f) = &p.filter {
            let xml = auto_filter_xml(f, &book.color_dxfs);
            let at = sheet_xml
                .find("<mergeCells")
                .or_else(|| after_data(&sheet_xml).map(|i| {
                    // After sheetProtection/protectedRanges when present.
                    let rest = &sheet_xml[i..];
                    let mut j = i;
                    for tag in ["</protectedRanges>", "</scenarios>"] {
                        if let Some(k) = rest.find(tag) {
                            j = i + k + tag.len();
                        }
                    }
                    if j == i {
                        if let Some(k) = rest.find("<sheetProtection") {
                            j = i + k + rest[k..].find("/>").map(|x| x + 2).unwrap_or(0);
                        }
                    }
                    j
                }));
            if let Some(at) = at {
                sheet_xml.insert_str(at, &xml);
            }
        }
        if !p.validations.is_empty() {
            let xml = validations_xml(&p.validations);
            let at = sheet_xml
                .find("<hyperlinks")
                .or_else(|| top_ext_start(&sheet_xml))
                .or_else(|| sheet_xml.rfind("</worksheet>"))
                .unwrap_or(sheet_xml.len());
            sheet_xml.insert_str(at, &xml);
        }
        // drawing and legacyDrawing come before extLst in a worksheet.
        let at = top_ext_start(&sheet_xml)
            .or_else(|| sheet_xml.rfind("</worksheet>"))
            .unwrap_or(sheet_xml.len());
        let mut new_sheet = format!("{}{}{}", &sheet_xml[..at], tags, &sheet_xml[at..]);
        if !ext.is_empty() {
            // The worksheet's own extLst is its last element.
            let end = new_sheet.rfind("</worksheet>").unwrap_or(new_sheet.len());
            if new_sheet[..end].trim_end().ends_with("</extLst>") {
                let at = new_sheet[..end].rfind("</extLst>").unwrap_or(end);
                new_sheet.insert_str(at, &ext);
            } else {
                new_sheet.insert_str(end, &format!("<extLst>{ext}</extLst>"));
            }
        }
        if let Some(kept) = book.kept.sheet(i as u32) {
            new_sheet = kept.patch(new_sheet, book.kept.selected(i as u32, book.active));
        }
        put(&mut map, &mut order, sheet_path, new_sheet.into_bytes());

        if rels.is_empty() {
            continue;
        }
        let new_rels = match map.get(&rels_path) {
            Some(old) => {
                let old = String::from_utf8_lossy(old).to_string();
                let at = old.rfind("</Relationships>").unwrap_or(old.len());
                format!("{}{}{}", &old[..at], rels.join(""), &old[at..])
            }
            None => relationships(&rels),
        };
        put(&mut map, &mut order, rels_path, new_rels.into_bytes());
    }

    if !book.color_dxfs.is_empty() {
        let styles = map.get("xl/styles.xml").map(|b| String::from_utf8_lossy(b).to_string()).unwrap_or_default();
        put(&mut map, &mut order, "xl/styles.xml".into(), book.color_dxfs.add_to(&styles)?.into_bytes());
    }

    // Excel and LibreOffice keep the AutoFilter range in a hidden name as well.
    let filter_names: String = parts
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.filter.as_ref().map(|f| (i, f)))
        .filter_map(|(i, f)| {
            let names = sheet_names.get(i)?;
            let r = f.range;
            Some(format!(
                r#"<definedName name="_xlnm._FilterDatabase" localSheetId="{i}" hidden="1">{}!${}${}:${}${}</definedName>"#,
                esc(&sheet_ref(names)),
                column_name(r.c0),
                r.r0,
                column_name(r.c1),
                r.r1
            ))
        })
        .collect();
    let title_names: String = parts
        .iter()
        .enumerate()
        .filter_map(|(i, p)| {
            let pg = p.page.as_ref()?;
            let text = print_titles_text(&sheet_ref(sheet_names.get(i)?), pg.title_rows, pg.title_cols)?;
            Some(format!(r#"<definedName name="_xlnm.Print_Titles" localSheetId="{i}">{}</definedName>"#, esc(&text)))
        })
        .collect();
    let area_names: String = parts
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.page.as_ref().and_then(|pg| Some((i, pg.print_area?, &pg.more_print_areas))))
        .filter_map(|(i, first, more)| {
            let n = esc(&sheet_ref(sheet_names.get(i)?));
            let areas: Vec<String> = std::iter::once(&first)
                .chain(more)
                .map(|r| format!("{n}!${}${}:${}${}", column_name(r.c0), r.r0, column_name(r.c1), r.r1))
                .collect();
            Some(format!(r#"<definedName name="_xlnm.Print_Area" localSheetId="{i}">{}</definedName>"#, areas.join(",")))
        })
        .collect();
    // Slicer caches: one part each, named in the workbook, listed in its extLst.
    let mut slicer_names = String::new();
    let mut cache_refs = String::new();
    // Pivot table slicer caches are Excel 2010's, listed in their own extension.
    let mut pivot_cache_refs = String::new();
    let mut wb_rels_new = String::new();
    for (k, x) in caches.iter().enumerate() {
        let n = k + 1;
        let head = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><slicerCacheDefinition xmlns="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="x" xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main" name="{}" sourceName="{}">"#,
            esc(&x.cache),
            esc(&x.column)
        );
        let xml = match &x.pivot {
            Some(pv) => {
                let tables: String = pv.tables.iter().map(|(tab, name)| format!(r#"<pivotTable tabId="{tab}" name="{}"/>"#, esc(name))).collect();
                let items: String =
                    pv.items.iter().enumerate().map(|(i, sel)| if *sel { format!(r#"<i x="{i}" s="1"/>"#) } else { format!(r#"<i x="{i}"/>"#) }).collect();
                format!(
                    r#"{head}<pivotTables>{tables}</pivotTables><data><tabular pivotCacheId="{}"><items count="{}">{items}</items></tabular></data></slicerCacheDefinition>"#,
                    pv.cache_id,
                    pv.items.len()
                )
            }
            None => {
                let Some(table_id) = table_ids.get(&x.table.to_lowercase()) else { continue };
                format!(
                    r#"{head}<extLst><x:ext uri="{{2F2917AC-EB37-4324-AD4E-5DD8C200BD13}}" xmlns:x15="http://schemas.microsoft.com/office/spreadsheetml/2010/11/main"><x15:tableSlicerCache tableId="{table_id}" column="{}"/></x:ext></extLst></slicerCacheDefinition>"#,
                    x.column_id
                )
            }
        };
        put(&mut map, &mut order, format!("xl/slicerCaches/slicerCache{n}.xml"), xml.into_bytes());
        overrides.push_str(&format!(r#"<Override PartName="/xl/slicerCaches/slicerCache{n}.xml" ContentType="application/vnd.ms-excel.slicerCache+xml"/>"#));
        wb_rels_new.push_str(&format!(
            r#"<Relationship Id="rIdCxSlicerCache{n}" Type="http://schemas.microsoft.com/office/2007/relationships/slicerCache" Target="slicerCaches/slicerCache{n}.xml"/>"#
        ));
        let refs = if x.pivot.is_some() { &mut pivot_cache_refs } else { &mut cache_refs };
        refs.push_str(&format!(r#"<x14:slicerCache r:id="rIdCxSlicerCache{n}"/>"#));
        slicer_names.push_str(&format!(r#"<definedName name="{}">#N/A</definedName>"#, esc(&x.cache)));
    }
    let mut pivot_caches = String::new();
    for (k, cache) in book.pivot_caches.iter().enumerate() {
        let n = k + 1;
        put(&mut map, &mut order, format!("xl/pivotCache/pivotCacheDefinition{n}.xml"), cache.clone().into_bytes());
        overrides.push_str(&format!(
            r#"<Override PartName="/xl/pivotCache/pivotCacheDefinition{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.pivotCacheDefinition+xml"/>"#
        ));
        wb_rels_new.push_str(&format!(
            r#"<Relationship Id="rIdCxPc{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/pivotCacheDefinition" Target="pivotCache/pivotCacheDefinition{n}.xml"/>"#
        ));
        pivot_caches.push_str(&format!(r#"<pivotCache cacheId="{}" r:id="rIdCxPc{n}"/>"#, crate::pivotxml::CACHE_ID_BASE + k as u32));
    }
    let mut external_refs = String::new();
    for (k, link) in book.external_links.iter().enumerate() {
        let n = k + 1;
        put(&mut map, &mut order, format!("xl/externalLinks/externalLink{n}.xml"), link.xml.clone());
        if let Some(rels) = &link.rels {
            put(&mut map, &mut order, format!("xl/externalLinks/_rels/externalLink{n}.xml.rels"), rels.clone());
        }
        overrides.push_str(&format!(
            r#"<Override PartName="/xl/externalLinks/externalLink{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.externalLink+xml"/>"#
        ));
        wb_rels_new.push_str(&format!(
            r#"<Relationship Id="rIdCxExt{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/externalLink" Target="externalLinks/externalLink{n}.xml"/>"#
        ));
        external_refs.push_str(&format!(r#"<externalReference r:id="rIdCxExt{n}"/>"#));
    }
    if !book.power_query.is_empty() {
        let pq = crate::powerquery::preserve::book_output(&book.power_query, &order);
        for (name, data) in pq.parts {
            put(&mut map, &mut order, name, data);
        }
        overrides.push_str(&pq.overrides);
        wb_rels_new.push_str(&pq.workbook_rels);
    }
    if let Some(persons) = &book.persons {
        put(&mut map, &mut order, "xl/persons/person.xml".into(), persons.clone().into_bytes());
        overrides.push_str(&format!(r#"<Override PartName="/xl/persons/person.xml" ContentType="{}"/>"#, crate::threads::PERSON_TYPE));
        wb_rels_new.push_str(&format!(
            r#"<Relationship Id="rIdCxPersons" Type="{}" Target="persons/person.xml"/>"#,
            crate::threads::PERSON_REL
        ));
    }
    if !external_refs.is_empty() {
        if let Some(wb) = map.get("xl/workbook.xml") {
            let mut wb = String::from_utf8_lossy(wb).to_string();
            // After sheets (and functionGroups), before definedNames.
            if let Some(at) = wb.find("</sheets>") {
                wb.insert_str(at + "</sheets>".len(), &format!("<externalReferences>{external_refs}</externalReferences>"));
            }
            if !wb.contains("xmlns:r=") {
                wb = wb.replacen("<workbook ", r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" "#, 1);
            }
            put(&mut map, &mut order, "xl/workbook.xml".into(), wb.into_bytes());
        }
    }
    if !wb_rels_new.is_empty() {
        if let Some(r) = map.get("xl/_rels/workbook.xml.rels") {
            let mut r = String::from_utf8_lossy(r).to_string();
            let at = r.rfind("</Relationships>").unwrap_or(r.len());
            r.insert_str(at, &wb_rels_new);
            put(&mut map, &mut order, "xl/_rels/workbook.xml.rels".into(), r.into_bytes());
        }
    }
    if !book.hidden_names.is_empty() {
        if let Some(wb) = map.get("xl/workbook.xml") {
            let mut wb = String::from_utf8_lossy(wb).to_string();
            for (name, local) in &book.hidden_names {
                let local = local.map(|i| format!(r#" localSheetId="{i}""#)).unwrap_or_default();
                let start = format!(r#"<definedName name="{}"{local}"#, esc(name));
                wb = wb.replacen(&format!("{start}>"), &format!(r#"{start} hidden="1">"#), 1);
            }
            put(&mut map, &mut order, "xl/workbook.xml".into(), wb.into_bytes());
        }
    }
    let area_names = format!("{area_names}{slicer_names}");
    let title_names = format!("{title_names}{area_names}");
    let filter_names = format!("{filter_names}{title_names}{}", book.names);
    if !filter_names.is_empty() {
        if let Some(wb) = map.get("xl/workbook.xml") {
            let mut wb = String::from_utf8_lossy(wb).to_string();
            if let Some(at) = wb.find("</definedNames>") {
                wb.insert_str(at, &filter_names);
            } else if let Some(at) = wb.find("<calcPr").or_else(|| wb.find("</workbook>")) {
                wb.insert_str(at, &format!("<definedNames>{filter_names}</definedNames>"));
            }
            put(&mut map, &mut order, "xl/workbook.xml".into(), wb.into_bytes());
        }
    }
    if !book.protection.is_empty() || !book.views.is_empty() || !pivot_caches.is_empty() {
        if let Some(wb) = map.get("xl/workbook.xml") {
            let mut wb = String::from_utf8_lossy(wb).to_string();
            if !book.protection.is_empty() {
                // After fileVersion, fileSharing and workbookPr, before bookViews.
                if let Some(at) = wb.find("<bookViews").or_else(|| wb.find("<sheets")) {
                    wb.insert_str(at, &book.protection);
                }
            }
            if !book.views.is_empty() {
                // After calcPr and oleSize, before pivotCaches and the rest.
                let from = wb.find("<sheets").unwrap_or(0);
                let at = ["<pivotCaches", "<smartTagPr", "<smartTagTypes", "<webPublishing", "<fileRecoveryPr", "<webPublishObjects", "<extLst", "</workbook>"]
                    .iter()
                    .filter_map(|t| wb[from..].find(t).map(|i| from + i))
                    .min()
                    .unwrap_or(wb.len());
                wb.insert_str(at, &book.views);
            }
            if !pivot_caches.is_empty() {
                // pivotCaches come after customWorkbookViews.
                let from = wb.find("<sheets").unwrap_or(0);
                let at = ["<smartTagPr", "<smartTagTypes", "<webPublishing", "<fileRecoveryPr", "<webPublishObjects", "<extLst", "</workbook>"]
                    .iter()
                    .filter_map(|t| wb[from..].find(t).map(|i| from + i))
                    .min()
                    .unwrap_or(wb.len());
                wb.insert_str(at, &format!("<pivotCaches>{pivot_caches}</pivotCaches>"));
                if !wb.contains("xmlns:r=") {
                    wb = wb.replacen("<workbook ", r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" "#, 1);
                }
            }
            put(&mut map, &mut order, "xl/workbook.xml".into(), wb.into_bytes());
        }
    }
    if !cache_refs.is_empty() || !pivot_cache_refs.is_empty() {
        if let Some(wb) = map.get("xl/workbook.xml") {
            let mut wb = String::from_utf8_lossy(wb).to_string();
            let mut ext = String::new();
            if !pivot_cache_refs.is_empty() {
                ext.push_str(&format!(
                    r#"<ext uri="{{BBE1A952-AA13-448e-AADC-164F8A28A991}}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:slicerCaches>{pivot_cache_refs}</x14:slicerCaches></ext>"#
                ));
            }
            if !cache_refs.is_empty() {
                ext.push_str(&format!(
                    r#"<ext uri="{{46BE6895-7355-4a93-B00E-2C351335B9C9}}" xmlns:x15="http://schemas.microsoft.com/office/spreadsheetml/2010/11/main"><x15:slicerCaches xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main">{cache_refs}</x15:slicerCaches></ext>"#
                ));
            }
            let end = wb.rfind("</workbook>").unwrap_or(wb.len());
            if wb[..end].trim_end().ends_with("</extLst>") {
                let at = wb[..end].rfind("</extLst>").unwrap_or(end);
                wb.insert_str(at, &ext);
            } else {
                wb.insert_str(end, &format!("<extLst>{ext}</extLst>"));
            }
            if !wb.contains("xmlns:r=") {
                wb = wb.replacen("<workbook ", r#"<workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" "#, 1);
            }
            put(&mut map, &mut order, "xl/workbook.xml".into(), wb.into_bytes());
        }
    }

    if let Some(ct) = map.get("[Content_Types].xml") {
        let mut ct = String::from_utf8_lossy(ct).to_string();
        for ext in &media_types {
            let mime = if *ext == "jpeg" { "image/jpeg".to_string() } else { format!("image/{ext}") };
            if !ct.contains(&format!("Extension=\"{ext}\"")) {
                overrides.insert_str(0, &format!(r#"<Default Extension="{ext}" ContentType="{mime}"/>"#));
            }
        }
        if memo_no > 0 && !ct.contains("Extension=\"vml\"") {
            overrides.insert_str(
                0,
                r#"<Default Extension="vml" ContentType="application/vnd.openxmlformats-officedocument.vmlDrawing"/>"#,
            );
        }
        let at = ct.rfind("</Types>").unwrap_or(ct.len());
        ct.insert_str(at, &overrides);
        put(&mut map, &mut order, "[Content_Types].xml".into(), ct.into_bytes());
    }

    let mut out = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut out);
        // The level the engine writes the other parts with.
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(5));
        for name in &order {
            if changed.contains(name) || !loaded.contains(name) && map.contains_key(name) {
                zerr(zw.start_file(name.as_str(), opts))?;
                zw.write_all(&map[name])?;
            } else {
                // Unchanged: the compressed bytes go across untouched.
                zerr(zw.raw_copy_file(zerr(zin.by_name(name))?))?;
            }
        }
        zerr(zw.finish())?;
    }
    Ok(out.into_inner())
}

fn relationships(rels: &[String]) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{}</Relationships>"#,
        rels.join("")
    )
}

fn comments_xml(memos: &[MemoXml]) -> String {
    let mut authors: Vec<&str> = Vec::new();
    for m in memos {
        if !authors.contains(&m.author.as_str()) {
            authors.push(&m.author);
        }
    }
    let authors_xml: String = authors.iter().map(|a| format!("<author>{}</author>", esc(a))).collect();
    let list: String = memos
        .iter()
        .map(|m| {
            let id = authors.iter().position(|a| *a == m.author).unwrap_or(0);
            let cell = format!("{}{}", column_name(m.col), m.row);
            match &m.uid {
                Some(uid) => format!(
                    r#"<comment ref="{cell}" authorId="{id}" shapeId="0" xr:uid="{}"><text><t xml:space="preserve">{}</t></text></comment>"#,
                    esc(uid),
                    esc(&m.text)
                ),
                None => format!(
                    r#"<comment ref="{cell}" authorId="{id}"><text><r><rPr><sz val="9"/><rFont val="맑은 고딕"/></rPr><t xml:space="preserve">{}</t></r></text></comment>"#,
                    esc(&m.text)
                ),
            }
        })
        .collect();
    let revision = if memos.iter().any(|m| m.uid.is_some()) {
        r#" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:xr="http://schemas.microsoft.com/office/spreadsheetml/2014/revision" mc:Ignorable="xr""#
    } else {
        ""
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><comments xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"{revision}><authors>{authors_xml}</authors><commentList>{list}</commentList></comments>"#
    )
}

fn vml_xml(memos: &[MemoXml], n: usize) -> String {
    let mut shapes = String::new();
    for (i, m) in memos.iter().enumerate() {
        let (r, c) = (m.row - 1, m.col - 1);
        shapes.push_str(&format!(
            r##"<v:shape id="_x0000_s{}" type="#_x0000_t202" style="position:absolute;margin-left:80pt;margin-top:2pt;width:108pt;height:60pt;z-index:{};visibility:hidden" fillcolor="#ffffe1" o:insetmode="auto"><v:fill color2="#ffffe1"/><v:shadow on="t" color="black" obscured="t"/><v:path o:connecttype="none"/><v:textbox style="mso-direction-alt:auto"><div style="text-align:left"></div></v:textbox><x:ClientData ObjectType="Note"><x:MoveWithCells/><x:SizeWithCells/><x:Anchor>{}, 15, {}, 2, {}, 15, {}, 16</x:Anchor><x:AutoFill>False</x:AutoFill><x:Row>{r}</x:Row><x:Column>{c}</x:Column></x:ClientData></v:shape>"##,
            1024 * n + i + 1,
            i + 1,
            c + 1,
            r.max(0),
            c + 3,
            r + 4,
        ));
    }
    format!(
        r##"<xml xmlns:v="urn:schemas-microsoft-com:vml" xmlns:o="urn:schemas-microsoft-com:office:office" xmlns:x="urn:schemas-microsoft-com:office:excel"><o:shapelayout v:ext="edit"><o:idmap v:ext="edit" data="{n}"/></o:shapelayout><v:shapetype id="_x0000_t202" coordsize="21600,21600" o:spt="202" path="m,l,21600r21600,l21600,xe"><v:stroke joinstyle="miter"/><v:path gradientshapeok="t" o:connecttype="rect"/></v:shapetype>{shapes}</xml>"##
    )
}

fn picture_anchor_xml(pic: &PictureXml, id: u32, rid: &str) -> String {
    let m = |tag: &str, k: &Marker| {
        format!(
            "<xdr:{tag}><xdr:col>{}</xdr:col><xdr:colOff>{}</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>{}</xdr:rowOff></xdr:{tag}>",
            k.col, k.col_off, k.row, k.row_off
        )
    };
    let anchor = |ext: &str| format!(
        r#"<xdr:twoCellAnchor editAs="oneCell">{}{}<xdr:pic><xdr:nvPicPr><xdr:cNvPr id="{id}" name="{}"/><xdr:cNvPicPr><a:picLocks noChangeAspect="1"/>{ext}</xdr:cNvPicPr></xdr:nvPicPr><xdr:blipFill><a:blip xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill><xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic>{}</xdr:twoCellAnchor>"#,
        m("from", &pic.from),
        m("to", &pic.to),
        esc(&pic.name),
        pic.cx,
        pic.cy,
        client_data(pic.no_print)
    );
    let Some(range) = &pic.camera else { return anchor("") };
    // [MS-ODRAWXML] 2.2.6.1 Camera Tool. Without `spid` there is no legacy
    // VML shape; readers without the extension show the image.
    let ext = format!(
        r#"<a:extLst><a:ext uri="{{84589F7E-364E-4c9e-8A38-B11213B215E9}}"><a14:cameraTool cellRange="{}"/></a:ext></a:extLst>"#,
        esc(range)
    );
    format!(
        r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" Requires="a14">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
        anchor(&ext),
        anchor("")
    )
}

/// The parts of a chart, in `xl/charts/`: (name, bytes, content type), with
/// the relationships of `owner` to them and of theirs to others.
fn related_files(parts: &[RelatedPart], owner: &str, prefix: &str, out: &mut Vec<(String, Vec<u8>, Option<String>)>) {
    if parts.is_empty() {
        return;
    }
    let mut rels = Vec::new();
    for (j, p) in parts.iter().enumerate() {
        let (target, mode) = match &p.external {
            Some(t) => (t.clone(), r#" TargetMode="External""#),
            None => (format!("{prefix}_{j}_{}", p.name), ""),
        };
        rels.push(format!(r#"<Relationship Id="{}" Type="{}" Target="{}"{mode}/>"#, esc(&p.id), esc(&p.kind), esc(&target)));
        if p.external.is_none() {
            out.push((target.clone(), p.bytes.clone(), Some(p.content_type.clone().unwrap_or_else(|| "application/octet-stream".into()))));
            related_files(&p.related, &target, &format!("{prefix}_{j}"), out);
        }
    }
    out.push((format!("_rels/{owner}.rels"), relationships(&rels).into_bytes(), None));
}

fn anchor_xml(ch: &ChartXml, id: u32, rid: &str) -> String {
    let m = |tag: &str, k: &Marker| {
        format!(
            "<xdr:{tag}><xdr:col>{}</xdr:col><xdr:colOff>{}</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>{}</xdr:rowOff></xdr:{tag}>",
            k.col, k.col_off, k.row, k.row_off
        )
    };
    // The name, alternative text and placement the file gave the chart.
    let frame = ch.original.as_ref().map(|(_, file)| file.frame.clone()).unwrap_or_default();
    let name = if frame.name.is_empty() { format!("차트 {}", id - 1) } else { frame.name };
    let edit_as = frame.edit_as.unwrap_or_else(|| "oneCell".into());
    let alt: String = [("descr", frame.descr), ("title", frame.title)]
        .into_iter()
        .filter_map(|(n, v)| Some(format!(r#" {n}="{}""#, esc(&v?))))
        .collect();
    format!(
        r#"<xdr:twoCellAnchor editAs="{edit_as}">{}{}<xdr:graphicFrame macro=""><xdr:nvGraphicFramePr><xdr:cNvPr id="{id}" name="{}"{alt}/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="{rid}"/></a:graphicData></a:graphic></xdr:graphicFrame>{}</xdr:twoCellAnchor>"#,
        m("from", &ch.from),
        m("to", &ch.to),
        esc(&name),
        client_data(ch.no_print)
    )
}

fn num_cache(values: &[Option<f64>]) -> String {
    let pts: String = values
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| format!(r#"<c:pt idx="{i}"><c:v>{v}</c:v></c:pt>"#)))
        .collect();
    format!(r#"<c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="{}"/>{pts}</c:numCache>"#, values.len())
}

pub(crate) fn str_cache(values: &[String]) -> String {
    let pts: String = values
        .iter()
        .enumerate()
        .map(|(i, v)| format!(r#"<c:pt idx="{i}"><c:v>{}</c:v></c:pt>"#, esc(v)))
        .collect();
    format!(r#"<c:strCache><c:ptCount val="{}"/>{pts}</c:strCache>"#, values.len())
}

/// Excel's default palette for series (Office theme accents).
const PALETTE: [&str; 6] = ["4472C4", "ED7D31", "A5A5A5", "FFC000", "5B9BD5", "70AD47"];

/// 데이터 레이블 of a series. Excel calls a file corrupt when the position is
/// one the chart type does not have, so types without a choice get none.
pub(crate) fn data_labels_xml(kind: ChartKind, stacked: bool) -> String {
    let pos = match kind {
        ChartKind::Column | ChartKind::Bar if stacked => r#"<c:dLblPos val="ctr"/>"#,
        ChartKind::Column | ChartKind::Bar => r#"<c:dLblPos val="outEnd"/>"#,
        ChartKind::Line | ChartKind::Scatter => r#"<c:dLblPos val="t"/>"#,
        ChartKind::Bubble => r#"<c:dLblPos val="ctr"/>"#,
        ChartKind::Pie => r#"<c:dLblPos val="inEnd"/>"#,
        ChartKind::Area | ChartKind::Doughnut | ChartKind::Radar => "",
        // Written by `chartkinds`.
        ChartKind::Histogram | ChartKind::Waterfall | ChartKind::BoxPlot | ChartKind::Funnel => "",
        // Not written as they are: `stockfunnel` writes the series of stock
        // charts, and a treemap is not written at all.
        ChartKind::StockHlc | ChartKind::StockOhlc | ChartKind::StockVhlc | ChartKind::StockVohlc | ChartKind::Treemap => "",
    };
    format!(r#"<c:dLbls>{pos}<c:showLegendKey val="0"/><c:showVal val="1"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/></c:dLbls>"#)
}

/// An axis title, turned a quarter to the left on a vertical axis.
fn axis_title_xml(title: &str, vertical: bool) -> String {
    if title.is_empty() { return String::new(); }
    let body = if vertical { r#"<a:bodyPr rot="-5400000" vert="horz"/>"# } else { "<a:bodyPr/>" };
    format!(r#"<c:title><c:tx><c:rich>{body}<a:p><a:pPr><a:defRPr sz="1000" b="0"/></a:pPr><a:r><a:rPr lang="ko-KR" sz="1000" b="0"/><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val="0"/></c:title>"#, esc(title))
}

/// The chart part CellX writes, with the formatting the user gave the chart.
pub(crate) fn chart_xml(ch: &ChartXml) -> String {
    crate::chartkeep::format::formatted(plain_chart_xml(ch), ch)
}

pub(crate) fn plain_chart_xml(ch: &ChartXml) -> String {
    let d = &ch.data;
    let sheet = &ch.data_sheet;
    // A stock chart takes exactly its series; with others Excel calls the file
    // corrupt, so it is written as a line chart that says what it was.
    let stock = ch.kind.stock_series().is_some_and(|n| n == d.series.len());
    let kind_of_chart = if ch.kind.stock() && !stock { ChartKind::Line } else { ch.kind };
    let mut groups: Vec<(ChartKind, bool, Vec<usize>)> = Vec::new();
    // With every series on the secondary axis there is nothing to be secondary to.
    let any_primary = (0..d.series.len()).any(|i| !ch.secondary_axis_series.contains(&i));
    for (i, _) in d.series.iter().enumerate() {
        let kind = ch.series_kinds.get(i).and_then(|k| *k).unwrap_or(kind_of_chart);
        let secondary = any_primary && ch.secondary_axis_series.contains(&i);
        if let Some(group) = groups.iter_mut().find(|g| g.0 == kind && g.1 == secondary) {
            group.2.push(i);
        } else {
            groups.push((kind, secondary, vec![i]));
        }
    }
    if groups.is_empty() { groups.push((kind_of_chart, false, Vec::new())); }
    if stock { groups = Vec::new(); }
    let derived = ch.source.as_ref().map(|s| crate::chartkinds::plot_xml(ch, s));
    if derived.is_some() { groups = vec![(ch.kind, false, Vec::new())]; }
    let mixed = groups.iter().any(|g| g.0 != kind_of_chart) || groups.iter().any(|g| g.1);
    let mut plots = String::new();
    for (kind, secondary, indexes) in groups.iter().filter(|_| derived.is_none()) {
        let grouping = if *kind == ch.kind && kind.stackable() { ch.grouping } else { ChartGrouping::Clustered };
        let stacked = grouping != ChartGrouping::Clustered;
        let labels = if ch.data_labels { data_labels_xml(*kind, stacked) } else { String::new() };
        let mut series_xml = String::new();
        for &i in indexes {
            let s = &d.series[i];
            let tx = match s.name_ref {
                Some(cell) => format!(
                    r#"<c:tx><c:strRef><c:f>{}</c:f>{}</c:strRef></c:tx>"#,
                    esc(&abs_range(sheet, (cell, cell))),
                    str_cache(std::slice::from_ref(&s.name))
                ),
                None => format!("<c:tx><c:v>{}</c:v></c:tx>", esc(&s.name)),
            };
            let color = PALETTE[i % PALETTE.len()];
            let sppr = match kind {
                ChartKind::Line | ChartKind::Scatter | ChartKind::Radar => format!(
                    r#"<c:spPr><a:ln w="28575" cap="rnd"><a:solidFill><a:srgbClr val="{color}"/></a:solidFill></a:ln></c:spPr>"#
                ),
                ChartKind::Pie | ChartKind::Doughnut => String::new(),
                // Overlapping bubbles show through each other.
                ChartKind::Bubble => format!(r#"<c:spPr><a:solidFill><a:srgbClr val="{color}"><a:alpha val="75000"/></a:srgbClr></a:solidFill></c:spPr>"#),
                _ => format!(r#"<c:spPr><a:solidFill><a:srgbClr val="{color}"/></a:solidFill></c:spPr>"#),
            };
            let vals_f = esc(&crate::pivotchart::formula(d, sheet, s.values_ref));
            let (cat, val) = if *kind == ChartKind::Bubble {
                let x = match (&d.categories_ref, &d.x_values) {
                    (Some(r), Some(xs)) => format!(r#"<c:xVal><c:numRef><c:f>{}</c:f>{}</c:numRef></c:xVal>"#, esc(&abs_range(sheet, *r)), num_cache(xs)),
                    (Some(r), None) => format!(r#"<c:xVal><c:strRef><c:f>{}</c:f>{}</c:strRef></c:xVal>"#, esc(&abs_range(sheet, *r)), str_cache(&d.categories)),
                    _ => String::new(),
                };
                let sizes = crate::bubblebox::size_xml(s, |r| esc(&abs_range(sheet, r)), num_cache);
                (x, format!(r#"<c:yVal><c:numRef><c:f>{vals_f}</c:f>{}</c:numRef></c:yVal>{sizes}"#, num_cache(&s.values)))
            } else if *kind == ChartKind::Scatter {
                let x = match (&d.categories_ref, &d.x_values) {
                    (Some(r), Some(xs)) => format!(
                        r#"<c:xVal><c:numRef><c:f>{}</c:f>{}</c:numRef></c:xVal>"#,
                        esc(&abs_range(sheet, *r)), num_cache(xs)
                    ),
                    _ => String::new(),
                };
                (x, format!(r#"<c:yVal><c:numRef><c:f>{vals_f}</c:f>{}</c:numRef></c:yVal>"#, num_cache(&s.values)))
            } else {
                let cat = match &d.categories_ref {
                    Some(r) => crate::pivotchart::category_xml(d, sheet).unwrap_or_else(|| format!(
                        r#"<c:cat><c:strRef><c:f>{}</c:f>{}</c:strRef></c:cat>"#,
                        esc(&crate::pivotchart::formula(d, sheet, *r)), str_cache(&d.categories)
                    )),
                    None => String::new(),
                };
                (cat, format!(r#"<c:val><c:numRef><c:f>{vals_f}</c:f>{}</c:numRef></c:val>"#, num_cache(&s.values)))
            };
            let marker = match kind {
                ChartKind::Line | ChartKind::Radar => r#"<c:marker><c:symbol val="none"/></c:marker>"#,
                ChartKind::Scatter => r#"<c:marker><c:symbol val="circle"/><c:size val="5"/></c:marker>"#,
                // In the place of the marker in the other kinds.
                ChartKind::Bubble => r#"<c:invertIfNegative val="0"/>"#,
                _ => "",
            };
            let smooth = match kind {
                ChartKind::Line | ChartKind::Scatter => r#"<c:smooth val="0"/>"#,
                ChartKind::Bubble => r#"<c:bubble3D val="0"/>"#,
                _ => "",
            };
            let trend = if ch.trendline && !stacked && kind.trendline() {
                format!(r#"<c:trendline><c:spPr><a:ln w="19050" cap="rnd"><a:solidFill><a:srgbClr val="{color}"/></a:solidFill><a:prstDash val="sysDot"/></a:ln></c:spPr><c:trendlineType val="linear"/><c:dispRSqr val="0"/><c:dispEq val="0"/></c:trendline>"#)
            } else { String::new() };
            let errors = crate::errorbars::xml(&ch.error_bars, i, *kind);
            series_xml.push_str(&format!(
                r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/>{tx}{sppr}{marker}{labels}{trend}{errors}{cat}{val}{smooth}</c:ser>"#
            ));
        }
        let axis_ids = if matches!(kind, ChartKind::Pie | ChartKind::Doughnut) {
            String::new()
        } else if matches!(kind, ChartKind::Scatter | ChartKind::Bubble) {
            r#"<c:axId val="111111111"/><c:axId val="222222222"/>"#.to_string()
        } else if *secondary {
            r#"<c:axId val="444444444"/><c:axId val="333333333"/>"#.to_string()
        } else {
            r#"<c:axId val="111111111"/><c:axId val="222222222"/>"#.to_string()
        };
        let grouping_val = match grouping {
            ChartGrouping::Stacked => "stacked",
            ChartGrouping::Percent => "percentStacked",
            ChartGrouping::Clustered if matches!(kind, ChartKind::Column | ChartKind::Bar) => "clustered",
            ChartGrouping::Clustered => "standard",
        };
        let gap = if stacked { r#"<c:gapWidth val="150"/><c:overlap val="100"/>"# } else { r#"<c:gapWidth val="219"/><c:overlap val="-27"/>"# };
        let group = match kind {
            ChartKind::Column | ChartKind::Bar => format!(
                r#"<c:barChart><c:barDir val="{}"/><c:grouping val="{grouping_val}"/><c:varyColors val="0"/>{series_xml}{gap}{axis_ids}</c:barChart>"#,
                if *kind == ChartKind::Bar { "bar" } else { "col" }
            ),
            ChartKind::Line => format!(r#"<c:lineChart><c:grouping val="{grouping_val}"/><c:varyColors val="0"/>{series_xml}<c:marker val="1"/>{axis_ids}</c:lineChart>"#),
            ChartKind::Area => format!(r#"<c:areaChart><c:grouping val="{grouping_val}"/><c:varyColors val="0"/>{series_xml}{axis_ids}</c:areaChart>"#),
            ChartKind::Pie => format!(r#"<c:pieChart><c:varyColors val="1"/>{series_xml}<c:firstSliceAng val="0"/></c:pieChart>"#),
            ChartKind::Doughnut => format!(r#"<c:doughnutChart><c:varyColors val="1"/>{series_xml}<c:firstSliceAng val="0"/><c:holeSize val="50"/></c:doughnutChart>"#),
            ChartKind::Scatter => format!(r#"<c:scatterChart><c:scatterStyle val="lineMarker"/><c:varyColors val="0"/>{series_xml}{axis_ids}</c:scatterChart>"#),
            ChartKind::Radar => format!(r#"<c:radarChart><c:radarStyle val="marker"/><c:varyColors val="0"/>{series_xml}{axis_ids}</c:radarChart>"#),
            ChartKind::Bubble => format!(r#"<c:bubbleChart><c:varyColors val="0"/>{series_xml}<c:bubbleScale val="100"/><c:showNegBubbles val="0"/><c:sizeRepresents val="area"/>{axis_ids}</c:bubbleChart>"#),
            ChartKind::Histogram | ChartKind::Waterfall | ChartKind::BoxPlot | ChartKind::Funnel | ChartKind::Treemap => String::new(),
            ChartKind::StockHlc | ChartKind::StockOhlc | ChartKind::StockVhlc | ChartKind::StockVohlc => String::new(),
        };
        plots.push_str(&group);
    }
    if stock {
        plots.push_str(&crate::stockfunnel::stock_xml(ch));
    }
    let (derived_plot, unlisted, bounds) = derived.unwrap_or_default();
    let bounds = bounds.map(|(min, max)| format!(r#"<c:max val="{max}"/><c:min val="{min}"/>"#)).unwrap_or_default();
    plots.push_str(&derived_plot);
    let grid = r#"<c:majorGridlines><c:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="D9D9D9"/></a:solidFill></a:ln></c:spPr></c:majorGridlines>"#;
    let axis_line = r#"<c:spPr><a:ln w="9525"><a:solidFill><a:srgbClr val="BFBFBF"/></a:solidFill></a:ln></c:spPr>"#;
    let (bottom_pos, left_pos) = if matches!(ch.kind, ChartKind::Bar | ChartKind::Funnel) { ("l", "b") } else { ("b", "l") };
    // The prices of a chart with volumes have the axis at the right.
    let has_secondary = groups.iter().any(|g| g.1) || stock && crate::stockfunnel::has_volume(ch.kind);
    let mut secondary_scale = String::from(r#"<c:scaling><c:orientation val="minMax"/>"#);
    // The schema has the maximum first.
    if let Some(max) = ch.secondary_axis_max.filter(|v| v.is_finite()) {
        secondary_scale.push_str(&format!(r#"<c:max val="{max}"/>"#));
    }
    if let Some(min) = ch.secondary_axis_min.filter(|v| v.is_finite()) {
        secondary_scale.push_str(&format!(r#"<c:min val="{min}"/>"#));
    }
    secondary_scale.push_str("</c:scaling>");
    let horizontal = matches!(ch.kind, ChartKind::Bar | ChartKind::Funnel);
    // Excel's radar has spokes, and no axis titles.
    let radar = ch.kind == ChartKind::Radar;
    let axis_title = |title: &str, vertical| if radar { String::new() } else { axis_title_xml(title, vertical) };
    let cat_title = axis_title(&ch.category_axis_title, horizontal);
    let val_title = axis_title(&ch.value_axis_title, !horizontal);
    let spokes = if radar { grid } else { "" };
    // Below the plot, clear of the bars under zero.
    let cat_labels = if matches!(ch.kind, ChartKind::Waterfall | ChartKind::BoxPlot) { "low" } else { "nextTo" };
    // The axis of a 100% chart counts in hundredths.
    let val_format = if ch.grouping == ChartGrouping::Percent && ch.kind.stackable() { "0%" } else { "General" };
    let funnel = ch.kind == ChartKind::Funnel;
    let (cat_order, val_hidden, value_grid) = if funnel { ("maxMin", 1, "") } else { ("minMax", 0, grid) };
    let axes_xml = if !stock && groups.iter().all(|g| matches!(g.0, ChartKind::Pie | ChartKind::Doughnut)) {
        String::new()
    } else if matches!(ch.kind, ChartKind::Scatter | ChartKind::Bubble) && !mixed {
        format!(
            r#"<c:valAx><c:axId val="111111111"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="b"/>{cat_title}<c:numFmt formatCode="General" sourceLinked="1"/><c:majorTickMark val="none"/><c:minorTickMark val="none"/><c:tickLblPos val="nextTo"/>{axis_line}<c:crossAx val="222222222"/><c:crosses val="autoZero"/><c:crossBetween val="midCat"/></c:valAx><c:valAx><c:axId val="222222222"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="l"/>{grid}{val_title}<c:numFmt formatCode="General" sourceLinked="1"/><c:majorTickMark val="none"/><c:minorTickMark val="none"/><c:tickLblPos val="nextTo"/><c:crossAx val="111111111"/><c:crosses val="autoZero"/><c:crossBetween val="midCat"/></c:valAx>"#
        )
    } else {
        let primary = format!(
            r#"<c:catAx><c:axId val="111111111"/><c:scaling><c:orientation val="{cat_order}"/></c:scaling><c:delete val="0"/><c:axPos val="{bottom_pos}"/>{spokes}{cat_title}<c:numFmt formatCode="General" sourceLinked="1"/><c:majorTickMark val="none"/><c:minorTickMark val="none"/><c:tickLblPos val="{cat_labels}"/>{axis_line}<c:crossAx val="222222222"/><c:crosses val="autoZero"/><c:auto val="1"/><c:lblAlgn val="ctr"/><c:lblOffset val="100"/><c:noMultiLvlLbl val="0"/></c:catAx><c:valAx><c:axId val="222222222"/><c:scaling><c:orientation val="minMax"/>{bounds}</c:scaling><c:delete val="{val_hidden}"/><c:axPos val="{left_pos}"/>{value_grid}{val_title}<c:numFmt formatCode="{val_format}" sourceLinked="1"/><c:majorTickMark val="none"/><c:minorTickMark val="none"/><c:tickLblPos val="nextTo"/><c:spPr><a:ln><a:noFill/></a:ln></c:spPr><c:crossAx val="111111111"/><c:crosses val="autoZero"/><c:crossBetween val="between"/></c:valAx>"#
        );
        if has_secondary {
            // Excel pairs the secondary value axis with a hidden category axis of
            // its own; the two cross each other, and the value axis sits at the right.
            format!(r#"{primary}<c:valAx><c:axId val="333333333"/>{secondary_scale}<c:delete val="0"/><c:axPos val="r"/><c:numFmt formatCode="General" sourceLinked="1"/><c:majorTickMark val="out"/><c:minorTickMark val="none"/><c:tickLblPos val="nextTo"/>{axis_line}<c:crossAx val="444444444"/><c:crosses val="max"/><c:crossBetween val="between"/></c:valAx><c:catAx><c:axId val="444444444"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="1"/><c:axPos val="b"/><c:majorTickMark val="out"/><c:minorTickMark val="none"/><c:tickLblPos val="nextTo"/><c:crossAx val="333333333"/><c:crosses val="autoZero"/><c:auto val="1"/><c:lblAlgn val="ctr"/><c:lblOffset val="100"/><c:noMultiLvlLbl val="0"/></c:catAx>"#)
        } else { primary }
    };
    let title = if d.title.is_empty() {
        r#"<c:autoTitleDeleted val="1"/>"#.to_string()
    } else {
        format!(r#"<c:title><c:tx><c:rich><a:bodyPr/><a:p><a:pPr><a:defRPr sz="1400" b="0"/></a:pPr><a:r><a:rPr lang="ko-KR" sz="1400" b="0"/><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val="0"/></c:title><c:autoTitleDeleted val="0"/>"#, esc(&d.title))
    };
    let legend = if ch.legend {
        let entries: String = unlisted.iter().map(|i| format!(r#"<c:legendEntry><c:idx val="{i}"/><c:delete val="1"/></c:legendEntry>"#)).collect();
        format!(r#"<c:legend><c:legendPos val="b"/>{entries}<c:overlay val="0"/></c:legend>"#)
    } else { String::new() };
    let stand_in = (ch.kind.stock() && !stock).then(|| crate::stockfunnel::source_of(ch));
    let ext = ch.source.as_ref().or(stand_in.as_ref()).map(ChartSource::ext_xml).unwrap_or_default();
    let plot_vis_only = if ch.show_hidden { 0 } else { 1 };
    // The book's name is not known here; EPPlus leaves it out the same way.
    let pivot = ch.pivot_source.as_ref().map(|name| format!(r#"<c:pivotSource><c:name>[]{}</c:name><c:fmtId val="0"/></c:pivotSource>"#, esc(name))).unwrap_or_default();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><c:roundedCorners val="0"/>{pivot}<c:chart>{title}<c:plotArea><c:layout/>{plots}{axes_xml}</c:plotArea>{legend}<c:plotVisOnly val="{plot_vis_only}"/><c:dispBlanksAs val="gap"/></c:chart><c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz="900"><a:latin typeface="맑은 고딕"/><a:ea typeface="맑은 고딕"/></a:defRPr></a:pPr><a:endParaRPr lang="ko-KR"/></a:p></c:txPr>{ext}</c:chartSpace>"#
    )
}

// ---------------------------------------------------------------- reading charts

/// A chart found in an xlsx, before its references are turned into a range.
#[derive(Debug, Clone)]
pub struct ImportedChart {
    pub no_print: bool,
    /// 0-based sheet index.
    pub sheet: usize,
    pub kind: ChartKind,
    pub title: String,
    pub legend: bool,
    /// Formulas of the series parts: (names, categories, values).
    pub names: Vec<String>,
    pub categories: Vec<String>,
    pub values: Vec<String>,
    /// Bubble sizes.
    pub sizes: Vec<String>,
    pub from: Marker,
    pub to: Option<Marker>,
    /// Size in EMU for one-cell anchors.
    pub ext: Option<(i64, i64)>,
    pub trendline: bool,
    /// Chart kind for each flattened series; empty means all use `kind`.
    pub series_kinds: Vec<Option<ChartKind>>,
    /// Series indexes attached to the secondary value axis.
    pub secondary_axis_series: Vec<usize>,
    pub secondary_axis_min: Option<f64>,
    pub secondary_axis_max: Option<f64>,
    /// `plotVisOnly` 0: hidden rows and columns are drawn.
    pub show_hidden: bool,
    pub grouping: ChartGrouping,
    pub data_labels: bool,
    pub category_axis_title: String,
    pub value_axis_title: String,
    /// A histogram or waterfall CellX saved as an ordinary chart.
    pub source: Option<ChartSource>,
    /// Error bars; `series` indexes the flattened series.
    pub error_bars: Vec<crate::errorbars::ErrorBars>,
    /// The chart part, and the parts it refers to.
    pub raw: Option<String>,
    pub parts: Vec<RelatedPart>,
    pub frame: Frame,
}

pub(crate) fn read_part<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Option<String> {
    let mut f = zip.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    Some(s)
}

/// Resolves a relationship target relative to the part that holds it.
pub(crate) fn resolve(base_dir: &str, target: &str) -> String {
    if let Some(t) = target.strip_prefix('/') {
        return t.to_string();
    }
    let mut parts: Vec<&str> = base_dir.split('/').filter(|p| !p.is_empty()).collect();
    for seg in target.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn rels_of<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, part: &str) -> HashMap<String, (String, String)> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let path = format!("{dir}/_rels/{file}.rels");
    let mut out = HashMap::new();
    if let Some(xml) = read_part(zip, &path) {
        if let Ok(doc) = roxmltree::Document::parse(&xml) {
            for n in doc.descendants().filter(|n| n.has_tag_name("Relationship")) {
                if let (Some(id), Some(t)) = (n.attribute("Id"), n.attribute("Target")) {
                    let kind = n.attribute("Type").unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
                    out.insert(id.to_string(), (kind, resolve(dir, t)));
                }
            }
        }
    }
    out
}

const R_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn marker(node: roxmltree::Node) -> Marker {
    let get = |tag: &str| {
        node.children()
            .find(|c| c.has_tag_name(tag))
            .and_then(|c| c.text())
            .and_then(|t| t.trim().parse::<i64>().ok())
            .unwrap_or(0)
    };
    Marker { col: get("col") as i32, col_off: get("colOff"), row: get("row") as i32, row_off: get("rowOff") }
}

/// Relationships of a part as written: (id, full type, target, outside the file).
pub(crate) fn rels_raw<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, part: &str) -> Vec<(String, String, String, bool)> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let Some(xml) = read_part(zip, &format!("{dir}/_rels/{file}.rels")) else { return Vec::new() };
    let Ok(doc) = roxmltree::Document::parse(&xml) else { return Vec::new() };
    doc.descendants()
        .filter(|n| n.has_tag_name("Relationship"))
        .filter_map(|n| {
            let external = n.attribute("TargetMode") == Some("External");
            Some((n.attribute("Id")?.to_string(), n.attribute("Type")?.to_string(), n.attribute("Target")?.to_string(), external))
        })
        .collect()
}

/// The parts `part` refers to, with theirs. `None` when one is missing.
fn related_parts<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, part: &str, types: &HashMap<String, String>, depth: u8) -> Option<Vec<RelatedPart>> {
    let (dir, _) = part.rsplit_once('/').unwrap_or(("", ""));
    let mut out = Vec::new();
    for (id, kind, target, external) in rels_raw(zip, part) {
        if external {
            out.push(RelatedPart { id, kind, external: Some(target), name: String::new(), bytes: Vec::new(), content_type: None, related: Vec::new() });
            continue;
        }
        let path = resolve(dir, &target);
        // Parts that refer to each other in a circle are not a chart's.
        let related = if depth < 3 { related_parts(zip, &path, types, depth + 1)? } else { return None };
        let bytes = read_part_bytes(zip, &path)?;
        let name: String = path.rsplit('/').next().unwrap_or("part").chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-')).collect();
        let default = path.rsplit_once('.').and_then(|(_, ext)| types.get(&ext.to_lowercase()));
        let content_type = types.get(&format!("/{path}")).or(default).cloned();
        out.push(RelatedPart { id, kind, external: None, name, bytes, content_type, related });
    }
    Some(out)
}

/// `[Content_Types].xml`: part name (with its `/`) or extension → content type.
pub(crate) fn content_types<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>) -> HashMap<String, String> {
    let Some(xml) = read_part(zip, "[Content_Types].xml") else { return HashMap::new() };
    let Ok(doc) = roxmltree::Document::parse(&xml) else { return HashMap::new() };
    doc.descendants()
        .filter_map(|n| {
            let key = match n.tag_name().name() {
                "Override" => n.attribute("PartName")?.to_string(),
                "Default" => n.attribute("Extension")?.to_lowercase(),
                _ => return None,
            };
            Some((key, n.attribute("ContentType")?.to_string()))
        })
        .collect()
}

/// The end of a drawing anchor; `fPrintsWithSheet` defaults to true.
fn client_data(no_print: bool) -> &'static str {
    if no_print { r#"<xdr:clientData fPrintsWithSheet="0"/>"# } else { "<xdr:clientData/>" }
}

/// Whether an anchor's object is left off the printed sheet.
fn no_print(anchor: roxmltree::Node) -> bool {
    anchor.children().any(|n| n.has_tag_name("clientData") && matches!(n.attribute("fPrintsWithSheet"), Some("0" | "false")))
}


/// Reads the charts of every sheet. Unknown chart types are skipped.
pub fn read_charts(xlsx: &[u8]) -> Vec<ImportedChart> {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(xlsx)) else { return Vec::new() };
    let types = content_types(&mut zip);
    let office_2007 = read_part(&mut zip, "docProps/app.xml").is_some_and(|x| x.contains("<AppVersion>12."));
    let Some(wb_xml) = read_part(&mut zip, "xl/workbook.xml") else { return Vec::new() };
    let wb_rels = rels_of(&mut zip, "xl/workbook.xml");
    let Ok(wb_doc) = roxmltree::Document::parse(&wb_xml) else { return Vec::new() };
    let sheet_parts: Vec<String> = wb_doc
        .descendants()
        .filter(|n| n.has_tag_name("sheet"))
        .filter_map(|n| n.attribute((R_NS, "id")).and_then(|id| wb_rels.get(id)).map(|(_, t)| t.clone()))
        .collect();

    let mut out = Vec::new();
    for (si, sheet_part) in sheet_parts.iter().enumerate() {
        let rels = rels_of(&mut zip, sheet_part);
        for (kind, drawing_part) in rels.values() {
            if kind != "drawing" {
                continue;
            }
            let Some(dxml) = read_part(&mut zip, drawing_part) else { continue };
            let drels = rels_of(&mut zip, drawing_part);
            let Ok(ddoc) = roxmltree::Document::parse(&dxml) else { continue };
            for anchor in ddoc
                .root_element()
                .children()
                .filter(|n| n.has_tag_name("twoCellAnchor") || n.has_tag_name("oneCellAnchor"))
            {
                let Some(chart_node) = anchor.descendants().find(|n| n.has_tag_name("chart")) else { continue };
                let Some(rid) = chart_node.attribute((R_NS, "id")) else { continue };
                let Some((_, chart_part)) = drels.get(rid) else { continue };
                let Some(cxml) = read_part(&mut zip, chart_part) else { continue };
                let from = anchor.children().find(|n| n.has_tag_name("from")).map(marker);
                let to = anchor.children().find(|n| n.has_tag_name("to")).map(marker);
                let ext = anchor.children().find(|n| n.has_tag_name("ext")).map(|e| {
                    let g = |a: &str| e.attribute(a).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                    (g("cx"), g("cy"))
                });
                if let (Some(from), Some(mut c)) = (from, parse_chart(&cxml)) {
                    c.sheet = si;
                    c.no_print = no_print(anchor);
                    c.from = from;
                    c.to = to;
                    c.ext = ext;
                    let props = anchor.descendants().find(|n| n.has_tag_name("cNvPr"));
                    let prop = |a: &str| props.and_then(|p| p.attribute(a)).map(str::to_string);
                    c.frame = Frame {
                        name: prop("name").unwrap_or_default(),
                        descr: prop("descr"),
                        title: prop("title"),
                        edit_as: anchor.attribute("editAs").filter(|v| matches!(*v, "twoCell" | "oneCell" | "absolute")).map(str::to_string)
                            .or_else(|| anchor.has_tag_name("twoCellAnchor").then(|| "twoCell".into())),
                    };
                    // The parts the chart refers to, to write back with it.
                    if let Some(parts) = related_parts(&mut zip, chart_part, &types, 0) {
                        let full = if office_2007 { crate::chartkeep::spell_out_defaults(&cxml) } else { None };
                        c.raw = Some(full.unwrap_or(cxml));
                        c.parts = parts;
                    }
                    out.push(c);
                }
            }
        }
    }
    out
}

/// A picture of an xlsx drawing.
pub struct ImportedPicture {
    pub no_print: bool,
    pub sheet: usize,
    pub name: String,
    pub data: Vec<u8>,
    pub from: Marker,
    pub to: Option<Marker>,
    /// Size in EMU, when the file gives it.
    pub ext: Option<(i64, i64)>,
    /// `cellRange` of a linked picture.
    pub camera: Option<String>,
}

fn read_part_bytes<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let mut f = zip.by_name(name).ok()?;
    let mut v = Vec::new();
    f.read_to_end(&mut v).ok()?;
    Some(v)
}

/// Shapes and text boxes of xlsx drawings: (sheet, from, to, size in EMU, shape).
pub(crate) fn read_shapes(xlsx: &[u8]) -> Vec<(usize, Marker, Option<Marker>, Option<(i64, i64)>, crate::shapes::ImportedShape)> {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(xlsx)) else { return Vec::new() };
    if !zip.file_names().any(|n| n.is_ok_and(|n| n.starts_with("xl/drawings/drawing"))) {
        return Vec::new();
    }
    let Some(wb_xml) = read_part(&mut zip, "xl/workbook.xml") else { return Vec::new() };
    let wb_rels = rels_of(&mut zip, "xl/workbook.xml");
    let Ok(wb_doc) = roxmltree::Document::parse(&wb_xml) else { return Vec::new() };
    let sheet_parts: Vec<String> = wb_doc
        .descendants()
        .filter(|n| n.has_tag_name("sheet"))
        .filter_map(|n| n.attribute((R_NS, "id")).and_then(|id| wb_rels.get(id)).map(|(_, t)| t.clone()))
        .collect();
    let mut out = Vec::new();
    for (si, sheet_part) in sheet_parts.iter().enumerate() {
        let rels = rels_of(&mut zip, sheet_part);
        for (kind, drawing_part) in rels.values() {
            if kind != "drawing" {
                continue;
            }
            let Some(dxml) = read_part(&mut zip, drawing_part) else { continue };
            let Ok(ddoc) = roxmltree::Document::parse(&dxml) else { continue };
            for anchor in ddoc
                .root_element()
                .children()
                .filter(|n| n.has_tag_name("twoCellAnchor") || n.has_tag_name("oneCellAnchor") || n.has_tag_name("absoluteAnchor"))
            {
                let Some(sp) = anchor.children().find(|n| n.has_tag_name("sp") || n.has_tag_name("cxnSp")) else { continue };
                let Some(mut shape) = crate::shapes::read_sp(sp) else { continue };
                shape.no_print = no_print(anchor);
                let Some(from) = anchor.children().find(|n| n.has_tag_name("from")).map(marker) else { continue };
                let to = anchor.children().find(|n| n.has_tag_name("to")).map(marker);
                let size = |e: roxmltree::Node| {
                    let g = |a: &str| e.attribute(a).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                    (g("cx"), g("cy"))
                };
                let ext = anchor
                    .children()
                    .find(|n| n.has_tag_name("ext"))
                    .map(size)
                    .or_else(|| sp.descendants().find(|n| n.has_tag_name("xfrm")).and_then(|x| x.children().find(|n| n.has_tag_name("ext"))).map(size));
                out.push((si, from, to, ext, shape));
            }
        }
    }
    out
}

/// A table or pivot table slicer of an xlsx file.
pub(crate) struct ImportedSlicer {
    pub no_print: bool,
    pub cache: String,
    pub caption: String,
    /// The table, or empty for a pivot table slicer.
    pub table: String,
    /// The table's column, or the pivot cache field.
    pub column: String,
    /// (sheet index, name) of the pivot tables a pivot table slicer filters
    /// (more than one when it is connected to several reports).
    pub pivot_tables: Vec<(u32, String)>,
    pub columns: u32,
    pub from: Marker,
    pub to: Marker,
    pub cx: i64,
    pub cy: i64,
}

pub(crate) fn read_slicers(xlsx: &[u8]) -> Vec<(usize, ImportedSlicer)> {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(xlsx)) else { return Vec::new() };
    if !zip.file_names().any(|n| n.is_ok_and(|n| n.starts_with("xl/slicerCaches/"))) {
        return Vec::new();
    }
    let Some(wb_xml) = read_part(&mut zip, "xl/workbook.xml") else { return Vec::new() };
    let wb_rels = rels_of(&mut zip, "xl/workbook.xml");
    let Ok(wb_doc) = roxmltree::Document::parse(&wb_xml) else { return Vec::new() };
    // Tables by id, from every table part.
    let names: Vec<String> = zip.file_names().filter_map(|n| n.ok()).filter(|n| n.starts_with("xl/tables/") && n.ends_with(".xml")).map(|n| n.to_string()).collect();
    let mut tables: HashMap<String, (String, HashMap<String, String>)> = HashMap::new();
    for n in names {
        let Some(x) = read_part(&mut zip, &n) else { continue };
        let Ok(d) = roxmltree::Document::parse(&x) else { continue };
        let r = d.root_element();
        let cols = r.descendants().filter(|c| c.has_tag_name("tableColumn")).filter_map(|c| Some((c.attribute("id")?.to_string(), c.attribute("name")?.to_string()))).collect();
        if let (Some(id), Some(name)) = (r.attribute("id"), r.attribute("name").or(r.attribute("displayName"))) {
            tables.insert(id.to_string(), (name.to_string(), cols));
        }
    }
    // Sheet indexes by sheetId, for the pivot tables of pivot table slicers.
    let sheet_ids: HashMap<String, u32> = wb_doc
        .descendants()
        .filter(|n| n.has_tag_name("sheet"))
        .enumerate()
        .filter_map(|(i, n)| Some((n.attribute("sheetId")?.to_string(), i as u32)))
        .collect();
    // Caches by name → (table, column, pivot tables).
    let mut caches: HashMap<String, (String, String, Vec<(u32, String)>)> = HashMap::new();
    for (kind, part) in wb_rels.values() {
        if kind != "slicerCache" {
            continue;
        }
        let Some(x) = read_part(&mut zip, part) else { continue };
        let Ok(d) = roxmltree::Document::parse(&x) else { continue };
        let r = d.root_element();
        let Some(name) = r.attribute("name") else { continue };
        if let Some(tc) = r.descendants().find(|n| n.has_tag_name("tableSlicerCache")) {
            let (Some(tid), Some(cid)) = (tc.attribute("tableId"), tc.attribute("column")) else { continue };
            let Some((table, cols)) = tables.get(tid) else { continue };
            let Some(column) = cols.get(cid) else { continue };
            caches.insert(name.to_string(), (table.clone(), column.clone(), Vec::new()));
        } else if r.descendants().any(|n| n.has_tag_name("tabular")) {
            // An Excel 2010 pivot table slicer over a worksheet cache (not OLAP).
            let Some(field) = r.attribute("sourceName") else { continue };
            let pivots: Vec<(u32, String)> = r
                .children()
                .filter(|n| n.has_tag_name("pivotTables"))
                .flat_map(|n| n.children().filter(|t| t.has_tag_name("pivotTable")))
                .filter_map(|t| Some((*sheet_ids.get(t.attribute("tabId")?)?, t.attribute("name")?.to_string())))
                .collect();
            if !pivots.is_empty() {
                caches.insert(name.to_string(), (String::new(), field.to_string(), pivots));
            }
        }
    }
    let sheet_parts: Vec<String> = wb_doc
        .descendants()
        .filter(|n| n.has_tag_name("sheet"))
        .filter_map(|n| n.attribute((R_NS, "id")).and_then(|id| wb_rels.get(id)).map(|(_, t)| t.clone()))
        .collect();
    let mut out = Vec::new();
    for (si, sheet_part) in sheet_parts.iter().enumerate() {
        let rels = rels_of(&mut zip, sheet_part);
        // slicer name → (cache, caption, columns)
        let mut slicers: HashMap<String, (String, String, u32)> = HashMap::new();
        for (kind, part) in rels.values() {
            if kind != "slicer" {
                continue;
            }
            let Some(x) = read_part(&mut zip, part) else { continue };
            let Ok(d) = roxmltree::Document::parse(&x) else { continue };
            for s in d.descendants().filter(|n| n.has_tag_name("slicer")) {
                let (Some(name), Some(cache)) = (s.attribute("name"), s.attribute("cache")) else { continue };
                let cols = s.attribute("columnCount").and_then(|c| c.parse().ok()).unwrap_or(1);
                slicers.insert(name.to_string(), (cache.to_string(), s.attribute("caption").unwrap_or("").to_string(), cols));
            }
        }
        if slicers.is_empty() {
            continue;
        }
        for (kind, drawing_part) in rels.values() {
            if kind != "drawing" {
                continue;
            }
            let Some(dxml) = read_part(&mut zip, drawing_part) else { continue };
            let Ok(ddoc) = roxmltree::Document::parse(&dxml) else { continue };
            for anchor in ddoc.root_element().children().filter(|n| n.has_tag_name("twoCellAnchor")) {
                let Some(name) = anchor.descendants().find(|n| n.has_tag_name("slicer") && n.attribute("name").is_some()).and_then(|n| n.attribute("name")) else { continue };
                let Some((cache, caption, columns)) = slicers.get(name) else { continue };
                let Some((table, column, pivot_tables)) = caches.get(cache) else { continue };
                let (Some(from), Some(to)) = (anchor.children().find(|n| n.has_tag_name("from")).map(marker), anchor.children().find(|n| n.has_tag_name("to")).map(marker)) else { continue };
                let ext = anchor.descendants().find(|n| n.has_tag_name("ext") && n.attribute("cx").is_some_and(|v| v != "0"));
                let g = |a: &str| ext.and_then(|e| e.attribute(a)).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                out.push((
                    si,
                    ImportedSlicer {
                        no_print: no_print(anchor),
                        cache: cache.clone(),
                        caption: caption.clone(),
                        table: table.clone(),
                        column: column.clone(),
                        pivot_tables: pivot_tables.clone(),
                        columns: *columns,
                        from,
                        to,
                        cx: g("cx"),
                        cy: g("cy"),
                    },
                ));
            }
        }
    }
    out
}

pub fn read_pictures(xlsx: &[u8]) -> Vec<ImportedPicture> {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(xlsx)) else { return Vec::new() };
    if !zip.file_names().any(|n| n.is_ok_and(|n| n.starts_with("xl/media/"))) {
        return Vec::new();
    }
    let Some(wb_xml) = read_part(&mut zip, "xl/workbook.xml") else { return Vec::new() };
    let wb_rels = rels_of(&mut zip, "xl/workbook.xml");
    let Ok(wb_doc) = roxmltree::Document::parse(&wb_xml) else { return Vec::new() };
    let sheet_parts: Vec<String> = wb_doc
        .descendants()
        .filter(|n| n.has_tag_name("sheet"))
        .filter_map(|n| n.attribute((R_NS, "id")).and_then(|id| wb_rels.get(id)).map(|(_, t)| t.clone()))
        .collect();
    let mut out = Vec::new();
    for (si, sheet_part) in sheet_parts.iter().enumerate() {
        let rels = rels_of(&mut zip, sheet_part);
        for (kind, drawing_part) in rels.values() {
            if kind != "drawing" {
                continue;
            }
            let Some(dxml) = read_part(&mut zip, drawing_part) else { continue };
            let drels = rels_of(&mut zip, drawing_part);
            let Ok(ddoc) = roxmltree::Document::parse(&dxml) else { continue };
            let is_anchor = |n: &roxmltree::Node| n.has_tag_name("twoCellAnchor") || n.has_tag_name("oneCellAnchor");
            let camera_of = |pic: roxmltree::Node| pic.descendants().find(|n| n.has_tag_name("cameraTool")).and_then(|n| n.attribute("cellRange")).map(str::to_string);
            // A linked picture's anchor is wrapped in mc:AlternateContent.
            let anchors = ddoc.root_element().children().filter_map(|n| {
                if n.has_tag_name("AlternateContent") {
                    let choice = n.children().find(|c| c.has_tag_name("Choice"))?;
                    choice.children().find(|a| is_anchor(a) && a.descendants().any(|d| d.has_tag_name("cameraTool")))
                } else {
                    is_anchor(&n).then_some(n)
                }
            });
            for anchor in anchors {
                // [MS-ODRAWXML] also allows the wrapper inside the anchor.
                let inner = anchor.children().find(|n| n.has_tag_name("AlternateContent")).and_then(|a| a.children().find(|c| c.has_tag_name("Choice")));
                let Some(pic) = anchor.children().chain(inner.into_iter().flat_map(|c| c.children())).find(|n| n.has_tag_name("pic")) else { continue };
                let Some(rid) = pic.descendants().find(|n| n.has_tag_name("blip")).and_then(|b| b.attribute((R_NS, "embed"))) else {
                    continue;
                };
                let Some((_, media)) = drels.get(rid) else { continue };
                let Some(data) = read_part_bytes(&mut zip, media) else { continue };
                let Some(from) = anchor.children().find(|n| n.has_tag_name("from")).map(marker) else { continue };
                let to = anchor.children().find(|n| n.has_tag_name("to")).map(marker);
                let size = |e: roxmltree::Node| {
                    let g = |a: &str| e.attribute(a).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                    (g("cx"), g("cy"))
                };
                // The anchor's own size (oneCellAnchor), else the picture's.
                let ext = anchor
                    .children()
                    .find(|n| n.has_tag_name("ext"))
                    .map(size)
                    .or_else(|| pic.descendants().find(|n| n.has_tag_name("xfrm")).and_then(|x| x.children().find(|n| n.has_tag_name("ext"))).map(size));
                let name = pic.descendants().find(|n| n.has_tag_name("cNvPr")).and_then(|n| n.attribute("name")).unwrap_or("").to_string();
                out.push(ImportedPicture { no_print: no_print(anchor), sheet: si, name, data, from, to, ext, camera: camera_of(pic) });
            }
        }
    }
    out
}

fn parse_chart(xml: &str) -> Option<ImportedChart> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let plot = doc.descendants().find(|n| n.has_tag_name("plotArea"))?;
    let chart_groups: Vec<_> = plot.children().filter(|n| n.is_element() && n.tag_name().name().ends_with("Chart")).collect();
    let first = *chart_groups.first()?;
    let stock = crate::stockfunnel::read_kind(&chart_groups);
    let kind_of = |chart: roxmltree::Node| -> Option<ChartKind> {
        Some(match chart.tag_name().name() {
            "barChart" | "bar3DChart" => {
                let dir = chart.children().find(|n| n.has_tag_name("barDir")).and_then(|n| n.attribute("val"));
                if dir == Some("bar") { ChartKind::Bar } else { ChartKind::Column }
            }
            "lineChart" | "line3DChart" => ChartKind::Line,
            "pieChart" | "pie3DChart" => ChartKind::Pie,
            "doughnutChart" => ChartKind::Doughnut,
            "areaChart" | "area3DChart" => ChartKind::Area,
            "scatterChart" => ChartKind::Scatter,
            "radarChart" => ChartKind::Radar,
            "bubbleChart" => ChartKind::Bubble,
            // Read as lines unless `stockfunnel::read_kind` knows the arrangement.
            "stockChart" if stock.is_some() => ChartKind::Line,
            _ => return None,
        })
    };
    let kind = kind_of(first)?;
    let formula = |n: roxmltree::Node, tag: &str| -> Option<String> {
        n.children()
            .find(|c| c.has_tag_name(tag))?
            .descendants()
            .find(|c| c.has_tag_name("f"))
            .and_then(|f| f.text())
            .map(|t| t.trim().to_string())
    };
    let child_val = |n: roxmltree::Node, tag: &str| n.children().find(|c| c.has_tag_name(tag)).and_then(|c| c.attribute("val")).map(str::to_string);
    // Labels showing anything CellX draws; a deleted set shows nothing.
    let labelled = |n: roxmltree::Node| n.children().find(|c| c.has_tag_name("dLbls"))
        .map(|l| ["showVal", "showCatName", "showSerName", "showPercent"].iter().any(|s| matches!(child_val(l, s).as_deref(), Some("1" | "true"))));
    let ax_id = |axis: roxmltree::Node| axis.children().find(|n| n.has_tag_name("axId")).and_then(|n| n.attribute("val")).map(str::to_string);
    // Excel's secondary value axis crosses its category axis at the maximum.
    let secondary_value_axes: Vec<String> = plot.children()
        .filter(|axis| axis.has_tag_name("valAx"))
        .filter(|axis| axis.children().any(|n| n.has_tag_name("crosses") && n.attribute("val") == Some("max")))
        .filter_map(ax_id)
        .collect();
    // Series of one chart are grouped by type and axis in the file, so put them
    // back in their c:order, which is the order of the data range.
    struct Ser { order: usize, labels: bool, name: Option<String>, category: Option<String>, value: Option<String>, size: Option<String>, kind: ChartKind, secondary: bool, errors: Vec<crate::errorbars::ErrorBars> }
    let mut all = Vec::new();
    let mut secondary_axis_id: Option<String> = None;
    let grouping = match child_val(first, "grouping").as_deref() {
        Some("stacked") if kind.stackable() => ChartGrouping::Stacked,
        Some("percentStacked") if kind.stackable() => ChartGrouping::Percent,
        _ => ChartGrouping::Clustered,
    };
    let is_secondary = |group: roxmltree::Node| group.children().filter(|n| n.has_tag_name("axId"))
        .any(|n| n.attribute("val").is_some_and(|id| secondary_value_axes.iter().any(|s| s == id)));
    let primary = chart_groups.iter().copied().find(|g| !is_secondary(*g)).unwrap_or(first);
    // Titles of the first (category or X) and second (value) axis of the primary group.
    let axis_titles: Vec<String> = primary.children().filter(|n| n.has_tag_name("axId")).map(|id| {
        plot.children().find(|axis| axis.tag_name().name().ends_with("Ax") && ax_id(*axis).as_deref() == id.attribute("val"))
            .and_then(|axis| axis.children().find(|n| n.has_tag_name("title")))
            .map(|t| t.descendants().filter(|n| n.has_tag_name("t") || n.has_tag_name("v")).filter_map(|n| n.text()).collect())
            .unwrap_or_default()
    }).collect();
    for group in chart_groups {
        let Some(group_kind) = kind_of(group) else { continue; };
        // CellX cannot mix a radar with other kinds.
        if (group_kind == ChartKind::Radar) != (kind == ChartKind::Radar) { continue; }
        if (group_kind == ChartKind::Bubble) != (kind == ChartKind::Bubble) { continue; }
        let group_axes: Vec<String> = group.children().filter(|n| n.has_tag_name("axId"))
            .filter_map(|n| n.attribute("val").map(str::to_string)).collect();
        let secondary = group_axes.iter().any(|id| secondary_value_axes.contains(id));
        if secondary && secondary_axis_id.is_none() {
            secondary_axis_id = group_axes.iter().find(|id| secondary_value_axes.contains(id)).cloned();
        }
        for ser in group.children().filter(|n| n.has_tag_name("ser")) {
            let order = ser.children().find(|n| n.has_tag_name("order")).and_then(|n| n.attribute("val"))
                .and_then(|v| v.parse().ok()).unwrap_or(all.len());
            all.push(Ser {
                order,
                labels: labelled(ser).or_else(|| labelled(group)).unwrap_or(false),
                name: formula(ser, "tx"),
                category: formula(ser, "cat").or_else(|| formula(ser, "xVal")),
                value: formula(ser, "val").or_else(|| formula(ser, "yVal")),
                size: formula(ser, "bubbleSize"),
                kind: group_kind,
                secondary,
                errors: crate::errorbars::read(ser, group_kind),
            });
        }
    }
    all.sort_by_key(|s| s.order);
    // One switch for the whole chart: on only when every series has labels.
    let data_labels = !all.is_empty() && all.iter().all(|s| s.labels);
    let mut names = Vec::new();
    let mut categories = Vec::new();
    let mut values = Vec::new();
    let mut sizes = Vec::new();
    let mut series_kinds = Vec::new();
    let mut secondary_axis_series = Vec::new();
    let mut error_bars = Vec::new();
    for s in all {
        names.extend(s.name);
        sizes.extend(s.size);
        categories.extend(s.category);
        let Some(value) = s.value else { continue; };
        values.push(value);
        series_kinds.push(if s.kind == kind { None } else { Some(s.kind) });
        if s.secondary { secondary_axis_series.push(values.len() - 1); }
        error_bars.extend(s.errors.into_iter().map(|b| crate::errorbars::ErrorBars { series: values.len() - 1, ..b }));
    }
    let chart_el = doc.descendants().find(|n| n.has_tag_name("chart"))?;
    let title = chart_el.children().find(|n| n.has_tag_name("title"))
        .map(|t| t.descendants().filter(|n| n.has_tag_name("t")).filter_map(|n| n.text()).collect::<String>())
        .unwrap_or_default();
    let legend = chart_el.children().any(|n| n.has_tag_name("legend"));
    let secondary_axis = secondary_axis_id.as_ref().and_then(|id| plot.children().find(|axis| {
        axis.has_tag_name("valAx") && axis.children().find(|n| n.has_tag_name("axId")).and_then(|n| n.attribute("val")) == Some(id.as_str())
    }));
    // A stock chart has no series of another type or axis of its own.
    if stock.is_some() {
        series_kinds.clear();
        secondary_axis_series.clear();
        error_bars.clear();
    }
    // Only while the plot is the one CellX wrote, with numbers and no cells; a
    // stock chart written as a line chart says so as well.
    let source = ChartSource::read(&doc).filter(|s| match s.kind {
        k if k.stock() => stock.is_none() && kind == ChartKind::Line,
        ChartKind::Funnel => kind == ChartKind::Bar && values.is_empty(),
        _ => kind == ChartKind::Column && values.is_empty(),
    });
    let kind = stock.unwrap_or(kind);
    let (kind, grouping, data_labels) = match &source {
        Some(s) => (s.kind, ChartGrouping::Clustered, s.data_labels),
        None => (kind, grouping, data_labels),
    };
    let axis_bound = |name: &str| secondary_axis.and_then(|axis| axis.descendants().find(|n| n.has_tag_name(name))).and_then(|n| n.attribute("val")).and_then(|v| v.parse::<f64>().ok());
    Some(ImportedChart {
        no_print: false, sheet: 0, kind, title, legend, names, categories, values, sizes,
        from: Marker { col: 0, col_off: 0, row: 0, row_off: 0 },
        to: None, ext: None,
        trendline: plot.descendants().any(|n| n.has_tag_name("trendline")),
        series_kinds: if series_kinds.iter().all(|k| k.is_none()) { Vec::new() } else { series_kinds },
        secondary_axis_series,
        secondary_axis_min: axis_bound("min").filter(|_| stock.is_none()),
        secondary_axis_max: axis_bound("max").filter(|_| stock.is_none()),
        show_hidden: chart_el.children().find(|n| n.has_tag_name("plotVisOnly"))
            .and_then(|n| n.attribute("val")).is_some_and(|v| v == "0" || v == "false"),
        grouping, data_labels,
        category_axis_title: axis_titles.first().cloned().unwrap_or_default(),
        value_axis_title: axis_titles.get(1).cloned().unwrap_or_default(),
        error_bars, source, raw: None, parts: Vec::new(), frame: Frame::default(),
    })
}

/// Sheet settings IronCalc does not read: outline levels, protection, editable
/// ranges (and cells whose style is unlocked) and page setup.
pub struct SheetOptionsXml {
    pub sheet: usize,
    pub outline_rows: Vec<(i32, u8)>,
    pub outline_cols: Vec<(i32, u8)>,
    pub protection: Option<SheetProtection>,
    pub unlocked: Vec<CellRange>,
    pub page: Option<PageSetup>,
    pub view: Option<crate::page_view::SheetPageView>,
}

/// A worksheet's XML without its cell data (`<sheetData>…</sheetData>`), and
/// that cell data. The cells are what IronCalc reads; CellX needs the small rest
/// as a tree and only a few attributes of the cells, so the cells are scanned
/// as a stream instead of being built into a tree of millions of nodes.
fn split_sheet_data(xml: &str) -> (std::borrow::Cow<'_, str>, &str) {
    use std::borrow::Cow;
    // The opening tag, with or without a namespace prefix.
    let Some(open) = xml.match_indices("sheetData").map(|(i, _)| i).find(|&i| {
        let before = xml[..i].rfind('<').map(|lt| &xml[lt + 1..i]);
        matches!(before, Some(p) if p.is_empty() || (p.ends_with(':') && !p.contains(['/', ' ', '>'])))
    }) else {
        return (Cow::Borrowed(xml), "");
    };
    let start = xml[..open].rfind('<').unwrap_or(open);
    let Some(gt) = xml[open..].find('>').map(|i| open + i) else { return (Cow::Borrowed(xml), "") };
    if xml.as_bytes()[gt - 1] == b'/' {
        let mut rest = String::with_capacity(xml.len());
        rest.push_str(&xml[..start]);
        rest.push_str(&xml[gt + 1..]);
        return (Cow::Owned(rest), "");
    }
    let Some(close) = xml.rfind("sheetData>").filter(|&i| i > gt) else { return (Cow::Borrowed(xml), "") };
    let Some(close_start) = xml[..close].rfind("</") else { return (Cow::Borrowed(xml), "") };
    let mut rest = String::with_capacity(start + xml.len() - close);
    rest.push_str(&xml[..start]);
    rest.push_str(&xml[close + "sheetData>".len()..]);
    (Cow::Owned(rest), &xml[gt + 1..close_start])
}

/// From the cell data of a worksheet: the outline level of each row that has
/// one, and the cells whose style is in `unlocked_xf`.
fn scan_sheet_data(data: &str, unlocked_xf: &std::collections::HashSet<usize>) -> (Vec<(i32, u8)>, Vec<(i32, i32)>) {
    use quick_xml::events::Event;
    let mut outline = Vec::new();
    let mut unlocked = Vec::new();
    // Most sheets have neither: one fast search instead of a scan of every cell.
    if unlocked_xf.is_empty() && !data.contains("outlineLevel") {
        return (outline, unlocked);
    }
    let mut reader = quick_xml::Reader::from_str(data);
    reader.config_mut().check_end_names = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => match e.local_name().as_ref() {
                "row" => {
                    let (mut r, mut level) = (0, None);
                    for a in e.attributes().flatten() {
                        match a.key.local_name().as_ref() {
                            "r" => r = a.value.parse::<i32>().unwrap_or(0),
                            "outlineLevel" => level = a.value.parse::<u8>().ok(),
                            _ => {}
                        }
                    }
                    if let Some(l) = level {
                        if l > 0 && r > 0 {
                            outline.push((r, l));
                        }
                    }
                }
                "c" if !unlocked_xf.is_empty() => {
                    let (mut style, mut at) = (0usize, None);
                    for a in e.attributes().flatten() {
                        match a.key.local_name().as_ref() {
                            "s" => style = a.value.parse::<usize>().unwrap_or(0),
                            "r" => at = parse_cell(&a.value),
                            _ => {}
                        }
                    }
                    if unlocked_xf.contains(&style) {
                        if let Some(cell) = at {
                            unlocked.push(cell);
                        }
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    (outline, unlocked)
}

/// A worksheet of the package without its cells, with what CellX needs of them.
pub(crate) struct SheetXml {
    pub sheet: usize,
    /// The XML without the cell data.
    pub rest: String,
    /// The whole XML, of a sheet whose cells hold data tables.
    pub with_tables: Option<String>,
    outline_rows: Vec<(i32, u8)>,
    unlocked_cells: Vec<(i32, i32)>,
    /// Row attributes CellX does not know.
    pub row_flags: crate::keep::Flags,
}

/// Reads every worksheet once. The XML of a large sheet takes longer to
/// unpack than all that CellX looks for in it, so the readers of its parts
/// share this.
pub(crate) fn read_sheets(xlsx: &[u8]) -> Vec<SheetXml> {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(xlsx)) else { return Vec::new() };
    let parts = sheet_part_names(&mut zip);
    // Styles whose protection is locked="0".
    let unlocked_xf: std::collections::HashSet<usize> = read_part(&mut zip, "xl/styles.xml")
        .and_then(|x| {
            let doc = roxmltree::Document::parse(&x).ok()?;
            let xfs = doc.descendants().find(|n| n.has_tag_name("cellXfs"))?;
            Some(
                xfs.children()
                    .filter(|n| n.has_tag_name("xf"))
                    .enumerate()
                    .filter(|(_, xf)| {
                        xf.children().any(|c| c.has_tag_name("protection") && matches!(c.attribute("locked"), Some("0") | Some("false")))
                    })
                    .map(|(i, _)| i)
                    .collect(),
            )
        })
        .unwrap_or_default();
    let mut out = Vec::new();
    for (sheet, part) in parts.iter().enumerate() {
        let Some(xml) = read_part(&mut zip, part) else { continue };
        let (rest, data) = split_sheet_data(&xml);
        let (outline_rows, unlocked_cells) = scan_sheet_data(data, &unlocked_xf);
        let row_flags = crate::keep::row_flags(data);
        let has_tables = data.contains("t=\"dataTable\"");
        let rest = rest.into_owned();
        out.push(SheetXml { sheet, rest, with_tables: has_tables.then_some(xml), outline_rows, unlocked_cells, row_flags });
    }
    out
}

pub(crate) fn read_sheet_options(xlsx: &[u8], sheets: &[SheetXml]) -> Vec<SheetOptionsXml> {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(xlsx)) else { return Vec::new() };
    let Some(wb_xml) = read_part(&mut zip, "xl/workbook.xml") else { return Vec::new() };
    let Ok(wb_doc) = roxmltree::Document::parse(&wb_xml) else { return Vec::new() };
    // Print titles: _xlnm.Print_Titles = Sheet1!$A:$B,Sheet1!$1:$2.
    let mut titles = std::collections::HashMap::new();
    let mut areas: std::collections::HashMap<usize, Vec<CellRange>> = std::collections::HashMap::new();
    for dn in wb_doc.descendants().filter(|n| n.has_tag_name("definedName")) {
        let name = dn.attribute("name");
        let Some(i) = dn.attribute("localSheetId").and_then(|v| v.parse::<usize>().ok()) else { continue };
        let text = dn.text().unwrap_or("");
        if name == Some("_xlnm.Print_Area") {
            let all: Vec<CellRange> = split_areas(text).into_iter().filter_map(parse_print_area).collect();
            if !all.is_empty() {
                areas.insert(i, all);
            }
        } else if name == Some("_xlnm.Print_Titles") {
            titles.insert(i, (parse_title_rows(text), parse_title_cols(text)));
        }
    }
    let mut out = Vec::new();
    for SheetXml { sheet: si, rest, outline_rows, unlocked_cells, .. } in sheets {
        let si = *si;
        let Ok(doc) = roxmltree::Document::parse(rest) else { continue };
        let root = doc.root_element();
        let mut o = SheetOptionsXml { sheet: si, outline_rows: vec![], outline_cols: vec![], protection: None, unlocked: vec![], page: None, view: None };
        o.outline_rows = outline_rows.clone();
        if let Some(cols) = root.children().find(|n| n.has_tag_name("cols")) {
            for c in cols.children().filter(|n| n.has_tag_name("col")) {
                let (Some(a), Some(b)) = (c.attribute("min").and_then(|v| v.parse::<i32>().ok()), c.attribute("max").and_then(|v| v.parse::<i32>().ok())) else { continue };
                if let Some(l) = c.attribute("outlineLevel").and_then(|v| v.parse::<u8>().ok()).filter(|l| *l > 0) {
                    for i in a..=b.min(a + 16384) {
                        o.outline_cols.push((i, l));
                    }
                }
            }
        }
        if let Some(sp) = root.children().find(|n| n.has_tag_name("sheetProtection")) {
            if matches!(sp.attribute("sheet"), Some("1") | Some("true")) {
                let allowed = |k: &str, default_protected: bool| match sp.attribute(k) {
                    Some("0") | Some("false") => true,
                    Some(_) => false,
                    None => !default_protected,
                };
                o.protection = Some(SheetProtection {
                    sheet: si as u32,
                    password_hash: sp.attribute("password").map(str::to_string),
                    options: crate::sheetopts::ProtectOptions {
                        format_cells: allowed("formatCells", true),
                        format_columns: allowed("formatColumns", true),
                        format_rows: allowed("formatRows", true),
                        insert_rows: allowed("insertRows", true),
                        insert_columns: allowed("insertColumns", true),
                        delete_rows: allowed("deleteRows", true),
                        delete_columns: allowed("deleteColumns", true),
                        sort: allowed("sort", true),
                        auto_filter: allowed("autoFilter", true),
                    },
                    other: sp
                        .attributes()
                        .filter(|a| a.namespace().is_none() && !PROTECTION_READ.contains(&a.name()))
                        .map(|a| (a.name().to_string(), a.value().to_string()))
                        .collect(),
                });
            }
        }
        for pr in root.descendants().filter(|n| n.has_tag_name("protectedRange")) {
            for part in pr.attribute("sqref").unwrap_or("").split_whitespace() {
                if let Some((_, r0, c0, r1, c1)) = crate::extras::parse_range(part) {
                    o.unlocked.push(CellRange { r0, c0, r1, c1 });
                }
            }
        }
        // Unlocked cells become runs down each column.
        let mut unlocked_cells = unlocked_cells.clone();
        unlocked_cells.sort_by_key(|(r, c)| (*c, *r));
        let mut i = 0;
        while i < unlocked_cells.len() {
            let (r0, c) = unlocked_cells[i];
            let mut r1 = r0;
            while i + 1 < unlocked_cells.len() && unlocked_cells[i + 1] == (r1 + 1, c) {
                r1 += 1;
                i += 1;
            }
            // Saving writes both the cells' own setting and the range.
            let run = CellRange { r0, c0: c, r1, c1: c };
            if !o.unlocked.iter().any(|u| u.contains(r0, c) && u.contains(r1, c)) {
                o.unlocked.push(run);
            }
            i += 1;
        }
        let fit_to_page = root
            .descendants()
            .find(|n| n.has_tag_name("pageSetUpPr"))
            .is_some_and(|n| matches!(n.attribute("fitToPage"), Some("1") | Some("true")));
        o.view = crate::page_view::parse_view(root);
        let mut page = parse_page(root, si as u32, fit_to_page);
        (page.title_rows, page.title_cols) = titles.get(&si).copied().unwrap_or_default();
        page.print_area = areas.get(&si).map(|a| a[0]);
        page.more_print_areas = areas.get(&si).map(|a| a[1..].to_vec()).unwrap_or_default();
        if !page.is_default() {
            o.page = Some(page);
        }
        out.push(o);
    }
    out
}

fn parse_cell(s: &str) -> Option<(i32, i32)> {
    let split = s.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = s.split_at(split);
    let mut col = 0i32;
    for ch in letters.chars() {
        col = col * 26 + (ch.to_ascii_uppercase() as i32 - 'A' as i32 + 1);
    }
    Some((digits.parse().ok()?, col))
}

pub(crate) fn parse_auto_filter(af: roxmltree::Node, si: u32) -> Option<AutoFilter> {
            let (_, r0, c0, r1, c1) = crate::extras::parse_range(af.attribute("ref")?)?;
            let mut columns = Vec::new();
            for fc in af.children().filter(|n| n.has_tag_name("filterColumn")) {
                let col = c0 + fc.attribute("colId").and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
                if let Some(fs) = fc.children().find(|n| n.has_tag_name("filters")) {
                    let mut values: Vec<String> = fs
                        .children()
                        .filter(|n| n.has_tag_name("filter"))
                        .filter_map(|n| n.attribute("val").map(str::to_string))
                        .collect();
                    if fs.attribute("blank") == Some("1") {
                        values.push(String::new());
                    }
                    columns.push(ColumnFilter { col, values: Some(values), conditions: vec![], and: true, color: None });
                } else if let Some(cfs) = fc.children().find(|n| n.has_tag_name("customFilters")) {
                    let conditions = cfs
                        .children()
                        .filter(|n| n.has_tag_name("customFilter"))
                        .map(|n| {
                            let val = n.attribute("val").unwrap_or("").to_string();
                            let op = n.attribute("operator").unwrap_or("equal");
                            let (op, value) = match op {
                                "notEqual" if val.starts_with('*') && val.ends_with('*') && val.len() > 1 => {
                                    (FilterOp::NotContains, val[1..val.len() - 1].to_string())
                                }
                                "notEqual" => (FilterOp::NotEqual, val),
                                "greaterThan" => (FilterOp::GreaterThan, val),
                                "greaterThanOrEqual" => (FilterOp::GreaterThanOrEqual, val),
                                "lessThan" => (FilterOp::LessThan, val),
                                "lessThanOrEqual" => (FilterOp::LessThanOrEqual, val),
                                _ if val.starts_with('*') && val.ends_with('*') && val.len() > 1 => {
                                    (FilterOp::Contains, val[1..val.len() - 1].to_string())
                                }
                                _ if val.ends_with('*') && !val.starts_with('*') => (FilterOp::BeginsWith, val[..val.len() - 1].to_string()),
                                _ if val.starts_with('*') && !val.ends_with('*') => (FilterOp::EndsWith, val[1..].to_string()),
                                _ => (FilterOp::Equal, val),
                            };
                            FilterCondition { op, value }
                        })
                        .collect();
                    columns.push(ColumnFilter { col, values: None, conditions, and: cfs.attribute("and") == Some("1"), color: None });
                } else if let Some(c) = fc.children().find(|n| n.has_tag_name("colorFilter")) {
                    // The colour itself is looked up once the file's formats are known.
                    if let Some(dxf) = c.attribute("dxfId").and_then(|v| v.parse().ok()) {
                        let font = matches!(c.attribute("cellColor"), Some("0" | "false"));
                        let color = Some(crate::color_filter::ColorKey { font, color: None, dxf: Some(dxf) });
                        columns.push(ColumnFilter { col, values: None, conditions: vec![], and: true, color });
                    }
                }
            }
            let range = CellRange { r0, c0, r1, c1 };
            Some(AutoFilter { sheet: si, range, columns, sort: crate::sort_state::parse(af, range) })
}

/// What IronCalc's table import misses: style info, filter flag, totals row settings.
pub struct TableMeta {
    pub style: ironcalc_base::types::TableStyleInfo,
    pub has_filters: bool,
    /// (totalsRowLabel, totalsRowFunction) per column.
    pub totals: Vec<(Option<String>, Option<String>)>,
}

pub fn read_table_meta(xlsx: &[u8]) -> HashMap<String, TableMeta> {
    let mut out = HashMap::new();
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(xlsx)) else { return out };
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.to_string()))
        .filter(|n| n.starts_with("xl/tables/") && n.ends_with(".xml"))
        .collect();
    for part in names {
        let Some(xml) = read_part(&mut zip, &part) else { continue };
        let Ok(doc) = roxmltree::Document::parse(&xml) else { continue };
        let root = doc.root_element();
        let Some(name) = root.attribute("name") else { continue };
        let flag = |n: roxmltree::Node, k: &str, d: bool| n.attribute(k).map(|v| v == "1" || v == "true").unwrap_or(d);
        let style = match root.children().find(|n| n.has_tag_name("tableStyleInfo")) {
            Some(si) => ironcalc_base::types::TableStyleInfo {
                name: si.attribute("name").map(str::to_string),
                show_first_column: flag(si, "showFirstColumn", false),
                show_last_column: flag(si, "showLastColumn", false),
                show_row_stripes: flag(si, "showRowStripes", true),
                show_column_stripes: flag(si, "showColumnStripes", false),
            },
            None => ironcalc_base::types::TableStyleInfo {
                name: None,
                show_first_column: false,
                show_last_column: false,
                show_row_stripes: true,
                show_column_stripes: false,
            },
        };
        let totals = root
            .descendants()
            .filter(|n| n.has_tag_name("tableColumn"))
            .map(|c| (c.attribute("totalsRowLabel").map(str::to_string), c.attribute("totalsRowFunction").map(str::to_string)))
            .collect();
        let has_filters = root.children().any(|n| n.has_tag_name("autoFilter"));
        out.insert(name.to_string(), TableMeta { style, has_filters, totals });
    }
    out
}

/// The filter of a table part (xl/tables/*.xml) by table name.
pub fn read_table_filter(xlsx: &[u8], name: &str) -> Option<AutoFilter> {
    let mut zip = zip::ZipArchive::new(Cursor::new(xlsx)).ok()?;
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.to_string()))
        .filter(|n| n.starts_with("xl/tables/") && n.ends_with(".xml"))
        .collect();
    for part in names {
        let Some(xml) = read_part(&mut zip, &part) else { continue };
        let Ok(doc) = roxmltree::Document::parse(&xml) else { continue };
        let root = doc.root_element();
        if root.attribute("name").is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            return root.children().find(|n| n.has_tag_name("autoFilter")).and_then(|af| parse_auto_filter(af, 0));
        }
    }
    None
}

/// AutoFilter and data validation rules of every sheet, read from the sheet XML.
/// (sheet, pivot table definition, its cache definition) of every pivot table.
pub(crate) fn read_pivot_tables(xlsx: &[u8]) -> Vec<(u32, String, String)> {
    let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(xlsx)) else { return Vec::new() };
    if !zip.file_names().any(|n| n.is_ok_and(|n| n.starts_with("xl/pivotTables/"))) {
        return Vec::new();
    }
    let Some(wb_xml) = read_part(&mut zip, "xl/workbook.xml") else { return Vec::new() };
    let wb_rels = rels_of(&mut zip, "xl/workbook.xml");
    let Ok(wb_doc) = roxmltree::Document::parse(&wb_xml) else { return Vec::new() };
    let parts: Vec<String> = wb_doc
        .descendants()
        .filter(|n| n.has_tag_name("sheet"))
        .filter_map(|n| n.attribute((R_NS, "id")).and_then(|id| wb_rels.get(id)).map(|(_, t)| t.clone()))
        .collect();
    let mut out = Vec::new();
    for (si, part) in parts.iter().enumerate() {
        let rels = rels_of(&mut zip, part);
        let mut tables: Vec<String> = rels.values().filter(|(k, _)| k == "pivotTable").map(|(_, t)| t.clone()).collect();
        tables.sort();
        for t in tables {
            let Some(txml) = read_part(&mut zip, &t) else { continue };
            let trels = rels_of(&mut zip, &t);
            let Some((_, cache)) = trels.values().find(|(k, _)| k == "pivotCacheDefinition") else { continue };
            let Some(cxml) = read_part(&mut zip, cache) else { continue };
            out.push((si as u32, txml, cxml));
        }
    }
    out
}

/// The worksheet parts in sheet order, without chart sheets and the like.
pub(crate) fn sheet_part_names<R: Read + std::io::Seek>(zip: &mut zip::ZipArchive<R>) -> Vec<String> {
    let Some(wb_xml) = read_part(zip, "xl/workbook.xml") else { return Vec::new() };
    let wb_rels = rels_of(zip, "xl/workbook.xml");
    let Ok(wb_doc) = roxmltree::Document::parse(&wb_xml) else { return Vec::new() };
    wb_doc
        .descendants()
        .filter(|n| n.has_tag_name("sheet"))
        .filter_map(|n| n.attribute((R_NS, "id")).and_then(|id| wb_rels.get(id)).filter(|(kind, _)| kind == "worksheet").map(|(_, t)| t.clone()))
        .collect()
}

/// The worksheet XML (without its cells) of the sheets whose XML mentions `marker`.
pub(crate) fn sheet_xmls<'a>(sheets: &'a [SheetXml], marker: &'a str) -> impl Iterator<Item = (u32, &'a str)> {
    sheets.iter().filter(move |s| s.rest.contains(marker)).map(|s| (s.sheet as u32, s.rest.as_str()))
}

pub(crate) fn read_sheet_rules(sheets: &[SheetXml]) -> Vec<(usize, Option<AutoFilter>, Vec<Validation>)> {
    let mut out = Vec::new();
    for SheetXml { sheet: si, rest, .. } in sheets {
        let si = *si;
        if !rest.contains("<autoFilter") && !rest.contains("<dataValidation") {
            continue;
        }
        let Ok(doc) = roxmltree::Document::parse(rest) else { continue };
        let root = doc.root_element();
        let filter = root.children().find(|n| n.has_tag_name("autoFilter")).and_then(|af| parse_auto_filter(af, si as u32));
        let mut validations = Vec::new();
        for dv in root.descendants().filter(|n| n.is_element() && n.tag_name().name() == "dataValidation") {
            let attr = |k: &str| dv.attribute(k).unwrap_or("").to_string();
            let flag = |k: &str, default: bool| dv.attribute(k).map(|v| v == "1" || v == "true").unwrap_or(default);
            let kind = match dv.attribute("type").unwrap_or("none") {
                "whole" => ValidationKind::WholeNumber,
                "decimal" => ValidationKind::Decimal,
                "list" => ValidationKind::List,
                "date" => ValidationKind::Date,
                "time" => ValidationKind::Time,
                "textLength" => ValidationKind::TextLength,
                "custom" => ValidationKind::Custom,
                _ => ValidationKind::Any,
            };
            let op = match dv.attribute("operator").unwrap_or("between") {
                "notBetween" => ValidationOp::NotBetween,
                "equal" => ValidationOp::Equal,
                "notEqual" => ValidationOp::NotEqual,
                "greaterThan" => ValidationOp::GreaterThan,
                "lessThan" => ValidationOp::LessThan,
                "greaterThanOrEqual" => ValidationOp::GreaterThanOrEqual,
                "lessThanOrEqual" => ValidationOp::LessThanOrEqual,
                _ => ValidationOp::Between,
            };
            // One in the worksheet's extLst (a list on another sheet, from Excel
            // 2010 on) has its formula in `<xm:f>` and its cells in `<xm:sqref>`.
            let text = |n: roxmltree::Node| {
                let n = n.children().find(|c| c.tag_name().name() == "f").unwrap_or(n);
                n.children().filter(|c| c.is_text()).filter_map(|c| c.text()).collect::<String>()
            };
            let formula = |tag: &str| dv.children().find(|n| n.tag_name().name() == tag).map(text).unwrap_or_default();
            let range = match dv.children().find(|n| n.tag_name().name() == "sqref") {
                Some(n) => text(n).trim().to_string(),
                None => attr("sqref"),
            };
            if range.trim().is_empty() {
                continue;
            }
            validations.push(Validation {
                sheet: si as u32,
                range,
                kind,
                op,
                formula1: formula("formula1"),
                formula2: formula("formula2"),
                allow_blank: flag("allowBlank", false),
                in_cell_dropdown: !flag("showDropDown", false),
                show_input: flag("showInputMessage", false),
                input_title: attr("promptTitle"),
                input_message: attr("prompt"),
                show_error: flag("showErrorMessage", false),
                error_style: match dv.attribute("errorStyle") {
                    Some("warning") => ErrorStyle::Warning,
                    Some("information") => ErrorStyle::Information,
                    _ => ErrorStyle::Stop,
                },
                error_title: attr("errorTitle"),
                error_message: attr("error"),
            });
        }
        out.push((si, filter, validations));
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn sheet_data_is_split_off_and_scanned() {
        let xml = r#"<worksheet xmlns="x"><cols><col min="2" max="2" outlineLevel="1"/></cols><sheetData><row r="1"><c r="A1" s="3"><v>1</v></c></row><row r="2" outlineLevel="2" hidden="1"><c r="B2"><f>A1&lt;2</f></c></row></sheetData><autoFilter ref="A1:B2"/></worksheet>"#;
        let (rest, data) = split_sheet_data(xml);
        assert_eq!(rest, r#"<worksheet xmlns="x"><cols><col min="2" max="2" outlineLevel="1"/></cols><autoFilter ref="A1:B2"/></worksheet>"#);
        assert!(data.starts_with("<row r=\"1\">") && data.ends_with("</row>"));
        let unlocked: std::collections::HashSet<usize> = [3].into_iter().collect();
        assert_eq!(scan_sheet_data(data, &unlocked), (vec![(2, 2)], vec![(1, 1)]));
        let none = std::collections::HashSet::new();
        assert_eq!(scan_sheet_data(data, &none), (vec![(2, 2)], vec![]));
        // A prefix, an empty sheetData, and none at all.
        let (rest, data) = split_sheet_data(r#"<x:worksheet><x:sheetData><x:row r="4" outlineLevel="1"/></x:sheetData><x:cols/></x:worksheet>"#);
        assert_eq!((rest.as_ref(), data), (r#"<x:worksheet><x:cols/></x:worksheet>"#, r#"<x:row r="4" outlineLevel="1"/>"#));
        assert_eq!(scan_sheet_data(data, &none).0, vec![(4, 1)]);
        let (rest, data) = split_sheet_data(r#"<worksheet><sheetData/><cols/></worksheet>"#);
        assert_eq!((rest.as_ref(), data), ("<worksheet><cols/></worksheet>", ""));
        let (rest, data) = split_sheet_data("<worksheet><cols/></worksheet>");
        assert_eq!((rest.as_ref(), data), ("<worksheet><cols/></worksheet>", ""));
    }

    use super::*;

    #[test]
    fn chart_import_retains_original_xml_with_secondary_axis_and_hidden_row_policy() {
        use std::io::Write;

        let mut bytes = Cursor::new(Vec::new());
        {
            let mut zip = zip::ZipWriter::new(&mut bytes);
            let options = SimpleFileOptions::default();
            let files = [
                ("xl/workbook.xml", r#"<?xml version="1.0"?><workbook xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
                ("xl/_rels/workbook.xml.rels", r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
                ("xl/worksheets/sheet1.xml", r#"<worksheet xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><drawing r:id="rId1"/></worksheet>"#),
                ("xl/worksheets/_rels/sheet1.xml.rels", r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#),
                ("xl/drawings/drawing1.xml", r#"<xdr:wsDr xmlns:xdr="http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><xdr:twoCellAnchor><xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>0</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>8</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>20</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to><xdr:graphicFrame><xdr:nvGraphicFramePr/><xdr:xfrm/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="rId1"/></a:graphicData></a:graphic></xdr:graphicFrame></xdr:twoCellAnchor></xdr:wsDr>"#),
                ("xl/drawings/_rels/drawing1.xml.rels", r#"<Relationships><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/></Relationships>"#),
            ];
            for (name, content) in files {
                zip.start_file(name, options).unwrap();
                zip.write_all(content.as_bytes()).unwrap();
            }
            let chart = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:barDir val="col"/><c:ser><c:val><c:numRef><c:f>Sheet1!$B$1:$B$3</c:f></c:numRef></c:val></c:ser><c:axId val="10"/><c:axId val="20"/></c:barChart><c:lineChart><c:ser><c:val><c:numRef><c:f>Sheet1!$C$1:$C$3</c:f></c:numRef></c:val></c:ser><c:axId val="20"/><c:axId val="30"/></c:lineChart><c:valAx><c:axId val="30"/><c:crossAx val="20"/></c:valAx></c:plotArea><c:plotVisOnly val="0"/></c:chart></c:chartSpace>"#;
            zip.start_file("xl/charts/chart1.xml", options).unwrap();
            zip.write_all(chart.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        let charts = read_charts(bytes.get_ref());
        assert_eq!(charts.len(), 1);
        let original = charts[0].raw.as_deref().expect("original chart XML should be retained");
        assert!(original.contains(r#"<c:plotVisOnly val="0"/>"#));
        assert!(original.contains(r#"<c:lineChart>"#), "secondary chart group must remain in raw XML");
        assert!(original.contains(r#"<c:axId val="30"/>"#), "secondary axis references must remain intact");
    }

    #[test]
    fn resolves_relative_targets() {
        assert_eq!(resolve("xl/worksheets", "../drawings/drawing1.xml"), "xl/drawings/drawing1.xml");
        assert_eq!(resolve("xl", "worksheets/sheet1.xml"), "xl/worksheets/sheet1.xml");
        assert_eq!(resolve("xl", "/xl/worksheets/sheet1.xml"), "xl/worksheets/sheet1.xml");
    }
}
