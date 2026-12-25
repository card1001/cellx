//! Cell formatting beyond the basics: rotated, indented, shrunk and right to
//! left text, underline kinds, superscript and subscript, pattern and gradient
//! fills, diagonal borders. What the grid draws and the format dialog shows,
//! and the automatic row height of rotated text.
//!
//! The engine keeps all of it (`vendor/ironcalc_base`, item 51); the paths
//! [`crate::workbook::Workbook::set_style`] takes are listed there.

use ironcalc_base::types::{Alignment, BorderStyle, Cell, Dxf, Fill, Font, Protection, Style, Styles, Underline, VertAlign};
use ironcalc_base::Model;
use serde::Serialize;

use crate::error::Result;
use crate::workbook::{BorderView, CellRange, Workbook};

/// `textRotation` of letters stacked from top to bottom.
pub const STACKED: i32 = 255;
/// Excel's highest row: 409.5 points.
const MAX_ROW_PX: f64 = 546.0;
/// More rows than this keep their height when their text is rotated.
const MAX_FIT_ROWS: usize = 20_000;

fn zero(n: &i32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PatternView {
    /// `patternType`: lightGray, darkUp, …
    pub name: &'static str,
    /// The dots or lines.
    pub color: String,
    /// What is behind them, if the file says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GradientView {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub path: bool,
    pub degree: f64,
    /// Left, right, top and bottom of a path gradient's inner rectangle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inner: Option<[f64; 4]>,
    pub stops: Vec<(f64, String)>,
}

/// The parts of a cell's format that few cells have.
#[derive(Debug, Clone, Serialize, Default, PartialEq)]
pub struct StyleExtras {
    /// double, singleAccounting or doubleAccounting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline_kind: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vert_align: Option<&'static str>,
    /// `textRotation` as in the file.
    #[serde(skip_serializing_if = "zero")]
    pub rotation: i32,
    #[serde(skip_serializing_if = "zero")]
    pub indent: i32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shrink: bool,
    #[serde(skip_serializing_if = "zero")]
    pub reading_order: i32,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub justify_last: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<PatternView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gradient: Option<Box<GradientView>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagonal: Option<BorderView>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub diagonal_up: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub diagonal_down: bool,
}

/// A border as the grid names it (in lower case).
pub(crate) fn border_name(style: &BorderStyle) -> String {
    style.to_string().to_ascii_lowercase()
}

impl StyleExtras {
    /// `color` turns a color of the workbook into `#RRGGBB`.
    pub(crate) fn of(s: &Style, color: impl Fn(&ironcalc_base::types::Color) -> Option<String>) -> StyleExtras {
        let a = s.alignment.as_ref();
        let black = || "#000000".to_string();
        let diagonal = s.border.diagonal.as_ref().filter(|_| s.border.diagonal_up || s.border.diagonal_down);
        StyleExtras {
            underline_kind: (s.font.u && s.font.u_kind != Underline::Single).then(|| s.font.u_kind.as_str()),
            vert_align: (s.font.vert_align != VertAlign::Baseline).then(|| s.font.vert_align.as_str()),
            rotation: a.map_or(0, |a| a.text_rotation),
            indent: a.map_or(0, |a| a.indent),
            shrink: a.is_some_and(|a| a.shrink_to_fit),
            reading_order: a.map_or(0, |a| a.reading_order),
            justify_last: a.is_some_and(|a| a.justify_last_line),
            pattern: s.fill.pattern.name().map(|name| PatternView {
                name,
                color: color(&s.fill.color).unwrap_or_else(black),
                bg: color(&s.fill.bg_color),
            }),
            gradient: s.fill.gradient.as_ref().map(|g| {
                Box::new(GradientView {
                    path: g.path,
                    degree: g.degree,
                    inner: g.path.then_some([g.left, g.right, g.top, g.bottom]),
                    stops: g.stops.iter().map(|(at, c)| (*at, color(c).unwrap_or_else(|| "#FFFFFF".into()))).collect(),
                })
            }),
            diagonal: diagonal.map(|i| BorderView { style: border_name(&i.style), color: color(&i.color).unwrap_or_else(black) }),
            diagonal_up: diagonal.is_some() && s.border.diagonal_up,
            diagonal_down: diagonal.is_some() && s.border.diagonal_down,
        }
    }

    /// The color behind the text when there is a pattern or a gradient: they
    /// cover the grid lines like any fill.
    pub(crate) fn base_fill(&self) -> Option<String> {
        if let Some(p) = &self.pattern {
            return Some(p.bg.clone().unwrap_or_else(|| "#FFFFFF".into()));
        }
        self.gradient.as_ref().map(|g| g.stops.first().map_or_else(|| "#FFFFFF".into(), |(_, c)| c.clone()))
    }
}

/// Whether a CellX before this formatting was kept would lose some of it when
/// it opens the file.
pub(crate) fn needs_new_format(styles: &Styles) -> bool {
    let alignment = |a: &Alignment| {
        let old = Alignment { horizontal: a.horizontal.clone(), vertical: a.vertical.clone(), wrap_text: a.wrap_text, ..Default::default() };
        *a != old
    };
    let font = |f: &Font| {
        f.u_kind != Underline::Single || f.vert_align != VertAlign::Baseline || f.sz.fract() != 0.0
    };
    let fill = |f: &Fill| f.gradient.is_some() || f.pattern.name().is_some();
    let border = |b: &ironcalc_base::types::Border| {
        let known = |s: &BorderStyle| matches!(s, BorderStyle::Thin | BorderStyle::Medium | BorderStyle::Thick | BorderStyle::Double);
        b.diagonal_up || b.diagonal_down || [&b.left, &b.right, &b.top, &b.bottom].into_iter().flatten().any(|i| !known(&i.style))
    };
    let dxf = |d: &Dxf| {
        d.fill.as_ref().is_some_and(fill)
            || d.border.as_ref().is_some_and(border)
            || d.font.as_ref().is_some_and(|f| f.u_kind != Underline::Single || f.vert_align.is_some())
    };
    styles.cell_xfs.iter().any(|x| {
        x.alignment.as_ref().is_some_and(alignment)
            || x.protection.is_some_and(|p| p != Protection::default())
            || styles.fonts.get(x.font_id as usize).is_some_and(font)
            || styles.fills.get(x.fill_id as usize).is_some_and(fill)
            || styles.borders.get(x.border_id as usize).is_some_and(border)
    }) || styles.dxfs.iter().any(dxf)
}

/// The width of a character in ems, close to 맑은 고딕's. There are no font
/// metrics here, so heights that follow from it are estimates.
fn em(c: char) -> f64 {
    match c {
        ' ' | 'i' | 'j' | 'l' | 'I' | '.' | ',' | '\'' | '|' | ':' | ';' | '!' => 0.3,
        'm' | 'w' | 'M' | 'W' | '%' | '@' => 0.88,
        'A'..='Z' => 0.65,
        c if (c as u32) < 0x1100 => 0.56,
        _ => 0.95,
    }
}

/// The height a cell's text takes, in pixels. `width` is the room for wrapped
/// lines.
pub(crate) fn text_height(text: &str, size_pt: f64, bold: bool, rotation: i32, wrap: bool, width: f64) -> f64 {
    let px = size_pt * 4.0 / 3.0;
    let line = px * 1.36;
    let measure = |t: &str| t.chars().map(em).sum::<f64>() * px * if bold { 1.06 } else { 1.0 };
    if rotation == STACKED {
        let longest = text.lines().map(|l| l.chars().count()).max().unwrap_or(0);
        return longest as f64 * line + 4.0;
    }
    if rotation == 0 {
        let room = (width - 6.0).max(px);
        let lines: f64 = if wrap { text.split('\n').map(|l| (measure(l) / room).ceil().max(1.0)).sum() } else { 1.0 };
        return lines * line + 2.0;
    }
    let degrees = if rotation > 90 { 90 - rotation } else { rotation } as f64;
    let (sin, cos) = (degrees.abs().to_radians().sin(), degrees.to_radians().cos());
    let longest = text.lines().map(measure).fold(0.0, f64::max);
    let lines = text.split('\n').count().max(1) as f64;
    longest * sin + lines * line * cos + 6.0
}

/// The height Excel's AutoFit would give a row, in pixels (an estimate).
/// Cells merged over several rows do not count, as in Excel.
fn auto_row_height(m: &Model, sheet: u32, row: i32) -> Result<f64> {
    let ws = m.workbook.worksheet(sheet)?;
    let merges = m.get_merged_cells(sheet)?;
    let mut height = m.get_row_height(sheet, crate::refs::LAST_ROW)?;
    for (col, cell) in ws.sheet_data.cells_in_row(row) {
        if matches!(*cell, Cell::EmptyCell { .. }) {
            continue;
        }
        if merges.iter().any(|c| c.height > 1 && row >= c.row && row < c.row + c.height && col >= c.column && col < c.column + c.width) {
            continue;
        }
        let style = m.get_style_for_cell(sheet, row, col)?;
        let a = style.alignment.unwrap_or_default();
        let text = m.get_formatted_cell_value(sheet, row, col)?;
        if text.is_empty() {
            continue;
        }
        let width = if a.wrap_text { m.get_column_width(sheet, col)? } else { 0.0 };
        // The largest part of a text with several fonts decides.
        let size = m.rich_text(sheet, row, col).into_iter().flatten().filter_map(|r| r.font.as_ref()?.sz).fold(style.font.sz, f64::max);
        height = height.max(text_height(&text, size, style.font.b, a.text_rotation, a.wrap_text, width));
    }
    Ok(height.round().min(MAX_ROW_PX))
}

/// Rows of a file that say no height and hold rotated text get the height
/// Excel gives them when it opens the file.
pub(crate) fn fit_rotated_rows(m: &mut Model) {
    let rotated: Vec<bool> = m.workbook.styles.cell_xfs.iter().map(|x| x.alignment.as_ref().is_some_and(|a| a.text_rotation != 0)).collect();
    if !rotated.contains(&true) {
        return;
    }
    let mut rows: Vec<(u32, i32)> = Vec::new();
    for (sheet, ws) in m.workbook.worksheets.iter().enumerate() {
        let sheet = sheet as u32;
        let default = m.get_row_height(sheet, crate::refs::LAST_ROW).unwrap_or(0.0);
        let mut last = 0;
        for (row, _, cell) in ws.sheet_data.cells() {
            let style = cell.get_style();
            if row == last || matches!(*cell, Cell::EmptyCell { .. }) || rotated.get(style as usize) != Some(&true) {
                continue;
            }
            last = row;
            let given = m.is_row_custom_height(sheet, row).unwrap_or(false) || m.get_row_height(sheet, row).is_ok_and(|h| (h - default).abs() > 0.01);
            if !given {
                rows.push((sheet, row));
            }
        }
    }
    rows.dedup();
    if rows.len() > MAX_FIT_ROWS {
        return;
    }
    for (sheet, row) in rows {
        let Ok(height) = auto_row_height(m, sheet, row) else { continue };
        if m.get_row_height(sheet, row).is_ok_and(|h| height > h + 0.5) && m.set_row_height(sheet, row, height).is_ok() {
            m.set_row_custom_height(sheet, row, false).ok();
        }
    }
}

impl Workbook {
    /// The rows with cells in `range`.
    fn rows_with_cells(&self, sheet: u32, range: CellRange) -> Result<Vec<i32>> {
        let r = range.normalized();
        let ws = self.model().workbook.worksheet(sheet)?;
        let mut rows: Vec<i32> = if ((r.r1 - r.r0) as usize) < MAX_FIT_ROWS {
            (r.r0..=r.r1).filter(|row| !ws.sheet_data.cells_in_row(*row).is_empty()).collect()
        } else {
            ws.sheet_data.rows().into_iter().filter(|row| (r.r0..=r.r1).contains(row)).collect()
        };
        rows.sort_unstable();
        Ok(rows)
    }

    /// Fits the height of rows whose height was not set by hand (or of all of
    /// them) to their text. Part of the caller's undo step.
    pub(crate) fn fit_rows(&mut self, sheet: u32, rows: &[i32], all: bool) -> Result<()> {
        for &row in rows {
            let custom = self.model().is_row_custom_height(sheet, row)?;
            if !all && custom {
                continue;
            }
            let height = auto_row_height(self.model(), sheet, row)?;
            if custom || (height - self.model().get_row_height(sheet, row)?).abs() > 0.5 {
                self.um.set_rows_height_as(sheet, row, row, height, false)?;
            }
        }
        Ok(())
    }

    /// After the text direction of a range changed: its rows get their
    /// automatic height, as in Excel.
    pub(crate) fn fit_after_rotation(&mut self, sheet: u32, range: CellRange) -> Result<()> {
        let rows = self.rows_with_cells(sheet, range)?;
        if rows.len() > MAX_FIT_ROWS {
            return Ok(());
        }
        self.fit_rows(sheet, &rows, false)
    }

    /// After typing: a row whose cell has rotated text grows with it.
    pub(crate) fn fit_after_input(&mut self, sheet: u32, row: i32, col: i32) -> Result<()> {
        let index = self.model().get_cell_style_index(sheet, row, col)?;
        let rotated = self.model().workbook.styles.cell_xfs.get(index as usize).and_then(|x| x.alignment.as_ref()).is_some_and(|a| a.text_rotation != 0);
        if rotated {
            self.fit_rows(sheet, &[row], false)?;
        }
        Ok(())
    }

    /// 행 높이 자동 맞춤.
    pub fn autofit_rows(&mut self, sheet: u32, r0: i32, r1: i32) -> Result<()> {
        let range = CellRange { r0, c0: 1, r1, c1: 1 };
        self.guard(sheet, range, crate::sheetopts::Guard::FormatRows)?;
        let rows = self.rows_with_cells(sheet, range)?;
        if rows.len() > MAX_FIT_ROWS {
            return Err(crate::error::CellxError::Calc("한 번에 행 20,000개까지 높이를 맞출 수 있습니다".into()));
        }
        let start = self.begin();
        self.fit_rows(sheet, &rows, true)?;
        self.commit(start)?;
        Ok(())
    }
}

/// The formats (`dxf`) conditional formats use, by number.
pub(crate) fn dxfs_of_rules(book: &ironcalc_base::types::Workbook) -> std::collections::BTreeSet<u32> {
    use ironcalc_base::cf_types::CfRule;
    book.worksheets
        .iter()
        .flat_map(|w| w.conditional_formatting.iter())
        .filter_map(|cf| match &cf.cf_rule {
            CfRule::CellIs { dxf_id, .. }
            | CfRule::Text { dxf_id, .. }
            | CfRule::TimePeriod { dxf_id, .. }
            | CfRule::DuplicateValues { dxf_id, .. }
            | CfRule::UniqueValues { dxf_id, .. }
            | CfRule::Blanks { dxf_id, .. }
            | CfRule::NotBlanks { dxf_id, .. }
            | CfRule::Errors { dxf_id, .. }
            | CfRule::NoErrors { dxf_id, .. }
            | CfRule::AboveAverage { dxf_id, .. }
            | CfRule::BelowAverage { dxf_id, .. }
            | CfRule::Top10 { dxf_id, .. }
            | CfRule::Bottom10 { dxf_id, .. }
            | CfRule::Formula { dxf_id, .. } => Some(*dxf_id),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use roxmltree::{Document, Node};

    use super::*;

    /// Each file with the number of cells it has.
    const FILES: [(&str, &[u8], usize); 2] = [
        ("xlsxwriter", include_bytes!("../tests/fixtures/formats_xlsxwriter.xlsx"), 85),
        ("openpyxl", include_bytes!("../tests/fixtures/formats_openpyxl.xlsx"), 79),
    ];

    fn open(bytes: &[u8]) -> Workbook {
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("a.xlsx");
        std::fs::write(&path, bytes).unwrap();
        let wb = Workbook::open_xlsx(&path).unwrap();
        std::fs::remove_dir_all(dir).ok();
        wb
    }

    fn part(bytes: &[u8], name: &str) -> String {
        crate::ooxml::read_part(&mut zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap(), name).unwrap()
    }

    fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
        n.children().find(|c| c.has_tag_name(name))
    }

    /// An element without what means the same as nothing, so two spellings of
    /// one format compare equal.
    fn canonical(n: Node) -> String {
        let name = n.tag_name().name();
        let mut attributes: Vec<String> = n
            .attributes()
            .filter(|a| {
                !matches!(
                    (name, a.name(), a.value()),
                    ("alignment", "horizontal", "general") | ("alignment", "vertical", "bottom") | ("alignment", _, "0") | (_, "diagonalUp" | "diagonalDown", "0")
                        | ("protection", "locked", "1") | ("protection", "hidden", "0") | ("color" | "fgColor" | "bgColor", "tint", "0")
                        | ("gradientFill", "type", "linear") | ("gradientFill", _, "0")
                        | (_, "val", "1" | "true" | "single")
                )
            })
            .map(|a| {
                let v = match a.value() {
                    "true" => "1".into(),
                    v if a.name() == "rgb" => v[2..].to_ascii_uppercase(),
                    v => v.parse::<f64>().map_or(v.to_string(), |n| n.to_string()),
                };
                format!("{}={v}", a.name())
            })
            .collect();
        attributes.sort();
        let kind = n.attribute("patternType");
        let mut children: Vec<String> = n
            .children()
            .filter(|c| c.is_element())
            // A solid cell fill has only its foreground.
            .filter(|c| !(kind == Some("solid") && c.has_tag_name("bgColor")) && !(name == "patternFill" && kind.is_none() && c.has_tag_name("fgColor")))
            .filter(|c| !matches!((c.tag_name().name(), c.attribute("val")), ("vertAlign", Some("baseline")) | ("scheme", Some("none"))))
            .map(canonical)
            .filter(|c| !matches!(c.as_str(), "left()" | "right()" | "top()" | "bottom()" | "vertical()" | "horizontal()" | "diagonal()" | "alignment()" | "protection()" | "color(auto=1)" | "color(indexed=64)"))
            .collect();
        if name != "gradientFill" {
            children.sort();
        }
        if name == "patternFill" && (kind == Some("none") || children.is_empty() && attributes.is_empty()) {
            return "none".into();
        }
        attributes.extend(children);
        format!("{name}({})", attributes.join(","))
    }

    /// The format of every cell of the first sheet, spelled out, and the dxfs.
    fn formats(bytes: &[u8]) -> (BTreeMap<String, String>, Vec<String>) {
        let styles = part(bytes, "xl/styles.xml");
        let doc = Document::parse(&styles).unwrap();
        let root = doc.root_element();
        let list = |name: &str| -> Vec<Node> { child(root, name).map(|l| l.children().filter(|n| n.is_element()).collect()).unwrap_or_default() };
        let (fonts, fills, borders, xfs) = (list("fonts"), list("fills"), list("borders"), list("cellXfs"));
        let codes: BTreeMap<&str, &str> = list("numFmts").iter().map(|n| (n.attribute("numFmtId").unwrap(), n.attribute("formatCode").unwrap())).collect();
        let xfs: Vec<String> = xfs
            .iter()
            .map(|x| {
                let of = |list: &[Node], key: &str| canonical(list[x.attribute(key).map_or(0, |i| i.parse::<usize>().unwrap())]);
                let own = |name: &str| child(*x, name).map(canonical).filter(|c| !c.ends_with("()")).unwrap_or_default();
                let id = x.attribute("numFmtId").unwrap_or("0");
                format!(
                    "{} {} {} {} {} {}",
                    of(&fonts, "fontId"),
                    of(&fills, "fillId"),
                    of(&borders, "borderId"),
                    own("alignment"),
                    own("protection"),
                    codes.get(id).unwrap_or(&id)
                )
            })
            .collect();
        let sheet = part(bytes, "xl/worksheets/sheet1.xml");
        let doc = Document::parse(&sheet).unwrap();
        let cells = doc
            .descendants()
            .filter(|n| n.has_tag_name("c"))
            .map(|c| (c.attribute("r").unwrap().to_string(), xfs[c.attribute("s").map_or(0, |s| s.parse().unwrap())].clone()))
            .collect();
        (cells, list("dxfs").into_iter().map(canonical).collect())
    }

    #[test]
    fn saving_keeps_every_cell_format_of_other_programs() {
        for (name, bytes, cells) in FILES {
            let wb = open(bytes);
            let saved = wb.xlsx_bytes().unwrap();
            let (before, rules) = formats(bytes);
            let (after, rules_after) = formats(&saved);
            assert_eq!(before.len(), cells, "{name}");
            let lost: Vec<String> = before.iter().filter(|(cell, f)| after.get(*cell) != Some(f)).map(|(cell, f)| format!("{cell}\n  {f}\n  {}", after.get(cell).map_or("-", |s| s))).collect();
            assert!(lost.is_empty(), "{name}: {} cells\n{}", lost.len(), lost.join("\n"));
            assert_eq!(rules, rules_after, "{name}");
            // And the file we wrote reads back to the same.
            assert_eq!(formats(&open(&saved).xlsx_bytes().unwrap()), (after, rules_after), "{name}");
            assert_eq!(crate::project::format_version_for(&wb), 4);
        }
        assert_eq!(crate::project::format_version_for(&Workbook::new().unwrap()), 1);
    }

    fn one(r: i32, c: i32) -> CellRange {
        CellRange { r0: r, c0: c, r1: r, c1: c }
    }

    #[test]
    fn the_format_dialog_s_changes_are_saved_and_shown() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "가나다 abc").unwrap();
        for (path, value) in [
            ("alignment.horizontal", "center"),
            ("alignment.indent_delta", "2"),
            ("alignment.shrink_to_fit", "true"),
            ("alignment.reading_order", "2"),
            ("font.u", "doubleAccounting"),
            ("font.vert_align", "superscript"),
            ("font.size", "10.5"),
            ("fill.fg_color", "#FFFF00"),
            ("fill.pattern", "darkUp"),
            ("fill.pattern_color", "#FF0000"),
            ("border.diagonal_up", "dashDot #00FF00"),
            ("border.diagonal_down", "dashDot #00FF00"),
        ] {
            wb.set_style(0, one(1, 1), path, value).unwrap();
        }
        let wb = open(&wb.xlsx_bytes().unwrap());
        let d = wb.detail(0, 1, 1).unwrap().style;
        assert_eq!((d.align.as_str(), d.more.indent, d.more.shrink, d.more.reading_order, d.size), ("left", 2, true, 2, 10.5));
        assert_eq!((d.underline, d.more.underline_kind, d.more.vert_align), (true, Some("doubleAccounting"), Some("superscript")));
        assert_eq!(d.more.pattern, Some(PatternView { name: "darkUp", color: "#FF0000".into(), bg: Some("#FFFF00".into()) }));
        assert_eq!(d.more.diagonal, Some(BorderView { style: "dashdot".into(), color: "#00FF00".into() }));
        assert!(d.more.diagonal_up && d.more.diagonal_down);
    }

    #[test]
    fn a_plain_fill_replaces_a_pattern_and_a_gradient() {
        let mut wb = Workbook::new().unwrap();
        let more = |wb: &Workbook| wb.detail(0, 1, 1).unwrap().style.more;
        wb.set_style(0, one(1, 1), "fill.gradient", "linear 90;0 #FFFFFF;1 [4,0]").unwrap();
        assert_eq!(more(&wb).gradient.unwrap().stops, vec![(0.0, "#FFFFFF".to_string()), (1.0, "#4472C4".to_string())]);
        wb.set_style(0, one(1, 1), "fill.fg_color", "#00FF00").unwrap();
        assert_eq!(more(&wb), StyleExtras::default());
        for bad in ["", "linear", "linear 90;0 #FFFFFF", "linear x;0 #FFFFFF;1 #000000", "path 1 1 1;0 #FFFFFF;1 #000000", "linear 0;2 #FFFFFF;1 #000000"] {
            assert!(wb.set_style(0, one(1, 1), "fill.gradient", bad).is_err(), "{bad}");
        }
        assert!(wb.set_style(0, one(1, 1), "alignment.text_rotation", "200").is_err());
        wb.set_style(0, one(1, 1), "fill.pattern", "none").unwrap();
        assert_eq!(wb.model().get_style_for_cell(0, 1, 1).unwrap().fill, Fill::default());
    }

    #[test]
    fn a_new_font_drops_the_theme_s_scheme() {
        let mut wb = Workbook::new().unwrap();
        wb.set_style(0, one(1, 1), "font.name", "Arial").unwrap();
        let font = wb.model().get_style_for_cell(0, 1, 1).unwrap().font;
        assert_eq!((font.name.as_str(), font.scheme), ("Arial", ironcalc_base::types::FontScheme::None));
    }

    #[test]
    fn rows_grow_and_shrink_with_rotated_text() {
        let mut wb = Workbook::new().unwrap();
        let height = |wb: &Workbook, r: i32| wb.model().get_row_height(0, r).unwrap();
        let plain = height(&wb, 1);
        for r in 1..=3 {
            wb.set_input(0, r, 1, "아주 긴 글자를 세로로 돌린 칸").unwrap();
        }
        wb.set_row_height(0, 3, 3, 30.0).unwrap();
        wb.set_style(0, CellRange { r0: 1, c0: 1, r1: 3, c1: 1 }, "alignment.text_rotation", "90").unwrap();
        let tall = height(&wb, 1);
        assert!(tall > 8.0 * plain, "{tall}");
        assert_eq!(height(&wb, 3), 30.0, "a height set by hand stays");
        wb.set_input(0, 2, 1, "짧게").unwrap();
        assert!(height(&wb, 2) < tall / 2.0);
        wb.set_style(0, one(1, 1), "alignment.text_rotation", "45").unwrap();
        assert!(height(&wb, 1) < tall && height(&wb, 1) > 4.0 * plain);
        wb.undo().unwrap();
        assert_eq!(height(&wb, 1), tall);
        wb.set_style(0, one(1, 1), "alignment.text_rotation", "0").unwrap();
        assert_eq!(height(&wb, 1), plain);
        wb.autofit_rows(0, 1, 3).unwrap();
        assert!(height(&wb, 3) > 8.0 * plain);
        // The file gives rotated rows no height: opening it does.
        let opened = open(FILES[0].1);
        // Row 2 has "글자 Abc" at 90 degrees: it is as high as that text is long.
        assert_eq!(height(&opened, 2), text_height("글자 Abc", 11.0, false, 90, false, 0.0).round());
        assert!(height(&opened, 2) > 2.0 * plain);
        assert!(!opened.model().is_row_custom_height(0, 2).unwrap());
    }

    #[test]
    fn locking_a_cell_that_the_file_unlocked_is_saved() {
        let mut wb = Workbook::new().unwrap();
        wb.set_style(0, one(2, 2), "protection.locked", "false").unwrap();
        wb.set_style(0, one(2, 2), "protection.hidden", "true").unwrap();
        wb.protect_sheet(0, None, Default::default()).unwrap();
        let mut wb = open(&wb.xlsx_bytes().unwrap());
        assert!(!wb.is_locked(0, 2, 2));
        // Saving again does not add the same range again.
        let mut wb2 = open(&wb.xlsx_bytes().unwrap());
        assert_eq!(wb2.unlocked.len(), 1);
        wb2 = open(&wb2.xlsx_bytes().unwrap());
        assert_eq!(wb2.unlocked.len(), 1);
        wb.unprotect_sheet(0, None).unwrap();
        wb.set_locked(0, one(2, 2), true).unwrap();
        wb.protect_sheet(0, None, Default::default()).unwrap();
        let wb = open(&wb.xlsx_bytes().unwrap());
        assert!(wb.is_locked(0, 2, 2));
        assert_eq!(wb.model().get_style_for_cell(0, 2, 2).unwrap().protection, Some(Protection { locked: true, hidden: true }));
    }
}
