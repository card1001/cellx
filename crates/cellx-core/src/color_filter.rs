//! 색 기준 필터·정렬: the colours a column shows, rows picked by them, and the
//! differential formats (`dxf`) an xlsx `colorFilter` names its colour with.
//!
//! The colours are the shown ones: conditional formatting (its fills, fonts and
//! colour scales) counts over the cell's own format.

use std::collections::{HashMap, HashSet};

use ironcalc_base::types::{Color, Style};
use serde::{Deserialize, Serialize};

use crate::datatools::{column_passes, AutoFilter, ColumnFilter};
use crate::error::{CellxError, Result};
use crate::value::Scalar;
use crate::workbook::{CellRange, Workbook};

/// Colours a menu lists at most: a colour scale can give every row its own.
const LISTED: usize = 100;

/// A cell's fill or font colour to filter or sort by.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ColorKey {
    /// The font colour (`true`) or the fill.
    #[serde(default)]
    pub font: bool,
    /// `#RRGGBB`; `None` is no fill, or the automatic font colour.
    #[serde(default)]
    pub color: Option<String>,
    /// While a file is read: the `dxf` that holds the colour.
    #[serde(skip)]
    pub(crate) dxf: Option<u32>,
}

impl ColorKey {
    pub fn fill(color: Option<&str>) -> Self {
        ColorKey { font: false, color: color.map(str::to_uppercase), dxf: None }
    }

    pub fn font(color: Option<&str>) -> Self {
        ColorKey { font: true, color: color.map(str::to_uppercase), dxf: None }
    }
}

/// The colours in a column, in the order they first appear.
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct ColumnColors {
    /// `None` stands for no fill.
    pub fills: Vec<Option<String>>,
    /// `None` stands for the automatic colour.
    pub fonts: Vec<Option<String>>,
    /// There are more colours than listed.
    pub more: bool,
}

#[derive(Clone, Default, PartialEq)]
struct Shown {
    fill: Option<String>,
    font: Option<String>,
}

/// Reads shown colours of one sheet. Cells outside conditional formatting are
/// looked up by style index, so a long column costs one look-up a row.
pub(crate) struct CellColors<'a> {
    wb: &'a Workbook,
    sheet: u32,
    conditional: Vec<CellRange>,
    by_style: HashMap<i32, Shown>,
}

impl<'a> CellColors<'a> {
    pub(crate) fn new(wb: &'a Workbook, sheet: u32) -> Self {
        let conditional = wb
            .model()
            .workbook
            .worksheet(sheet)
            .map(|ws| ws.conditional_formatting.iter().flat_map(|cf| crate::datatools::sqref_parts(&cf.range)).collect())
            .unwrap_or_default();
        CellColors { wb, sheet, conditional, by_style: HashMap::new() }
    }

    fn of(&self, style: &Style) -> Shown {
        Shown { fill: self.wb.shown_color(&style.fill.color, false), font: self.wb.shown_color(&style.font.color, true) }
    }

    fn at(&mut self, row: i32, col: i32) -> Shown {
        let model = self.wb.model();
        if self.conditional.iter().any(|r| r.contains(row, col)) {
            return model.get_extended_style_for_cell(self.sheet, row, col).map(|s| self.of(&s.style)).unwrap_or_default();
        }
        let Ok(index) = model.get_cell_style_index(self.sheet, row, col) else { return Shown::default() };
        if let Some(s) = self.by_style.get(&index) {
            return s.clone();
        }
        let shown = model.workbook.styles.get_style(index).map(|s| self.of(&s)).unwrap_or_default();
        self.by_style.insert(index, shown.clone());
        shown
    }

    pub(crate) fn matches(&mut self, row: i32, col: i32, key: &ColorKey) -> bool {
        let shown = self.at(row, col);
        match (if key.font { &shown.font } else { &shown.fill }, &key.color) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            (None, None) => true,
            _ => false,
        }
    }

    /// Whether the cell of `row` in the filter's column passes it.
    pub(crate) fn passes(&mut self, row: i32, f: &ColumnFilter) -> bool {
        if let Some(key) = &f.color {
            return self.matches(row, f.col, key);
        }
        let shown = self.wb.model().get_formatted_cell_value(self.sheet, row, f.col).unwrap_or_default();
        let value = self.wb.value(self.sheet, row, f.col).unwrap_or(Scalar::Empty);
        column_passes(f, &shown, &value)
    }

    /// Whether `row` passes every column of the filter but `skip`.
    pub(crate) fn row_passes(&mut self, row: i32, f: &AutoFilter, skip: Option<i32>) -> bool {
        f.columns.iter().filter(|c| Some(c.col) != skip).all(|c| self.passes(row, c))
    }

    fn list(&mut self, rows: impl Iterator<Item = i32>, col: i32) -> ColumnColors {
        let mut out = ColumnColors::default();
        let (mut fills, mut fonts) = (HashSet::new(), HashSet::new());
        for row in rows {
            let s = self.at(row, col);
            for (color, seen, list) in [(s.fill, &mut fills, &mut out.fills), (s.font, &mut fonts, &mut out.fonts)] {
                if seen.contains(&color) {
                    continue;
                }
                if list.len() == LISTED {
                    out.more = true;
                    continue;
                }
                seen.insert(color.clone());
                list.push(color);
            }
        }
        out
    }
}

impl Workbook {
    /// `#RRGGBB` as shown, `None` without a colour. A black font is the automatic one.
    fn shown_color(&self, c: &Color, font: bool) -> Option<String> {
        if *c == Color::None {
            return None;
        }
        let rgb = self.um.resolve_color(c);
        let rgb = rgb.trim_start_matches('#');
        let rgb = if rgb.len() == 8 { rgb.get(2..)? } else { rgb };
        if rgb.len() != 6 || (font && rgb == "000000") {
            return None;
        }
        Some(format!("#{}", rgb.to_uppercase()))
    }

    /// The colours a filter button offers: those of the rows the other columns' filters leave.
    pub fn filter_colors(&mut self, sheet: u32, col: i32) -> Result<ColumnColors> {
        self.grow_filter(sheet)?;
        let f = self.auto_filter(sheet).ok_or_else(|| CellxError::Calc("필터가 없습니다".into()))?;
        let mut others = CellColors::new(self, sheet);
        let rows: Vec<i32> = (f.range.r0 + 1..=f.range.r1).filter(|row| others.row_passes(*row, &f, Some(col))).collect();
        Ok(others.list(rows.into_iter(), col))
    }

    /// The colours of a column of `range`, for the sort dialog.
    pub fn range_colors(&self, sheet: u32, range: CellRange, col: i32, has_header: bool) -> Result<ColumnColors> {
        let r = range.normalized();
        let (last_row, _) = self.dimensions(sheet)?;
        Ok(CellColors::new(self, sheet).list(r.r0 + has_header as i32..=r.r1.min(last_row), col))
    }

    /// The colours of every filter (the sheets' and the custom views'), as the
    /// `dxf`s a saved file adds after the workbook's own.
    pub(crate) fn color_dxfs(&self) -> ColorDxfs {
        let mut colors: Vec<Option<String>> = Vec::new();
        let views = self.custom_views.iter().flat_map(|v| &v.sheets).filter_map(|s| s.filter.as_ref()).flatten();
        let sorts = self.filters.iter().filter_map(|f| f.sort.as_ref()).flat_map(|s| &s.keys).filter_map(|k| k.color.as_ref());
        for key in self.filters.iter().flat_map(|f| &f.columns).chain(views).filter_map(|c| c.color.as_ref()).chain(sorts) {
            if !colors.contains(&key.color) {
                colors.push(key.color.clone());
            }
        }
        ColorDxfs { base: self.model().workbook.styles.dxfs.len(), colors }
    }

    /// After a file is read: the colours of its colour filters, from the `dxf`s they name.
    pub(crate) fn resolve_color_filters(&mut self, xlsx: &[u8]) {
        let mut ids: HashSet<u32> = HashSet::new();
        self.each_filter_columns(|columns| ids.extend(columns.iter().filter_map(|c| c.color.as_ref()?.dxf)));
        let sort_keys = self.filters.iter().filter_map(|f| f.sort.as_ref()).flat_map(|s| &s.keys);
        ids.extend(sort_keys.filter_map(|k| k.color.as_ref()?.dxf));
        if ids.is_empty() {
            return;
        }
        let unfilled = unfilled_dxfs(xlsx);
        let mut colors: HashMap<(u32, bool), Option<String>> = HashMap::new();
        for id in &ids {
            let Some(dxf) = self.model().workbook.styles.dxfs.get(*id as usize) else { continue };
            // Excel keeps the colour in the fill for font colours as well.
            let fill = if unfilled.contains(id) { &Color::None } else { dxf.fill.as_ref().map_or(&Color::None, |f| &f.color) };
            let font = dxf.font.as_ref().map_or(&Color::None, |f| &f.color);
            colors.insert((*id, false), self.shown_color(fill, false));
            colors.insert((*id, true), self.shown_color(if *fill == Color::None { font } else { fill }, true));
        }
        self.each_filter_columns(|columns| {
            columns.retain_mut(|c| {
                let Some(key) = &mut c.color else { return true };
                let Some(id) = key.dxf.take() else { return true };
                match colors.get(&(id, key.font)) {
                    Some(color) => {
                        key.color = color.clone();
                        true
                    }
                    None => false,
                }
            });
        });
        for sort in self.filters.iter_mut().filter_map(|f| f.sort.as_mut()) {
            // A sort with a colour that cannot be found cannot be repeated.
            let found = sort.keys.iter_mut().all(|k| {
                let Some(key) = &mut k.color else { return true };
                let Some(id) = key.dxf.take() else { return true };
                colors.get(&(id, key.font)).map(|c| key.color = c.clone()).is_some()
            });
            if !found {
                sort.keys.clear();
            }
        }
        // Saving adds the formats again: without this, a file would grow every time.
        let used = self.conditional_dxfs();
        let dxfs = &mut self.model_mut().workbook.styles.dxfs;
        while dxfs.len().checked_sub(1).is_some_and(|last| ids.contains(&(last as u32)) && !used.contains(&(last as u32))) {
            dxfs.pop();
        }
    }

    fn each_filter_columns(&mut self, mut f: impl FnMut(&mut Vec<ColumnFilter>)) {
        for filter in &mut self.filters {
            f(&mut filter.columns);
        }
        for state in self.custom_views.iter_mut().flat_map(|v| &mut v.sheets) {
            if let Some(columns) = &mut state.filter {
                f(columns);
            }
        }
    }

    /// The `dxf`s conditional formatting uses.
    fn conditional_dxfs(&self) -> HashSet<u32> {
        let mut out = HashSet::new();
        for ws in &self.model().workbook.worksheets {
            for cf in &ws.conditional_formatting {
                let text = format!("{:?}", cf.cf_rule);
                out.extend(text.split("dxf_id: ").skip(1).filter_map(|t| {
                    let digits: String = t.trim_start_matches("Some(").chars().take_while(char::is_ascii_digit).collect();
                    digits.parse::<u32>().ok()
                }));
            }
        }
        out
    }
}

/// The `dxf`s of a file whose fill is "none": the reader keeps their (unused) colours.
fn unfilled_dxfs(xlsx: &[u8]) -> HashSet<u32> {
    let Some(xml) = zip::ZipArchive::new(std::io::Cursor::new(xlsx)).ok().and_then(|mut z| crate::ooxml::read_part(&mut z, "xl/styles.xml")) else {
        return HashSet::new();
    };
    let Ok(doc) = roxmltree::Document::parse(&xml) else { return HashSet::new() };
    let Some(dxfs) = doc.root_element().children().find(|n| n.has_tag_name("dxfs")) else { return HashSet::new() };
    dxfs.children()
        .filter(|n| n.has_tag_name("dxf"))
        .enumerate()
        .filter(|(_, d)| d.descendants().any(|n| n.has_tag_name("patternFill") && n.attribute("patternType") == Some("none")))
        .map(|(i, _)| i as u32)
        .collect()
}

/// The formats a saved file adds for its colour filters.
#[derive(Clone, Debug, Default)]
pub struct ColorDxfs {
    /// How many formats the workbook itself has.
    base: usize,
    colors: Vec<Option<String>>,
}

impl ColorDxfs {
    pub(crate) fn is_empty(&self) -> bool {
        self.colors.is_empty()
    }

    /// The number the format of a colour gets in the saved file.
    pub(crate) fn dxf_id(&self, key: &ColorKey) -> Option<usize> {
        Some(self.base + self.colors.iter().position(|c| *c == key.color)?)
    }

    /// `<colorFilter …/>`, or nothing for a colour that is not in the list:
    /// Excel needs the format to exist.
    pub(crate) fn filter_xml(&self, key: &ColorKey) -> Option<String> {
        let id = self.dxf_id(key)?;
        Some(format!(r#"<colorFilter dxfId="{id}"{}/>"#, if key.font { r#" cellColor="0""# } else { "" }))
    }

    /// The styles part with the formats added at the end of its `dxfs`.
    pub(crate) fn add_to(&self, styles: &str) -> Result<String> {
        let items: String = self
            .colors
            .iter()
            .map(|c| match c {
                // As Excel does: the colour is the foreground of a solid fill, for fonts too.
                Some(c) => format!(
                    r#"<dxf><fill><patternFill patternType="solid"><fgColor rgb="FF{}"/><bgColor rgb="FF000000"/></patternFill></fill></dxf>"#,
                    crate::ooxml::esc(c.trim_start_matches('#'))
                ),
                None => r#"<dxf><fill><patternFill patternType="none"/></fill></dxf>"#.to_string(),
            })
            .collect();
        let open = format!(r#"<dxfs count="{}">"#, self.base + self.colors.len());
        let empty = r#"<dxfs count="0"/>"#;
        let old = format!(r#"<dxfs count="{}">"#, self.base);
        if self.base == 0 && styles.contains(empty) {
            Ok(styles.replacen(empty, &format!("{open}{items}</dxfs>"), 1))
        } else if styles.contains(&old) && styles.contains("</dxfs>") {
            Ok(styles.replacen(&old, &open, 1).replacen("</dxfs>", &format!("{items}</dxfs>"), 1))
        } else {
            Err(CellxError::Xlsx("색 필터의 서식을 저장하지 못했습니다".into()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datatools::SortKey;

    /// Header, then rows of a name with a fill and a font colour.
    fn book(rows: &[(&str, Option<&str>, Option<&str>)]) -> Workbook {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "이름").unwrap();
        for (i, (name, fill, font)) in rows.iter().enumerate() {
            let row = i as i32 + 2;
            wb.set_input(0, row, 1, name).unwrap();
            let cell = CellRange { r0: row, c0: 1, r1: row, c1: 1 };
            if let Some(c) = fill {
                wb.set_style(0, cell, "fill.color", c).unwrap();
            }
            if let Some(c) = font {
                wb.set_style(0, cell, "font.color", c).unwrap();
            }
        }
        wb
    }

    fn by(col: i32, key: ColorKey) -> ColumnFilter {
        ColumnFilter { col, values: None, conditions: vec![], and: true, color: Some(key) }
    }

    fn hidden(wb: &Workbook) -> Vec<i32> {
        wb.layout(0).unwrap().hidden_rows
    }

    fn names(wb: &Workbook, last: i32) -> Vec<String> {
        (2..=last).map(|r| wb.input(0, r, 1).unwrap()).collect()
    }

    const YELLOW: Option<&str> = Some("#FFFF00");
    const RED: Option<&str> = Some("#FF0000");
    const ALL: CellRange = CellRange { r0: 1, c0: 1, r1: 5, c1: 1 };

    #[test]
    fn filters_by_fill_and_font_and_undoes() {
        let mut wb = book(&[("a", YELLOW, None), ("b", None, RED), ("c", RED, RED), ("d", YELLOW, None)]);
        wb.toggle_auto_filter(0, ALL).unwrap();
        let colors = wb.filter_colors(0, 1).unwrap();
        assert_eq!(colors.fills, [YELLOW.map(String::from), None, RED.map(String::from)]);
        assert_eq!(colors.fonts, [None, RED.map(String::from)]);
        assert!(!colors.more);

        wb.set_filter_column(0, by(1, ColorKey::fill(YELLOW))).unwrap();
        assert_eq!(hidden(&wb), [3, 4]);
        wb.set_filter_column(0, by(1, ColorKey::fill(None))).unwrap();
        assert_eq!(hidden(&wb), [2, 4, 5]);
        wb.set_filter_column(0, by(1, ColorKey::font(RED))).unwrap();
        assert_eq!(hidden(&wb), [2, 5]);
        wb.set_filter_column(0, by(1, ColorKey::font(None))).unwrap();
        assert_eq!(hidden(&wb), [3, 4]);
        wb.undo().unwrap();
        assert_eq!(hidden(&wb), [2, 5]);
        // The menu of the filtered column still offers every colour.
        assert_eq!(wb.filter_colors(0, 1).unwrap().fills.len(), 3);
    }

    #[test]
    fn sorts_a_colour_to_the_top_or_the_bottom() {
        let rows = [("d", None, None), ("b", YELLOW, None), ("c", None, None), ("a", YELLOW, None)];
        let key = |descending, color| SortKey { col: 1, descending, color, list: None };
        let mut wb = book(&rows);
        wb.sort_range(0, ALL, &[key(false, Some(ColorKey::fill(YELLOW)))], true).unwrap();
        // The others keep their order, and the fill moves with its cell.
        assert_eq!(names(&wb, 5), ["b", "a", "d", "c"]);
        assert_eq!(wb.range_colors(0, CellRange { r0: 1, c0: 1, r1: 3, c1: 1 }, 1, true).unwrap().fills, [YELLOW.map(String::from)]);
        wb.sort_range(0, ALL, &[key(true, Some(ColorKey::fill(YELLOW))), key(false, None)], true).unwrap();
        assert_eq!(names(&wb, 5), ["c", "d", "a", "b"]);
    }

    #[test]
    fn conditional_formatting_colours_count() {
        let mut wb = Workbook::new().unwrap();
        for (i, v) in ["값", "10", "20", "30", "40"].iter().enumerate() {
            wb.set_input(0, i as i32 + 1, 1, v).unwrap();
        }
        let rule = serde_json::from_value(serde_json::json!({
            "type": "CellIs", "operator": "GreaterThan", "formula": "25", "formula2": null,
            "format": { "font": null, "fill": { "color": "#FFC7CE" }, "border": null, "num_fmt": null, "alignment": null },
            "stop_if_true": false
        }))
        .unwrap();
        wb.add_conditional_format(0, CellRange { r0: 2, c0: 1, r1: 5, c1: 1 }, rule).unwrap();
        wb.toggle_auto_filter(0, ALL).unwrap();
        assert_eq!(wb.filter_colors(0, 1).unwrap().fills, [None, Some("#FFC7CE".to_string())]);
        wb.set_filter_column(0, by(1, ColorKey::fill(Some("#FFC7CE")))).unwrap();
        assert_eq!(hidden(&wb), [2, 3]);
        // The rule's own format stays the first one of the file, and reading keeps it.
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("cf.xlsx");
        wb.save_xlsx(&path).unwrap();
        let mut back = Workbook::open_xlsx(&path).unwrap();
        assert_eq!(back.model().workbook.styles.dxfs.len(), 1);
        assert_eq!(back.filter_colors(0, 1).unwrap().fills, [None, Some("#FFC7CE".to_string())]);
    }

    #[test]
    fn colour_filters_survive_xlsx_without_growing_it() {
        let mut wb = book(&[("a", YELLOW, RED), ("b", None, None), ("c", RED, RED), ("d", YELLOW, None)]);
        for (row, text) in [(1, "값"), (2, "1"), (3, "2"), (4, "3"), (5, "4")] {
            wb.set_input(0, row, 2, text).unwrap();
        }
        wb.toggle_auto_filter(0, CellRange { c1: 2, ..ALL }).unwrap();
        wb.set_filter_column(0, by(1, ColorKey::font(RED))).unwrap();
        wb.set_filter_column(0, by(2, ColorKey::fill(None))).unwrap();
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("color.xlsx");
        for _ in 0..2 {
            wb.save_xlsx(&path).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
            let sheet = crate::ooxml::read_part(&mut zip, "xl/worksheets/sheet1.xml").unwrap();
            assert!(sheet.contains(r#"<filterColumn colId="0"><colorFilter dxfId="0" cellColor="0"/></filterColumn>"#), "{sheet}");
            assert!(sheet.contains(r#"<filterColumn colId="1"><colorFilter dxfId="1"/></filterColumn>"#), "{sheet}");
            let styles = crate::ooxml::read_part(&mut zip, "xl/styles.xml").unwrap();
            assert!(styles.contains(r#"<dxfs count="2"><dxf><fill><patternFill patternType="solid"><fgColor rgb="FFFF0000"/>"#), "{styles}");
            wb = Workbook::open_xlsx(&path).unwrap();
            assert_eq!(wb.auto_filter(0).unwrap().columns, [by(1, ColorKey::font(RED)), by(2, ColorKey::fill(None))]);
            assert_eq!(hidden(&wb), [3, 5]);
            assert!(wb.model().workbook.styles.dxfs.is_empty());
        }
    }

    #[test]
    fn many_colours_are_cut() {
        let mut wb = Workbook::new().unwrap();
        for i in 1..=120 {
            wb.set_style(0, CellRange { r0: i, c0: 1, r1: i, c1: 1 }, "fill.color", &format!("#0000{i:02X}")).unwrap();
        }
        wb.set_input(0, 120, 1, "x").unwrap();
        let colors = wb.range_colors(0, CellRange { r0: 1, c0: 1, r1: 1_048_576, c1: 1 }, 1, false).unwrap();
        assert_eq!((colors.fills.len(), colors.more), (LISTED, true));
        assert_eq!(colors.fonts, [None]);
    }
}
