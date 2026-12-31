//! Text whose parts have their own fonts (서식 있는 텍스트): what the grid and
//! the editor get, setting it, and keeping it through edits that write a cell
//! again from its text. The engine keeps the runs with the shared strings
//! (`vendor/ironcalc_base/src/rich_text.rs`).

pub use ironcalc_base::types::TextRun;
use ironcalc_base::types::{Color, DxfFont, Font, FontScheme, Underline, VertAlign};
use serde::Serialize;

use crate::error::{CellxError, Result};
use crate::sheetopts::Guard;
use crate::workbook::{CellRange, RecalcStats, Workbook};

/// A part of a cell's text. `font` is what the file says (nothing = the
/// cell's own font) and goes back unchanged for the parts that are not edited.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RunView {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font: Option<DxfFont>,
    /// The font's color as `#RRGGBB`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// A whole font as the font of a run: a run says everything it has.
fn run_font(f: &Font) -> DxfFont {
    DxfFont {
        strike: f.strike.then_some(true),
        u: f.u.then_some(true),
        b: f.b.then_some(true),
        i: f.i.then_some(true),
        sz: Some(f.sz),
        color: f.color.clone(),
        u_kind: f.u_kind,
        vert_align: (f.vert_align != VertAlign::Baseline).then_some(f.vert_align),
        name: Some(f.name.clone()),
        family: (f.family != 0).then_some(f.family),
        charset: f.charset,
        scheme: (f.scheme != FontScheme::None).then(|| f.scheme.clone()),
        effects: f.effects,
    }
}

/// Makes the change that `set_style` makes to a cell's font to one of its runs.
fn restyle(f: &mut DxfFont, path: &str, value: &str, size: f64) {
    let on = value == "true";
    match path {
        "font.b" => f.b = on.then_some(true),
        "font.i" => f.i = on.then_some(true),
        "font.strike" => f.strike = on.then_some(true),
        "font.u" => {
            f.u = (on || Underline::parse(value).is_some()).then_some(true);
            f.u_kind = Underline::parse(value).unwrap_or_default();
        }
        "font.color" => f.color = Color::from_param(value).unwrap_or_default(),
        "font.size" => f.sz = value.parse().ok(),
        "font.size_delta" => f.sz = value.parse::<f64>().ok().map(|d| (f.sz.unwrap_or(size) + d).max(1.0)),
        "font.vert_align" => f.vert_align = VertAlign::parse(value).filter(|v| *v != VertAlign::Baseline),
        "font.name" => {
            f.name = Some(value.to_string());
            f.scheme = None;
            f.family = None;
            f.charset = None;
        }
        _ => {}
    }
}

/// Bytes of a text and what takes their place; in order, not overlapping.
pub(crate) type TextEdit = (std::ops::Range<usize>, String);

pub(crate) fn splice_text(text: &str, edits: &[TextEdit]) -> String {
    let mut out = String::new();
    let mut at = 0;
    for (range, to) in edits {
        out.push_str(&text[at..range.start]);
        out.push_str(to);
        at = range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// The runs after `edits`: what takes the place of some letters has the font
/// of the first of them, and the other letters keep theirs.
fn splice_runs(runs: &[TextRun], edits: &[TextEdit]) -> Vec<TextRun> {
    fn push(out: &mut Vec<TextRun>, text: &str, font: &Option<DxfFont>) {
        match out.last_mut() {
            _ if text.is_empty() => {}
            Some(last) if last.font == *font => last.text.push_str(text),
            _ => out.push(TextRun { text: text.into(), font: font.clone() }),
        }
    }
    /// The parts of the runs between two bytes of the whole text.
    fn keep(out: &mut Vec<TextRun>, runs: &[TextRun], from: usize, to: usize) {
        let mut start = 0;
        for r in runs {
            let end = start + r.text.len();
            let (a, b) = (from.max(start), to.min(end));
            if a < b {
                push(out, &r.text[a - start..b - start], &r.font);
            }
            start = end;
        }
    }
    let mut out = Vec::new();
    let mut at = 0;
    for (range, to) in edits {
        keep(&mut out, runs, at, range.start);
        let mut end = 0;
        let font = runs.iter().find(|r| {
            end += r.text.len();
            range.start < end
        });
        push(&mut out, to, &font.or(runs.last()).and_then(|r| r.font.clone()));
        at = range.end;
    }
    keep(&mut out, runs, at, runs.iter().map(|r| r.text.len()).sum());
    out
}

impl Workbook {
    /// The runs of a cell, to be given to [`Self::splice_cell_runs`] after its
    /// text is changed.
    pub(crate) fn runs_before(&self, sheet: u32, row: i32, col: i32) -> Option<Vec<TextRun>> {
        self.model().rich_text(sheet, row, col).map(<[TextRun]>::to_vec)
    }

    /// Gives a cell whose text was changed by `edits` the fonts it had. Nothing
    /// happens if it no longer holds that text. Part of the caller's undo step.
    pub(crate) fn splice_cell_runs(&mut self, sheet: u32, row: i32, col: i32, before: &[TextRun], edits: &[TextEdit]) -> Result<()> {
        let runs = splice_runs(before, edits);
        let text: String = runs.iter().map(|r| r.text.as_str()).collect();
        if matches!(self.value(sheet, row, col)?, crate::value::Scalar::Text(t) if t == text) && !self.input(sheet, row, col)?.starts_with('=') {
            self.um.set_rich_text(sheet, row, col, runs)?;
        }
        Ok(())
    }

    fn has_rich_text(&self) -> bool {
        !self.model().workbook.rich_strings.is_empty()
    }

    /// The runs of a cell that shows its whole text.
    pub(crate) fn runs_view(&self, sheet: u32, row: i32, col: i32, shown: &str) -> Option<Vec<RunView>> {
        let runs = self.model().rich_text(sheet, row, col)?;
        // A text format such as `"[" @ "]"` shows something else.
        if runs.iter().map(|r| r.text.len()).sum::<usize>() != shown.len() {
            return None;
        }
        Some(
            runs.iter()
                .map(|r| RunView { text: r.text.clone(), color: r.font.as_ref().and_then(|f| self.hex(&f.color)), font: r.font.clone() })
                .collect(),
        )
    }

    /// The cell's own font, for the parts that take a new format.
    pub(crate) fn base_run_font(&self, sheet: u32, row: i32, col: i32) -> Result<DxfFont> {
        Ok(run_font(&self.model().get_style_for_cell(sheet, row, col)?.font))
    }

    /// Sets a cell's text with the fonts of its parts. The cell keeps no part
    /// fonts when the text turns out to be a number, a date or a formula, or
    /// when no part has a font.
    pub fn set_rich_text(&mut self, sheet: u32, row: i32, col: i32, runs: Vec<TextRun>) -> Result<RecalcStats> {
        let one = CellRange { r0: row, c0: col, r1: row, c1: col };
        self.guard(sheet, one, Guard::Content)?;
        let runs: Vec<TextRun> = runs.into_iter().filter(|r| !r.text.is_empty()).collect();
        for f in runs.iter().filter_map(|r| r.font.as_ref()) {
            if f.sz.is_some_and(|s| !(1.0..=409.0).contains(&s)) {
                return Err(CellxError::Calc("글꼴 크기는 1에서 409 사이여야 합니다".into()));
            }
        }
        let text: String = runs.iter().map(|r| r.text.as_str()).collect();
        let is_text = |wb: &Workbook| matches!(wb.value(sheet, row, col), Ok(crate::value::Scalar::Text(t)) if t == text);
        let start = self.begin();
        let input = self.input(sheet, row, col)?;
        if !is_text(self) || input.starts_with('=') {
            // Text entered with an apostrophe stays text.
            let quoted = input.starts_with('\'') && !text.is_empty();
            self.write_input(sheet, row, col, &if quoted { format!("'{text}") } else { text.clone() }, true)?;
        }
        if is_text(self) && !self.input(sheet, row, col)?.starts_with('=') {
            self.um.set_rich_text(sheet, row, col, runs)?;
        }
        self.commit(start)
    }

    /// The cells of `range` whose parts have fonts.
    fn rich_cells(&self, sheet: u32, range: CellRange) -> Vec<(i32, i32)> {
        let Ok(ws) = self.model().workbook.worksheet(sheet) else { return Vec::new() };
        let r = range.normalized();
        let rich = |row: i32, col: i32| self.model().rich_index(sheet, row, col).is_some();
        if (r.r1 - r.r0) as i64 * (r.c1 - r.c0 + 1) as i64 > 10_000 {
            return ws.sheet_data.cells().map(|(row, col, _)| (row, col)).filter(|(row, col)| r.contains(*row, *col) && rich(*row, *col)).collect();
        }
        (r.r0..=r.r1).flat_map(|row| (r.c0..=r.c1).map(move |col| (row, col))).filter(|(row, col)| rich(*row, *col)).collect()
    }

    /// After the font of a range changed: its text parts change with it, as in
    /// Excel. Part of the caller's undo step.
    pub(crate) fn restyle_runs(&mut self, sheet: u32, range: CellRange, path: &str, value: &str) -> Result<()> {
        if !path.starts_with("font.") || !self.has_rich_text() {
            return Ok(());
        }
        for (row, col) in self.rich_cells(sheet, range) {
            let size = self.model().get_style_for_cell(sheet, row, col)?.font.sz;
            let Some(runs) = self.model().rich_text(sheet, row, col) else { continue };
            let mut runs = runs.to_vec();
            for f in runs.iter_mut().filter_map(|r| r.font.as_mut()) {
                restyle(f, path, value, size);
            }
            self.um.set_rich_text(sheet, row, col, runs)?;
        }
        Ok(())
    }

    /// 서식 지우기 takes the fonts of the parts away too.
    pub(crate) fn clear_runs(&mut self, sheet: u32, range: CellRange) -> Result<()> {
        if !self.has_rich_text() {
            return Ok(());
        }
        for (row, col) in self.rich_cells(sheet, range) {
            self.drop_runs(sheet, row, col)?;
        }
        Ok(())
    }

    fn drop_runs(&mut self, sheet: u32, row: i32, col: i32) -> Result<()> {
        let Some(runs) = self.model().rich_text(sheet, row, col) else { return Ok(()) };
        let text = runs.iter().map(|r| r.text.as_str()).collect();
        Ok(self.um.set_rich_text(sheet, row, col, vec![TextRun { text, font: None }])?)
    }

    /// The rich strings of a block, row by row, before its rows are written in
    /// a new order from their text.
    pub(crate) fn rich_block(&self, sheet: u32, range: CellRange) -> std::collections::HashMap<(i32, i32), i32> {
        if !self.has_rich_text() {
            return Default::default();
        }
        self.rich_cells(sheet, range).into_iter().filter_map(|(r, c)| Some(((r, c), self.model().rich_index(sheet, r, c)?))).collect()
    }

    /// Gives a cell written from the text of another its runs, or none.
    pub(crate) fn follow_runs(&mut self, sheet: u32, row: i32, col: i32, rich: Option<i32>) -> Result<()> {
        if self.model().rich_index(sheet, row, col) == rich {
            return Ok(());
        }
        match rich {
            Some(si) => self.um.keep_rich_text(sheet, row, col, si),
            None => self.drop_runs(sheet, row, col)?,
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datatools::SortKey;

    const FILES: [(&str, &[u8]); 2] = [
        ("xlsxwriter", include_bytes!("../tests/fixtures/rich_xlsxwriter.xlsx")),
        ("openpyxl", include_bytes!("../tests/fixtures/rich_openpyxl.xlsx")),
    ];

    fn open(bytes: &[u8]) -> Workbook {
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("a.xlsx");
        std::fs::write(&path, bytes).unwrap();
        let wb = Workbook::open_xlsx(&path).unwrap();
        std::fs::remove_dir_all(dir).ok();
        wb
    }

    fn at(r0: i32, c0: i32, r1: i32, c1: i32) -> CellRange {
        CellRange { r0, c0, r1, c1 }
    }

    fn runs(wb: &Workbook, row: i32, col: i32) -> Option<Vec<TextRun>> {
        wb.model().rich_text(0, row, col).map(<[TextRun]>::to_vec)
    }

    fn red(text: &str) -> TextRun {
        TextRun { text: text.into(), font: Some(DxfFont { b: Some(true), color: Color::Rgb("#FF0000".into()), ..Default::default() }) }
    }

    fn plain(text: &str) -> TextRun {
        TextRun { text: text.into(), font: None }
    }

    /// Every cell's runs in the file: the text and the properties of each, sorted.
    fn in_file(bytes: &[u8]) -> std::collections::BTreeMap<String, Vec<(String, Vec<String>)>> {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let shared = crate::ooxml::read_part(&mut zip, "xl/sharedStrings.xml").unwrap_or_else(|| "<sst/>".into());
        let sheet = crate::ooxml::read_part(&mut zip, "xl/worksheets/sheet1.xml").unwrap();
        let (shared, sheet) = (roxmltree::Document::parse(&shared).unwrap(), roxmltree::Document::parse(&sheet).unwrap());
        let strings: Vec<_> = shared.descendants().filter(|n| n.has_tag_name("si")).collect();
        let mut out = std::collections::BTreeMap::new();
        for c in sheet.descendants().filter(|n| n.has_tag_name("c")) {
            let holder = match c.attribute("t") {
                Some("s") => strings[c.children().find(|n| n.has_tag_name("v")).unwrap().text().unwrap().parse::<usize>().unwrap()],
                Some("inlineStr") => c.children().find(|n| n.has_tag_name("is")).unwrap(),
                _ => continue,
            };
            let runs = holder
                .children()
                .filter(|n| n.has_tag_name("r"))
                .map(|r| {
                    let text = r.children().filter(|n| n.has_tag_name("t")).filter_map(|n| n.text()).collect();
                    let mut font: Vec<String> = r
                        .children()
                        .filter(|n| n.has_tag_name("rPr"))
                        .flat_map(|p| p.children().filter(|n| n.is_element()))
                        .map(|p| {
                            let mut a: Vec<String> = p.attributes().filter(|a| a.value() != "1" && a.value() != "single").map(|a| format!("{}={}", a.name(), a.value().trim_end_matches(".0").trim_start_matches("00"))).collect();
                            a.sort();
                            format!("{} {}", p.tag_name().name(), a.join(" ").replace("rgb=FF", "rgb="))
                        })
                        .collect();
                    font.sort();
                    (text, font)
                })
                .collect();
            out.insert(c.attribute("r").unwrap().to_string(), runs);
        }
        out
    }

    #[test]
    fn saving_keeps_the_runs_of_other_programs() {
        for (name, bytes) in FILES {
            let wb = open(bytes);
            let saved = wb.xlsx_bytes().unwrap();
            let before = in_file(bytes);
            assert!(before.values().filter(|r| !r.is_empty()).count() >= 4, "{name}");
            assert_eq!(in_file(&saved), before, "{name}");
            assert_eq!(in_file(&open(&saved).xlsx_bytes().unwrap()), before, "{name}");
            assert_eq!(crate::project::format_version_for(&wb), 4);
        }
    }

    #[test]
    fn typing_a_value_drops_the_runs_and_undo_brings_them_back() {
        let mut wb = Workbook::new().unwrap();
        wb.set_rich_text(0, 1, 1, vec![red("빨강"), plain(" 보통")]).unwrap();
        let first = runs(&wb, 1, 1);
        assert_eq!(first.as_ref().unwrap().len(), 2);
        // The same text typed elsewhere is plain.
        wb.set_input(0, 2, 1, "빨강 보통").unwrap();
        assert_eq!(runs(&wb, 2, 1), None);
        wb.set_input(0, 1, 1, "새 값").unwrap();
        assert_eq!(runs(&wb, 1, 1), None);
        wb.undo().unwrap();
        assert_eq!(runs(&wb, 1, 1), first);
        wb.undo().unwrap();
        wb.undo().unwrap();
        assert_eq!(wb.input(0, 1, 1).unwrap(), "");
        wb.redo().unwrap();
        assert_eq!(runs(&wb, 1, 1), first);
        // A number has no parts, and neither has a formula.
        wb.set_rich_text(0, 3, 1, vec![red("12"), plain("3")]).unwrap();
        assert_eq!((runs(&wb, 3, 1), wb.value(0, 3, 1).unwrap()), (None, crate::value::Scalar::Number(123.0)));
        wb.set_input(0, 4, 1, "'123").unwrap();
        wb.set_rich_text(0, 4, 1, vec![red("1"), plain("24")]).unwrap();
        assert_eq!((runs(&wb, 4, 1).unwrap().len(), wb.input(0, 4, 1).unwrap()), (2, "'124".to_string()));
    }

    #[test]
    fn copy_fill_sort_and_sheet_changes_keep_the_runs() {
        let mut wb = Workbook::new().unwrap();
        wb.set_rich_text(0, 1, 1, vec![red("다"), plain("라")]).unwrap();
        let rich = runs(&wb, 1, 1);
        let text = wb.copy(0, at(1, 1, 1, 1), false).unwrap();
        wb.paste(0, 5, 3, &text).unwrap();
        assert_eq!(runs(&wb, 5, 3), rich);
        wb.undo().unwrap();
        assert_eq!(runs(&wb, 5, 3), None);
        wb.redo().unwrap();
        assert_eq!(runs(&wb, 5, 3), rich);
        wb.auto_fill(0, at(1, 1, 1, 1), at(1, 1, 3, 1)).unwrap();
        assert_eq!(runs(&wb, 3, 1), rich);
        wb.undo().unwrap();
        wb.redo().unwrap();
        assert_eq!(runs(&wb, 3, 1), rich);
        // Moving with a cut, and rows that move.
        let text = wb.copy(0, at(5, 3, 5, 3), true).unwrap();
        wb.paste(0, 6, 4, &text).unwrap();
        assert_eq!((runs(&wb, 5, 3), runs(&wb, 6, 4)), (None, rich.clone()));
        wb.insert_rows(0, 1, 2).unwrap();
        assert_eq!(runs(&wb, 8, 4), rich);

        let mut wb = Workbook::new().unwrap();
        wb.set_rich_text(0, 1, 1, vec![red("다"), plain("라")]).unwrap();
        for (r, t) in [(2, "가"), (3, "나")] {
            wb.set_input(0, r, 1, t).unwrap();
        }
        // The formula column makes the sort write rows from their text.
        for with_formula in [false, true] {
            if with_formula {
                for r in 1..=3 {
                    wb.set_input(0, r, 2, &format!("=A{r}&\"!\"")).unwrap();
                }
            }
            wb.sort_range(0, at(1, 1, 3, 2), &[SortKey { col: 1, descending: false, color: None, list: None }], false).unwrap();
            assert_eq!((runs(&wb, 1, 1), runs(&wb, 3, 1)), (None, rich.clone()), "{with_formula}");
            wb.undo().unwrap();
            assert_eq!(runs(&wb, 1, 1), rich, "{with_formula}");
        }
    }

    #[test]
    fn formatting_the_whole_cell_changes_its_parts() {
        let mut wb = Workbook::new().unwrap();
        wb.set_rich_text(0, 1, 1, vec![red("가"), plain("나")]).unwrap();
        wb.set_style(0, at(1, 1, 1, 1), "font.b", "false").unwrap();
        wb.set_style(0, at(1, 1, 1, 1), "font.size", "20").unwrap();
        let f = runs(&wb, 1, 1).unwrap()[0].font.clone().unwrap();
        assert_eq!((f.b, f.sz, f.color), (None, Some(20.0), Color::Rgb("#FF0000".into())));
        wb.undo().unwrap();
        assert_eq!(runs(&wb, 1, 1).unwrap()[0].font.as_ref().unwrap().sz, None);
        wb.clear_formatting(0, at(1, 1, 1, 1)).unwrap();
        assert_eq!((runs(&wb, 1, 1), wb.input(0, 1, 1).unwrap()), (None, "가나".to_string()));
        wb.undo().unwrap();
        assert!(runs(&wb, 1, 1).is_some());
        let view = wb.viewport(0, 1, 1, 1, 1).unwrap().cells;
        assert_eq!(view[0].runs.as_ref().unwrap()[0].color.as_deref(), Some("#FF0000"));
        assert!(wb.set_rich_text(0, 1, 1, vec![TextRun { text: "가".into(), font: Some(DxfFont { sz: Some(0.0), ..Default::default() }) }]).is_err());
    }
}
