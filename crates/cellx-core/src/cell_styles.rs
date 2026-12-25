//! 홈 → 셀 스타일: Excel's built-in cell styles and the workbook's own.
//!
//! The engine keeps named styles the way xlsx does (`cellStyleXfs` +
//! `cellStyles`), and each cell format names the style it uses, so changing a
//! style rewrites the formats rather than the cells. Built-in styles are told
//! apart by `builtinId`: a file may spell their names in any language.

use ironcalc_base::builtin_styles::get_builtin_style;
use ironcalc_base::types::{CellStyles, Color, Style, StyleIncludes};
use serde::Serialize;

use crate::sheetopts::Guard;
use crate::workbook::{CellRange, RecalcStats, Workbook};
use crate::{CellxError, Result};

/// (`builtinId`, the name written to a file, the Korean name shown, gallery section).
const BUILTINS: &[(i32, &str, &str, &str)] = &[
    (0, "Normal", "표준", "좋음, 나쁨 및 보통"),
    (26, "Good", "좋음", "좋음, 나쁨 및 보통"),
    (27, "Bad", "나쁨", "좋음, 나쁨 및 보통"),
    (28, "Neutral", "보통", "좋음, 나쁨 및 보통"),
    (22, "Calculation", "계산", "데이터 및 모델"),
    (23, "Check Cell", "셀 확인", "데이터 및 모델"),
    (53, "Explanatory Text", "설명 텍스트", "데이터 및 모델"),
    (20, "Input", "입력", "데이터 및 모델"),
    (24, "Linked Cell", "연결된 셀", "데이터 및 모델"),
    (10, "Note", "메모", "데이터 및 모델"),
    (21, "Output", "출력", "데이터 및 모델"),
    (11, "Warning Text", "경고문", "데이터 및 모델"),
    (15, "Title", "제목", "제목"),
    (16, "Heading 1", "제목 1", "제목"),
    (17, "Heading 2", "제목 2", "제목"),
    (18, "Heading 3", "제목 3", "제목"),
    (19, "Heading 4", "제목 4", "제목"),
    (25, "Total", "요약", "제목"),
    (30, "20% - Accent1", "20% - 강조색1", "테마 셀 스타일"),
    (34, "20% - Accent2", "20% - 강조색2", "테마 셀 스타일"),
    (38, "20% - Accent3", "20% - 강조색3", "테마 셀 스타일"),
    (42, "20% - Accent4", "20% - 강조색4", "테마 셀 스타일"),
    (46, "20% - Accent5", "20% - 강조색5", "테마 셀 스타일"),
    (50, "20% - Accent6", "20% - 강조색6", "테마 셀 스타일"),
    (31, "40% - Accent1", "40% - 강조색1", "테마 셀 스타일"),
    (35, "40% - Accent2", "40% - 강조색2", "테마 셀 스타일"),
    (39, "40% - Accent3", "40% - 강조색3", "테마 셀 스타일"),
    (43, "40% - Accent4", "40% - 강조색4", "테마 셀 스타일"),
    (47, "40% - Accent5", "40% - 강조색5", "테마 셀 스타일"),
    (51, "40% - Accent6", "40% - 강조색6", "테마 셀 스타일"),
    (32, "60% - Accent1", "60% - 강조색1", "테마 셀 스타일"),
    (36, "60% - Accent2", "60% - 강조색2", "테마 셀 스타일"),
    (40, "60% - Accent3", "60% - 강조색3", "테마 셀 스타일"),
    (44, "60% - Accent4", "60% - 강조색4", "테마 셀 스타일"),
    (48, "60% - Accent5", "60% - 강조색5", "테마 셀 스타일"),
    (52, "60% - Accent6", "60% - 강조색6", "테마 셀 스타일"),
    (29, "Accent1", "강조색1", "테마 셀 스타일"),
    (33, "Accent2", "강조색2", "테마 셀 스타일"),
    (37, "Accent3", "강조색3", "테마 셀 스타일"),
    (41, "Accent4", "강조색4", "테마 셀 스타일"),
    (45, "Accent5", "강조색5", "테마 셀 스타일"),
    (49, "Accent6", "강조색6", "테마 셀 스타일"),
    (3, "Comma", "쉼표", "표시 형식"),
    (6, "Comma [0]", "쉼표 [0]", "표시 형식"),
    (4, "Currency", "통화", "표시 형식"),
    (7, "Currency [0]", "통화 [0]", "표시 형식"),
    (5, "Percent", "백분율", "표시 형식"),
];

/// Number formats of a Korean Excel.
fn korean_format(builtin: i32) -> Option<&'static str> {
    match builtin {
        3 => Some(r#"_-* #,##0.00_-;-* #,##0.00_-;_-* "-"??_-;_-@_-"#),
        6 => Some(r#"_-* #,##0_-;-* #,##0_-;_-* "-"_-;_-@_-"#),
        4 => Some(r#"_-"₩"* #,##0.00_-;-"₩"* #,##0.00_-;_-"₩"* "-"??_-;_-@_-"#),
        7 => Some(r#"_-"₩"* #,##0_-;-"₩"* #,##0_-;_-"₩"* "-"_-;_-@_-"#),
        _ => None,
    }
}

/// How the gallery draws a style, with theme colours already resolved.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StylePreview {
    pub fill: Option<String>,
    pub color: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub size: f64,
    pub border_top: Option<String>,
    pub border_bottom: Option<String>,
    pub border_left: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CellStyleInfo {
    /// The name to pass back: the workbook's, or the built-in's own.
    pub name: String,
    /// Korean name of a built-in style (translated by the screen).
    pub label: Option<String>,
    pub section: String,
    pub custom: bool,
    pub preview: StylePreview,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CellStyleGallery {
    pub styles: Vec<CellStyleInfo>,
    /// The style of the active cell.
    pub active: String,
}

fn err(message: &str) -> CellxError {
    CellxError::Calc(message.into())
}

impl Workbook {
    fn style_entries(&self) -> &[CellStyles] {
        &self.model().workbook.styles.cell_styles
    }

    /// The workbook's entry for a built-in style.
    fn builtin_entry(&self, builtin: i32) -> Option<&CellStyles> {
        self.style_entries().iter().find(|s| if builtin == 0 { s.xf_id == 0 } else { s.builtin_id == builtin })
    }

    fn custom_entry(&self, name: &str) -> Result<CellStyles> {
        self.style_entries()
            .iter()
            .find(|s| s.name == name && s.builtin_id < 0 && s.xf_id > 0)
            .cloned()
            .ok_or_else(|| err("사용자 지정 셀 스타일이 아닙니다"))
    }

    /// A built-in style that the workbook does not have yet, in the
    /// workbook's own default font.
    fn builtin_definition(&self, builtin: i32, name: &str) -> Result<(Style, StyleIncludes)> {
        let (mut style, includes) = get_builtin_style(name).ok_or_else(|| err("셀 스타일을 찾지 못했습니다"))?;
        if let Some(normal) = self.model().workbook.styles.fonts.first() {
            style.font.name = normal.name.clone();
            style.font.family = normal.family;
            style.font.charset = normal.charset;
            if builtin != 15 {
                style.font.scheme = normal.scheme.clone();
            }
            if style.font.sz == 11.0 {
                style.font.sz = normal.sz;
            }
            if style.font.color == Color::None {
                style.font.color = normal.color.clone();
            }
        }
        if let Some(format) = korean_format(builtin) {
            style.num_fmt = format.into();
        }
        Ok((style, includes))
    }

    fn preview(&self, style: &Style) -> StylePreview {
        let color = |c: &Color| -> Option<String> {
            if *c == Color::None {
                return None;
            }
            let rgb = self.um.resolve_color(c);
            let rgb = rgb.trim_start_matches('#');
            let rgb = if rgb.len() == 8 { &rgb[2..] } else { rgb };
            (!rgb.is_empty()).then(|| format!("#{rgb}"))
        };
        let line = |b: &Option<ironcalc_base::types::BorderItem>| b.as_ref().map(|i| color(&i.color).unwrap_or_else(|| "#000000".into()));
        StylePreview {
            fill: color(&style.fill.color),
            color: color(&style.font.color),
            bold: style.font.b,
            italic: style.font.i,
            underline: style.font.u,
            size: style.font.sz,
            border_top: line(&style.border.top),
            border_bottom: line(&style.border.bottom),
            border_left: line(&style.border.left),
        }
    }

    /// The name of the style a cell uses.
    pub fn cell_style_name(&self, sheet: u32, row: i32, col: i32) -> Result<String> {
        let index = self.model().get_cell_style_index(sheet, row, col).map_err(CellxError::Calc)?;
        let xf_id = self.model().workbook.styles.cell_xfs.get(index as usize).map_or(0, |x| x.xf_id);
        let entry = self.style_entries().iter().find(|s| s.xf_id == xf_id).or_else(|| self.builtin_entry(0));
        Ok(entry.map_or_else(|| "Normal".to_string(), |s| s.name.clone()))
    }

    pub fn cell_style_gallery(&self, sheet: u32, row: i32, col: i32) -> Result<CellStyleGallery> {
        let mut styles = Vec::new();
        for &(builtin, english, korean, section) in BUILTINS {
            let (name, style) = match self.builtin_entry(builtin) {
                Some(e) => (e.name.clone(), self.um.get_named_style(&e.name).map_err(CellxError::Calc)?),
                None => (english.to_string(), self.builtin_definition(builtin, english)?.0),
            };
            let preview = self.preview(&style);
            styles.push(CellStyleInfo { name, label: Some(korean.into()), section: section.into(), custom: false, preview });
        }
        // The user's styles, and built-ins of a file that the list above has not.
        for e in self.style_entries() {
            if e.xf_id == 0 || BUILTINS.iter().any(|b| b.0 == e.builtin_id) {
                continue;
            }
            let Ok(style) = self.um.get_named_style(&e.name) else { continue };
            let custom = e.builtin_id < 0;
            let section = if custom { "사용자 지정" } else { "데이터 및 모델" };
            let preview = self.preview(&style);
            styles.push(CellStyleInfo { name: e.name.clone(), label: None, section: section.into(), custom, preview });
        }
        Ok(CellStyleGallery { styles, active: self.cell_style_name(sheet, row, col)? })
    }

    /// The workbook's name for `name`, adding the built-in style on first use.
    fn ensure_cell_style(&mut self, name: &str) -> Result<String> {
        if self.style_entries().iter().any(|s| s.name == name) {
            return Ok(name.to_string());
        }
        let &(builtin, english, ..) =
            BUILTINS.iter().find(|b| b.1 == name).ok_or_else(|| err("셀 스타일을 찾지 못했습니다"))?;
        if let Some(e) = self.builtin_entry(builtin) {
            return Ok(e.name.clone());
        }
        // A user style that took a built-in's name keeps it.
        let (style, includes) = self.builtin_definition(builtin, english)?;
        self.um
            .edit_style_table(|model| {
                model.create_named_style(english, &style, includes)?;
                if let Some(e) = model.workbook.styles.cell_styles.last_mut() {
                    e.builtin_id = builtin;
                }
                Ok(())
            })
            .map_err(CellxError::Calc)?;
        Ok(english.to_string())
    }

    fn restyle(&mut self, sheet: u32, range: CellRange, name: &str) -> Result<()> {
        self.um
            .restyle_range(&range.area(sheet), |model, style| model.workbook.styles.with_named_style(name, style))
            .map_err(CellxError::Calc)
    }

    /// Applies a cell style to every range as one undo step.
    pub fn apply_cell_style(&mut self, sheet: u32, ranges: &[CellRange], name: &str) -> Result<RecalcStats> {
        for r in ranges {
            self.guard(sheet, r.normalized(), Guard::FormatCells)?;
        }
        self.as_one_step(|wb| {
            let name = wb.ensure_cell_style(name)?;
            for r in ranges {
                wb.restyle(sheet, r.normalized(), &name)?;
            }
            Ok(())
        })
    }

    /// The formatting of a cell, as the definition of a style.
    fn style_of_cell(&self, sheet: u32, row: i32, col: i32) -> Result<Style> {
        let index = self.model().get_cell_style_index(sheet, row, col).map_err(CellxError::Calc)?;
        let style = self.model().workbook.styles.get_style(index).map_err(CellxError::Calc)?;
        Ok(Style { named: 0, quote_prefix: false, checkbox: false, ..style })
    }

    fn check_style_name(&self, name: &str) -> Result<()> {
        if name.is_empty() || name.chars().count() > 255 || name.chars().any(char::is_control) {
            return Err(err("스타일 이름은 1~255자로 입력하세요"));
        }
        let same = |other: &str| other.to_lowercase() == name.to_lowercase();
        if self.style_entries().iter().any(|s| same(&s.name)) || BUILTINS.iter().any(|b| same(b.1) || same(b.2)) {
            return Err(err("같은 이름의 셀 스타일이 있습니다"));
        }
        Ok(())
    }

    /// A style changes cells on every sheet, so a protected sheet that forbids
    /// formatting stops it.
    fn guard_styles(&self) -> Result<()> {
        for sheet in 0..self.model().workbook.worksheets.len() as u32 {
            self.guard(sheet, CellRange { r0: 1, c0: 1, r1: 1, c1: 1 }, Guard::FormatCells)?;
        }
        Ok(())
    }

    /// 새 셀 스타일: named after the formatting of a cell, which then uses it.
    pub fn create_cell_style(&mut self, sheet: u32, row: i32, col: i32, name: &str) -> Result<RecalcStats> {
        let name = name.trim();
        self.check_style_name(name)?;
        let cell = CellRange { r0: row, c0: col, r1: row, c1: col };
        self.guard(sheet, cell, Guard::FormatCells)?;
        let style = self.style_of_cell(sheet, row, col)?;
        self.as_one_step(|wb| {
            wb.um
                .edit_style_table(|model| model.create_named_style(name, &style, StyleIncludes::default()))
                .map_err(CellxError::Calc)?;
            wb.restyle(sheet, cell, name)
        })
    }

    /// Redefines a user style from a cell; the cells using it follow.
    pub fn update_cell_style(&mut self, sheet: u32, row: i32, col: i32, name: &str) -> Result<RecalcStats> {
        self.custom_entry(name)?;
        self.guard_styles()?;
        let style = self.style_of_cell(sheet, row, col)?;
        let includes = self.model().workbook.styles.get_style_includes(name).map_err(CellxError::Calc)?;
        let cell = CellRange { r0: row, c0: col, r1: row, c1: col };
        self.as_one_step(|wb| {
            wb.um
                .edit_style_table(|model| model.update_named_style(name, name, &style, includes))
                .map_err(CellxError::Calc)?;
            wb.restyle(sheet, cell, name)
        })
    }

    pub fn rename_cell_style(&mut self, name: &str, new_name: &str) -> Result<RecalcStats> {
        let xf_id = self.custom_entry(name)?.xf_id;
        let new_name = new_name.trim();
        if new_name == name {
            return Ok(RecalcStats::default());
        }
        if new_name.to_lowercase() != name.to_lowercase() {
            self.check_style_name(new_name)?;
        }
        self.as_one_step(|wb| {
            wb.um
                .edit_style_table(|model| {
                    for e in model.workbook.styles.cell_styles.iter_mut().filter(|e| e.xf_id == xf_id && e.name == name) {
                        e.name = new_name.to_string();
                    }
                    Ok(())
                })
                .map_err(CellxError::Calc)
        })
    }

    /// Deletes a user style; its cells become 표준 (formatting they set
    /// themselves stays, as in Excel).
    pub fn delete_cell_style(&mut self, name: &str) -> Result<RecalcStats> {
        let xf_id = self.custom_entry(name)?.xf_id;
        self.guard_styles()?;
        self.as_one_step(|wb| {
            wb.um
                .edit_style_table(|model| {
                    let styles = &mut model.workbook.styles;
                    let old = styles.cell_style_xfs.get(xf_id as usize).cloned().ok_or("스타일 정보가 없습니다")?;
                    let normal = styles.cell_style_xfs.first().cloned().unwrap_or_default();
                    let (old_align, normal_align) = (styles.named_alignment(xf_id), styles.named_alignment(0));
                    styles.cell_styles.retain(|e| !(e.xf_id == xf_id && e.name == name));
                    // Another name for the same record keeps the cells.
                    if styles.cell_styles.iter().any(|e| e.xf_id == xf_id) {
                        return Ok(());
                    }
                    for x in styles.cell_xfs.iter_mut().filter(|x| x.xf_id == xf_id) {
                        if !x.apply_number_format && x.num_fmt_id == old.num_fmt_id {
                            x.num_fmt_id = normal.num_fmt_id;
                        }
                        if !x.apply_font && x.font_id == old.font_id {
                            x.font_id = normal.font_id;
                        }
                        if !x.apply_fill && x.fill_id == old.fill_id {
                            x.fill_id = normal.fill_id;
                        }
                        if !x.apply_border && x.border_id == old.border_id {
                            x.border_id = normal.border_id;
                        }
                        if !x.apply_alignment && x.alignment == old_align {
                            x.alignment = normal_align.clone();
                        }
                        x.xf_id = 0;
                        x.apply_number_format = false;
                        x.apply_font = false;
                        x.apply_fill = false;
                        x.apply_border = false;
                        x.apply_alignment = false;
                        x.apply_protection = false;
                    }
                    Ok(())
                })
                .map_err(CellxError::Calc)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(row: i32, col: i32) -> CellRange {
        CellRange { r0: row, c0: col, r1: row, c1: col }
    }

    fn style(wb: &Workbook, row: i32, col: i32) -> Style {
        wb.um.get_cell_style(0, row, col).unwrap()
    }

    fn name(wb: &Workbook, row: i32, col: i32) -> String {
        wb.cell_style_name(0, row, col).unwrap()
    }

    #[test]
    fn applying_is_one_step_and_the_cell_remembers_it() {
        let mut wb = Workbook::new().unwrap();
        wb.apply_cell_style(0, &[cell(1, 1), cell(3, 3)], "Good").unwrap();
        assert_eq!((name(&wb, 1, 1), name(&wb, 3, 3), name(&wb, 2, 2)), ("Good".into(), "Good".into(), "normal".into()));
        // Formatting a styled cell keeps the style.
        wb.set_style(0, cell(1, 1), "font.b", "true").unwrap();
        assert_eq!(name(&wb, 1, 1), "Good");
        assert!(style(&wb, 1, 1).font.b);
        wb.undo().unwrap();
        wb.undo().unwrap();
        assert_eq!(name(&wb, 1, 1), "normal");
        assert_eq!(style(&wb, 3, 3).fill.color, Color::None);
        wb.redo().unwrap();
        assert_eq!(name(&wb, 3, 3), "Good");
        // A number format style keeps the fill underneath.
        wb.apply_cell_style(0, &[cell(3, 3)], "Percent").unwrap();
        assert_eq!(style(&wb, 3, 3).num_fmt, "0%");
        assert_ne!(style(&wb, 3, 3).fill.color, Color::None);
        wb.apply_cell_style(0, &[cell(3, 3)], "normal").unwrap();
        assert_eq!(style(&wb, 3, 3), Style { quote_prefix: false, ..style(&wb, 9, 9) });
    }

    #[test]
    fn every_built_in_is_listed_and_applies() {
        let mut wb = Workbook::new().unwrap();
        let gallery = wb.cell_style_gallery(0, 1, 1).unwrap();
        assert_eq!(gallery.styles.len(), BUILTINS.len());
        for (i, s) in gallery.styles.iter().enumerate() {
            wb.apply_cell_style(0, &[cell(i as i32 + 1, 1)], &s.name).unwrap();
            assert_eq!(name(&wb, i as i32 + 1, 1), s.name);
        }
    }

    #[test]
    fn number_styles_format_values() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "1234.5").unwrap();
        for style in ["Comma", "Comma [0]", "Currency", "Currency [0]"] {
            wb.apply_cell_style(0, &[cell(1, 1)], style).unwrap();
            let shown = wb.um.get_formatted_cell_value(0, 1, 1).unwrap();
            assert!(shown.contains("1,23"), "{style}: {shown}");
        }
    }

    #[test]
    fn a_column_takes_the_style() {
        let mut wb = Workbook::new().unwrap();
        wb.apply_cell_style(0, &[CellRange { r0: 1, c0: 2, r1: crate::refs::LAST_ROW, c1: 2 }], "Input").unwrap();
        assert_eq!(name(&wb, 500, 2), "Input");
        wb.undo().unwrap();
        assert_eq!(name(&wb, 500, 2), "normal");
    }

    #[test]
    fn user_styles_change_their_cells_and_deleting_makes_them_normal() {
        let mut wb = Workbook::new().unwrap();
        wb.set_style(0, cell(1, 1), "fill.fg_color", "#FF0000").unwrap();
        wb.set_style(0, cell(1, 1), "alignment.horizontal", "center").unwrap();
        wb.create_cell_style(0, 1, 1, "강조").unwrap();
        assert!(wb.create_cell_style(0, 1, 1, "강조").is_err());
        assert!(wb.create_cell_style(0, 1, 1, "좋음").is_err());
        wb.apply_cell_style(0, &[cell(2, 1), cell(3, 1)], "강조").unwrap();
        wb.set_style(0, cell(3, 1), "fill.fg_color", "#00FF00").unwrap();

        wb.set_style(0, cell(5, 1), "fill.fg_color", "#0000FF").unwrap();
        wb.update_cell_style(0, 5, 1, "강조").unwrap();
        assert_eq!(style(&wb, 2, 1).fill.color, Color::Rgb("#0000FF".into()));
        assert_eq!(style(&wb, 2, 1).alignment, None);
        assert_eq!(style(&wb, 3, 1).fill.color, Color::Rgb("#00FF00".into()), "own formatting stays");
        wb.undo().unwrap();
        assert_eq!(style(&wb, 2, 1).fill.color, Color::Rgb("#FF0000".into()));
        assert!(style(&wb, 2, 1).alignment.is_some());
        wb.redo().unwrap();

        wb.rename_cell_style("강조", "표시").unwrap();
        assert_eq!(name(&wb, 2, 1), "표시");
        wb.delete_cell_style("표시").unwrap();
        assert_eq!(name(&wb, 2, 1), "normal");
        assert_eq!(style(&wb, 2, 1).fill.color, Color::None);
        assert_eq!(style(&wb, 3, 1).fill.color, Color::Rgb("#00FF00".into()));
        wb.undo().unwrap();
        assert_eq!(name(&wb, 2, 1), "표시");
        assert_eq!(style(&wb, 2, 1).fill.color, Color::Rgb("#0000FF".into()));
        assert!(wb.delete_cell_style("normal").is_err());
    }

    #[test]
    fn styles_survive_xlsx() {
        let mut wb = Workbook::new().unwrap();
        wb.apply_cell_style(0, &[cell(1, 1)], "Heading 1").unwrap();
        wb.apply_cell_style(0, &[cell(2, 1)], "60% - Accent2").unwrap();
        wb.set_style(0, cell(3, 1), "alignment.horizontal", "center").unwrap();
        wb.create_cell_style(0, 3, 1, "가운데 <&>").unwrap();
        wb.create_cell_style(0, 4, 1, "삭제할 것").unwrap();
        wb.delete_cell_style("삭제할 것").unwrap();
        let path = std::env::temp_dir().join(format!("cellx-cell-styles-{}.xlsx", std::process::id()));
        wb.save_xlsx(&path).unwrap();
        if let Ok(keep) = std::env::var("CELLX_KEEP_XLSX") {
            std::fs::copy(&path, keep).unwrap();
        }
        let back = Workbook::open_xlsx(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!((name(&back, 1, 1), name(&back, 2, 1)), ("Heading 1".into(), "60% - Accent2".into()));
        assert_eq!(name(&back, 3, 1), "가운데 <&>");
        assert_eq!(name(&back, 4, 1), "normal");
        let gallery = back.cell_style_gallery(0, 3, 1).unwrap();
        let custom: Vec<_> = gallery.styles.iter().filter(|s| s.custom).map(|s| s.name.as_str()).collect();
        assert_eq!(custom, ["가운데 <&>"]);
        assert!(back.um.get_named_style("가운데 <&>").unwrap().alignment.is_some());
        assert_eq!(back.cell_style_gallery(0, 1, 1).unwrap().styles.len(), BUILTINS.len() + 1);
    }
}
