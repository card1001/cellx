//! 붙여넣기 확장: 연결하여 붙여넣기, 메모·댓글과 유효성 검사만 붙여넣기,
//! 그리고 웹 페이지·Excel의 HTML 표 붙여넣기.

use ironcalc_base::expressions::types::Area;
use ironcalc_base::types::{Alignment, Color, HorizontalAlignment, Link};
use serde::Deserialize;

use crate::datatools::{sqref_parts, Validation};
use crate::objects::range_a1;
use crate::objects::{value_input, PasteOp, PasteSpecial, PasteWhat};
use crate::refs::{self, column_name};
use crate::sheetopts::Guard;
use crate::value::Scalar;
use crate::workbook::{quote_sheet, CellRange, RecalcStats, Workbook};
use crate::{CellxError, Result};

/// Cells one paste of links or of an HTML table may write.
const MAX_CELLS: i64 = 200_000;
const MAX_MERGES: usize = 5_000;
/// Excel's limit of characters in a cell.
const MAX_TEXT: usize = 32_767;

/// A table read from the HTML on the clipboard. It carries values only: there
/// is no way to express a formula.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PasteTable {
    #[serde(default)]
    pub rows: i32,
    #[serde(default)]
    pub cols: i32,
    #[serde(default)]
    pub cells: Vec<PasteCell>,
    #[serde(default)]
    pub merges: Vec<PasteMerge>,
}

/// One cell of a [`PasteTable`], at offsets from the paste position.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct PasteCell {
    pub r: i32,
    pub c: i32,
    /// The text of the cell, used when it is neither a number nor a boolean.
    pub text: String,
    pub number: Option<f64>,
    /// `number` is a date serial of the 1900 system.
    pub date: bool,
    pub boolean: Option<bool>,
    pub num_fmt: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub wrap: bool,
    /// `#RRGGBB`.
    pub color: Option<String>,
    pub fill: Option<String>,
    /// `left`, `center` or `right`.
    pub align: Option<String>,
    /// A web or mail address; anything else is dropped.
    pub link: Option<String>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct PasteMerge {
    pub r: i32,
    pub c: i32,
    pub h: i32,
    pub w: i32,
}

fn hex_color(c: Option<&String>) -> Option<Color> {
    let c = c?;
    let ok = c.len() == 7 && c.starts_with('#') && c[1..].bytes().all(|b| b.is_ascii_hexdigit());
    ok.then(|| Color::Rgb(c.to_ascii_uppercase()))
}

fn safe_link(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

/// How to enter `text` so that it stays that text: not a formula, a number, a
/// date or a boolean.
fn literal(text: &str) -> String {
    let plain = text.chars().next().is_some_and(char::is_alphabetic)
        && !text.chars().any(|c| c.is_ascii_digit())
        && !text.eq_ignore_ascii_case("true")
        && !text.eq_ignore_ascii_case("false");
    if plain || text.is_empty() {
        text.to_string()
    } else {
        format!("'{text}")
    }
}

impl Workbook {
    /// The parts of 선택하여 붙여넣기 that do not move values or styles.
    pub(crate) fn paste_part(
        &mut self,
        src_sheet: u32,
        src: CellRange,
        cut: bool,
        sheet: u32,
        at: (i32, i32),
        opts: PasteSpecial,
    ) -> Result<RecalcStats> {
        if cut {
            return Err(CellxError::Calc("잘라낸 셀은 이렇게 붙여넣을 수 없습니다. 복사한 뒤 사용하세요".into()));
        }
        let (h, w) = (src.r1 - src.r0 + 1, src.c1 - src.c0 + 1);
        let (th, tw) = if opts.transpose { (w, h) } else { (h, w) };
        let target = CellRange { r0: at.0, c0: at.1, r1: at.0 + th - 1, c1: at.1 + tw - 1 };
        if target.r1 > refs::LAST_ROW || target.c1 > refs::LAST_COL {
            return Err(CellxError::Calc("붙여넣을 영역이 시트를 벗어납니다".into()));
        }
        match opts.what {
            PasteWhat::Link => self.paste_link(src_sheet, src, sheet, target, opts),
            PasteWhat::Comments => {
                self.guard(sheet, target, Guard::Objects)?;
                let start = self.begin();
                self.comments_copy(src_sheet, src, sheet, at, opts.transpose);
                self.commit(start)
            }
            PasteWhat::Validation => {
                self.guard(sheet, target, Guard::FormatCells)?;
                let start = self.begin();
                self.validations_copy(src_sheet, src, sheet, target, opts.transpose);
                self.commit(start)
            }
            _ => Err(CellxError::Calc("지원하지 않는 붙여넣기입니다".into())),
        }
    }

    /// `=Sheet1!A1` in every target cell: relative references for a range and
    /// an absolute one for a single cell, as Excel writes them.
    fn paste_link(&mut self, src_sheet: u32, src: CellRange, sheet: u32, target: CellRange, opts: PasteSpecial) -> Result<RecalcStats> {
        if opts.op != PasteOp::None || opts.skip_blanks || opts.transpose {
            return Err(CellxError::Calc("연결하여 붙여넣기는 다른 붙여넣기 옵션과 함께 쓸 수 없습니다".into()));
        }
        let (h, w) = (src.r1 - src.r0 + 1, src.c1 - src.c0 + 1);
        if h as i64 * w as i64 > MAX_CELLS {
            return Err(CellxError::Calc("한 번에 연결할 수 있는 셀은 200,000개까지입니다".into()));
        }
        self.guard(sheet, target, Guard::Content)?;
        let prefix = if src_sheet == sheet {
            String::new()
        } else {
            let names = self.sheet_names();
            let name = names.get(src_sheet as usize).ok_or_else(|| CellxError::Calc("시트가 없습니다".into()))?;
            let quoted = quote_sheet(name);
            if quoted.starts_with(|c: char| c.is_ascii_digit()) {
                format!("'{quoted}'!")
            } else {
                format!("{quoted}!")
            }
        };
        let single = h == 1 && w == 1;
        self.as_one_step(|wb| {
            for dr in 0..h {
                for dc in 0..w {
                    let (row, col) = (src.r0 + dr, src.c0 + dc);
                    let cell = if single {
                        format!("${}${row}", column_name(col))
                    } else {
                        format!("{}{row}", column_name(col))
                    };
                    wb.write_input(sheet, target.r0 + dr, target.c0 + dc, &format!("={prefix}{cell}"), true)?;
                }
            }
            Ok(())
        })
    }

    /// The target gets the source's rules (and loses its own, also where the
    /// source has none).
    fn validations_copy(&mut self, src_sheet: u32, src: CellRange, sheet: u32, target: CellRange, transpose: bool) {
        let target_of = |r: i32, c: i32| {
            let (dr, dc) = (r - src.r0, c - src.c0);
            if transpose {
                (target.r0 + dc, target.c0 + dr)
            } else {
                (target.r0 + dr, target.c0 + dc)
            }
        };
        let mut copies: Vec<Validation> = Vec::new();
        for v in self.validations(src_sheet) {
            let mut parts = sqref_parts(&v.range);
            parts.sort_by_key(|p| (p.r0, p.c0));
            let Some(anchor) = parts.first().map(|p| (p.r0, p.c0)) else { continue };
            let mut moved: Vec<CellRange> = parts
                .iter()
                .filter_map(|p| {
                    let (r0, c0) = (p.r0.max(src.r0), p.c0.max(src.c0));
                    let (r1, c1) = (p.r1.min(src.r1), p.c1.min(src.c1));
                    (r0 <= r1 && c0 <= c1).then(|| {
                        let (a, b) = (target_of(r0, c0), target_of(r1, c1));
                        CellRange { r0: a.0, c0: a.1, r1: b.0, c1: b.1 }
                    })
                })
                .collect();
            moved.sort_by_key(|p| (p.r0, p.c0));
            let Some(first) = moved.first().map(|p| (p.r0, p.c0)) else { continue };
            // The source cell that lands on the new anchor.
            let (dr, dc) = (first.0 - target.r0, first.1 - target.c0);
            let from = if transpose { (src.r0 + dc, src.c0 + dr) } else { (src.r0 + dr, src.c0 + dc) };
            let shift = |f: &str| {
                if f.is_empty() {
                    return String::new();
                }
                let at_source = refs::offset_refs(&format!("={f}"), from.0 - anchor.0, from.1 - anchor.1);
                let moved = if transpose {
                    refs::transpose_refs(&at_source, from, first)
                } else {
                    refs::offset_refs(&at_source, first.0 - from.0, first.1 - from.1)
                };
                moved.strip_prefix('=').unwrap_or(&moved).to_string()
            };
            let mut copy = v.clone();
            copy.sheet = sheet;
            copy.formula1 = shift(&v.formula1);
            copy.formula2 = shift(&v.formula2);
            copy.range = moved.into_iter().map(range_a1).collect::<Vec<_>>().join(" ");
            copies.push(copy);
        }
        self.cut_validations(sheet, target);
        for v in copies.into_iter().rev() {
            self.push_validation(v);
        }
    }

    /// Pastes a table read from HTML. Nothing in it is entered as a formula.
    /// On a sheet that does not allow formatting only the values are written.
    pub fn paste_table(&mut self, sheet: u32, at_row: i32, at_col: i32, table: &PasteTable) -> Result<RecalcStats> {
        let (h, w) = (table.rows, table.cols);
        if h <= 0 || w <= 0 {
            return Ok(RecalcStats::default());
        }
        if h as i64 * w as i64 > MAX_CELLS || table.merges.len() > MAX_MERGES {
            return Err(CellxError::Calc("붙여넣을 표가 너무 큽니다".into()));
        }
        let target = CellRange { r0: at_row, c0: at_col, r1: at_row.saturating_add(h - 1), c1: at_col.saturating_add(w - 1) };
        if target.r1 > refs::LAST_ROW || target.c1 > refs::LAST_COL {
            return Err(CellxError::Calc("붙여넣을 영역이 시트를 벗어납니다".into()));
        }
        self.guard(sheet, target, Guard::Content)?;
        let format = self.guard(sheet, target, Guard::FormatCells).is_ok();
        let inside = |r: i32, c: i32| r >= 0 && c >= 0 && r < h && c < w;
        let shift_1904 = if self.date1904() { 1462.0 } else { 0.0 };
        let mut grid: Vec<Option<&PasteCell>> = vec![None; (h * w) as usize];
        for cell in &table.cells {
            if inside(cell.r, cell.c) {
                grid[(cell.r * w + cell.c) as usize] = Some(cell);
            }
        }
        self.as_one_step(|wb| {
            let area = Area { sheet, row: target.r0, column: target.c0, width: w, height: h };
            if format {
                wb.um.unmerge_cells(&area)?;
            }
            for r in 0..h {
                for c in 0..w {
                    let input = match grid[(r * w + c) as usize] {
                        None => String::new(),
                        Some(x) => match (x.number.filter(|n| n.is_finite()), x.boolean) {
                            (Some(n), _) => format!("{}", if x.date { n - shift_1904 } else { n }),
                            (_, Some(b)) => value_input(&Scalar::Bool(b)),
                            _ => literal(&x.text.chars().take(MAX_TEXT).collect::<String>()),
                        },
                    };
                    wb.write_input(sheet, at_row + r, at_col + c, &input, true)?;
                }
            }
            if !format {
                return Ok(());
            }
            let mut styles = Vec::with_capacity(h as usize);
            for r in 0..h {
                let mut line = Vec::with_capacity(w as usize);
                for c in 0..w {
                    // Writing the value may have set the quote prefix: keep it.
                    let written = wb.um.get_cell_style(sheet, at_row + r, at_col + c)?;
                    let mut style = ironcalc_base::types::Style { quote_prefix: written.quote_prefix, ..Default::default() };
                    if let Some(x) = grid[(r * w + c) as usize] {
                        if let Some(f) = x.num_fmt.as_ref().filter(|f| !f.is_empty() && f.len() <= 255) {
                            style.num_fmt = f.clone();
                        }
                        let link = x.link.as_deref().is_some_and(safe_link);
                        style.font.b = x.bold;
                        style.font.i = x.italic;
                        style.font.u = x.underline || link;
                        style.font.strike = x.strike;
                        if let Some(color) = hex_color(x.color.as_ref()).or_else(|| link.then(|| Color::Rgb("#0563C1".into()))) {
                            style.font.color = color;
                        }
                        if let Some(fill) = hex_color(x.fill.as_ref()) {
                            style.fill.color = fill;
                        }
                        let horizontal = match x.align.as_deref() {
                            Some("left") => HorizontalAlignment::Left,
                            Some("center") => HorizontalAlignment::Center,
                            Some("right") => HorizontalAlignment::Right,
                            _ => HorizontalAlignment::General,
                        };
                        if horizontal != HorizontalAlignment::General || x.wrap {
                            style.alignment = Some(Alignment { horizontal, wrap_text: x.wrap, ..Default::default() });
                        }
                    }
                    line.push(style);
                }
                styles.push(line);
            }
            wb.select(sheet, target)?;
            wb.um.on_paste_styles(&styles)?;
            for x in grid.iter().flatten() {
                if let Some(url) = x.link.as_deref().filter(|u| safe_link(u)) {
                    let link = Link::External { target: url.to_string(), tooltip: None };
                    wb.um.set_cell_link(sheet, at_row + x.r, at_col + x.c, link, None)?;
                }
            }
            for m in &table.merges {
                if inside(m.r, m.c) && m.h >= 1 && m.w >= 1 && (m.h > 1 || m.w > 1) && m.h <= h - m.r && m.w <= w - m.c {
                    let area = Area { sheet, row: at_row + m.r, column: at_col + m.c, width: m.w, height: m.h };
                    wb.um.merge_cells(&area)?;
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datatools::{ErrorStyle, ValidationKind, ValidationOp};

    fn book() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        for (r, c, v) in [(1, 1, "1"), (1, 2, "2"), (2, 1, "3"), (2, 2, "4")] {
            wb.set_input(0, r, c, v).unwrap();
        }
        wb
    }

    fn whole(wb: &mut Workbook, r1: i32, c1: i32) {
        wb.copy(0, CellRange { r0: 1, c0: 1, r1, c1 }, false).unwrap();
    }

    fn opts(what: PasteWhat) -> PasteSpecial {
        PasteSpecial { what, op: PasteOp::None, skip_blanks: false, transpose: false }
    }

    #[test]
    fn link_is_relative_for_a_range_and_absolute_for_one_cell() {
        let mut wb = book();
        whole(&mut wb, 2, 2);
        wb.paste_special(0, 4, 4, opts(PasteWhat::Link)).unwrap();
        assert_eq!(wb.input(0, 4, 4).unwrap(), "=A1");
        assert_eq!(wb.input(0, 5, 5).unwrap(), "=B2");
        assert_eq!(wb.value(0, 5, 5).unwrap(), Scalar::Number(4.0));
        wb.undo().unwrap();
        assert_eq!(wb.input(0, 4, 4).unwrap(), "");

        wb.add_sheet().unwrap();
        whole(&mut wb, 1, 1);
        wb.paste_special(1, 3, 3, opts(PasteWhat::Link)).unwrap();
        let first = wb.sheet_names()[0].clone();
        assert_eq!(wb.input(1, 3, 3).unwrap(), format!("={first}!$A$1"));
        wb.set_input(0, 1, 1, "9").unwrap();
        assert_eq!(wb.value(1, 3, 3).unwrap(), Scalar::Number(9.0));
        assert!(wb.paste_special(0, 8, 8, PasteSpecial { transpose: true, ..opts(PasteWhat::Link) }).is_err());
    }

    #[test]
    fn number_formats_come_without_other_formats() {
        let mut wb = book();
        let a1 = CellRange { r0: 1, c0: 1, r1: 1, c1: 1 };
        wb.set_style(0, a1, "num_fmt", "0.00").unwrap();
        wb.set_style(0, a1, "font.b", "true").unwrap();
        whole(&mut wb, 1, 1);
        wb.paste_special(0, 5, 5, opts(PasteWhat::ValuesAndNumberFormats)).unwrap();
        let style = wb.detail(0, 5, 5).unwrap().style;
        assert_eq!((style.num_fmt.as_str(), style.bold), ("0.00", false));
        assert_eq!(wb.input(0, 5, 5).unwrap(), "1");
    }

    #[test]
    fn comments_and_validation_alone() {
        let mut wb = book();
        wb.set_memo(0, 1, 1, Some("메모")).unwrap();
        let rule = Validation {
            sheet: 0,
            range: String::new(),
            kind: ValidationKind::Custom,
            op: ValidationOp::Between,
            formula1: "A1>0".into(),
            formula2: String::new(),
            allow_blank: true,
            in_cell_dropdown: true,
            show_input: false,
            input_title: String::new(),
            input_message: String::new(),
            show_error: true,
            error_style: ErrorStyle::Stop,
            error_title: String::new(),
            error_message: String::new(),
        };
        wb.set_validation(0, CellRange { r0: 1, c0: 1, r1: 2, c1: 1 }, rule).unwrap();
        whole(&mut wb, 2, 2);
        wb.paste_special(0, 5, 5, opts(PasteWhat::Comments)).unwrap();
        assert_eq!(wb.memos(0).unwrap().len(), 2);
        assert_eq!(wb.input(0, 5, 5).unwrap(), "");
        wb.paste_special(0, 5, 5, opts(PasteWhat::Validation)).unwrap();
        let v = wb.validation_at(0, 6, 5).unwrap();
        assert_eq!((v.range.as_str(), v.formula1.as_str()), ("E5:E6", "E5>0"));
        assert!(wb.validation_at(0, 5, 6).is_none());
        wb.undo().unwrap();
        assert!(wb.validation_at(0, 5, 5).is_none());
    }

    fn cell(r: i32, c: i32, text: &str) -> PasteCell {
        PasteCell { r, c, text: text.into(), ..Default::default() }
    }

    #[test]
    fn an_html_table_never_becomes_a_formula() {
        let mut wb = Workbook::new().unwrap();
        let texts = ["=1+1", "+2", "TRUE", "00123", "2024-01-02", "@SUM(A1)", "'x", "가나"];
        let table = PasteTable {
            rows: 1,
            cols: texts.len() as i32,
            cells: texts.iter().enumerate().map(|(i, t)| cell(0, i as i32, t)).collect(),
            merges: Vec::new(),
        };
        wb.paste_table(0, 1, 1, &table).unwrap();
        for (i, t) in texts.iter().enumerate() {
            assert_eq!(wb.value(0, 1, i as i32 + 1).unwrap(), Scalar::Text((*t).into()), "{t}");
            assert!(!wb.input(0, 1, i as i32 + 1).unwrap().starts_with('='));
        }
    }

    #[test]
    fn an_html_table_keeps_values_styles_links_and_merges_in_one_step() {
        let mut wb = book();
        let table = PasteTable {
            rows: 2,
            cols: 2,
            cells: vec![
                PasteCell { bold: true, color: Some("#ff0000".into()), link: Some("https://example.com/".into()), ..cell(0, 0, "머리글") },
                PasteCell { number: Some(1234.5), num_fmt: Some("#,##0.00".into()), ..cell(1, 0, "1,234.50") },
                PasteCell { link: Some("file:///etc/passwd".into()), ..cell(1, 1, "x") },
            ],
            merges: vec![PasteMerge { r: 0, c: 0, h: 1, w: 2 }],
        };
        wb.paste_table(0, 1, 1, &table).unwrap();
        let head = wb.detail(0, 1, 1).unwrap().style;
        assert!(head.bold && head.underline);
        assert_eq!(wb.value(0, 2, 1).unwrap(), Scalar::Number(1234.5));
        assert_eq!(wb.detail(0, 2, 1).unwrap().style.num_fmt, "#,##0.00");
        assert_eq!(wb.um.get_merged_cells(0).unwrap().len(), 1);
        assert!(wb.model().get_cell_link(0, 2, 2).unwrap().is_none());
        assert!(wb.model().get_cell_link(0, 1, 1).unwrap().is_some());
        wb.undo().unwrap();
        assert_eq!(wb.input(0, 1, 1).unwrap(), "1");
        assert_eq!(wb.input(0, 2, 2).unwrap(), "4");
        assert!(wb.um.get_merged_cells(0).unwrap().is_empty());
    }
}
