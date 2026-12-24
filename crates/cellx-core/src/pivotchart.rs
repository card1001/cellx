//! 피벗 차트: a chart that shows a pivot table. It has the pivot's id instead
//! of a range of its own; the points are the pivot's items, without subtotals
//! and grand totals, wherever the pivot is and however large it became.
//! `Chart::range` follows the pivot, so that the chart still has cells to show
//! when the pivot is deleted or an older reader opens the file.

use std::collections::{HashMap, HashSet};

use ironcalc_base::{PivotLayout, PivotLine};
use serde::{Deserialize, Serialize};

use crate::error::{CellxError, Result};
use crate::extras::{Chart, ChartData, ChartKind, PivotDef, Series};
use crate::objects::range_a1;
use crate::ooxml::{abs_range, esc};
use crate::value::Scalar;
use crate::workbook::{quote_sheet, CellRange, Workbook};

/// Excel reads no longer formula in a chart.
const MAX_FORMULA: usize = 8000;

impl ChartKind {
    /// Kinds a pivot table can feed. Excel refuses the others (분산형, 거품형,
    /// 주식형, 히스토그램, …), so a new kind is refused until it is listed.
    pub fn pivot_fed(self) -> bool {
        matches!(
            self,
            ChartKind::Column | ChartKind::Bar | ChartKind::Line | ChartKind::Area | ChartKind::Pie | ChartKind::Doughnut | ChartKind::Radar
        )
    }
}

fn check_kind(kind: ChartKind) -> Result<()> {
    if kind.pivot_fed() {
        return Ok(());
    }
    Err(CellxError::Calc(
        "이 차트 종류는 피벗 테이블의 데이터로 만들 수 없습니다. 세로·가로 막대형, 꺾은선형, 영역형, 원형, 도넛형, 방사형 중에서 고르거나 데이터를 피벗 테이블 밖으로 복사하세요".into(),
    ))
}

/// The points of a pivot chart.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct PivotPoints {
    /// The labels of each row field, outermost first, when there are several.
    pub levels: Vec<Vec<String>>,
    /// The sheet row of each point; subtotals leave gaps.
    #[serde(skip)]
    pub rows: Vec<i32>,
    /// CellX wrote the pivot's cells (they are not the ones of an xlsx file).
    #[serde(skip)]
    pub rewritten: bool,
}

/// Where a chart of a project file is, and the pivot it shows.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PivotChartLink {
    pub sheet: u32,
    /// Its place among the charts of the sheet in the project's workbook.
    pub index: usize,
    pub pivot: u32,
}

/// The lines standing for items: neither grand totals nor subtotals, which are
/// the lines of a group with lines of its own. A group without them (a
/// collapsed one) is a point itself.
fn leaves(lines: &[PivotLine]) -> Vec<&PivotLine> {
    let groups: HashSet<&[(String, String)]> = lines.iter().flat_map(|l| (1..l.items.len()).map(|n| &l.items[..n])).collect();
    lines.iter().filter(|l| !l.items.is_empty() && !groups.contains(&l.items[..])).collect()
}

/// Which lines of a pivot its chart shows; offsets are from the first cell.
struct Plan<'a> {
    layout: &'a PivotLayout,
    /// The row of the value columns' headings.
    head: i32,
    label_cols: i32,
    rows: Vec<&'a PivotLine>,
    columns: Vec<&'a PivotLine>,
}

impl<'a> Plan<'a> {
    fn of(def: &'a PivotDef) -> Option<Plan<'a>> {
        let layout = def.lookup.as_deref()?;
        // Values one below another (an Excel layout) are no columns of numbers.
        if layout.rows.iter().any(|l| l.data.is_some()) {
            return None;
        }
        let first = layout.rows.iter().map(|l| l.offset).min()?;
        let label_cols = layout.columns.iter().map(|l| l.offset).min()?;
        // Without row fields the totals are the only row.
        let rows = if layout.row_fields.is_empty() { layout.rows.last().into_iter().collect() } else { leaves(&layout.rows) };
        let mut columns = if layout.column_fields.is_empty() { layout.columns.iter().collect() } else { leaves(&layout.columns) };
        if columns.is_empty() {
            // Filters left nothing: one empty series keeps the chart.
            columns.extend(layout.columns.last());
        }
        Some(Plan { layout, head: (first - 1).max(0), label_cols, rows, columns })
    }

    /// The cells from the headings to the last item, with the innermost labels.
    fn range(&self, def: &PivotDef) -> CellRange {
        let first = self.columns.iter().map(|c| c.offset).min().unwrap_or(0);
        CellRange {
            r0: def.row + self.head,
            c0: def.col + (first - 1).max(0),
            r1: def.row + self.rows.iter().map(|r| r.offset).max().unwrap_or(self.head),
            c1: def.col + self.columns.iter().map(|c| c.offset).max().unwrap_or(first),
        }
    }
}

/// `cells` (of whole columns of points) as a formula: the ranges between the
/// subtotals. `Sheet1!$A$4:$A$5` or `(Sheet1!$A$4:$A$5,Sheet1!$A$7)`.
pub(crate) fn formula(d: &ChartData, sheet: &str, cells: ((i32, i32), (i32, i32))) -> String {
    let whole = abs_range(sheet, cells);
    let rows = d.pivot.as_ref().map_or(&[][..], |p| &p.rows);
    let ((_, c0), (_, c1)) = cells;
    let parts: Vec<String> = rows
        .chunk_by(|a, b| a + 1 == *b)
        .map(|run| abs_range(sheet, ((run[0], c0), (run[run.len() - 1], c1))))
        .collect();
    let list = format!("({})", parts.join(","));
    if parts.len() < 2 || list.len() > MAX_FORMULA { whole } else { list }
}

/// `c:cat` with a level for each row field, or `None` for one level.
pub(crate) fn category_xml(d: &ChartData, sheet: &str) -> Option<String> {
    let levels = &d.pivot.as_ref()?.levels;
    let cells = d.categories_ref?;
    if levels.len() < 2 || (cells.1 .1 - cells.0 .1 + 1) as usize != levels.len() {
        return None;
    }
    let mut out = String::new();
    // The innermost level comes first; the others name the start of a group.
    for (k, level) in levels.iter().enumerate().rev() {
        let inner = k + 1 == levels.len();
        out.push_str("<c:lvl>");
        for (i, text) in level.iter().enumerate() {
            let starts = i == 0 || levels[..=k].iter().any(|l| l[i] != l[i - 1]);
            if !text.is_empty() && (inner || starts) {
                out.push_str(&format!(r#"<c:pt idx="{i}"><c:v>{}</c:v></c:pt>"#, esc(text)));
            }
        }
        out.push_str("</c:lvl>");
    }
    Some(format!(
        r#"<c:cat><c:multiLvlStrRef><c:f>{}</c:f><c:multiLvlStrCache><c:ptCount val="{}"/>{out}</c:multiLvlStrCache></c:multiLvlStrRef></c:cat>"#,
        esc(&formula(d, sheet, cells)),
        d.categories.len()
    ))
}

/// Whether a `c:pivotSource` name (`[Book1.xlsx]Sheet1!PivotTable1`) is of the
/// table `table` on the sheet `sheet`.
fn names_table(source: &str, sheet: &str, table: &str) -> bool {
    let source = source.trim().to_lowercase();
    let quoted = quote_sheet(sheet);
    // Also with the quotes around the book: `'[Book1.xlsx]내 시트'!PivotTable1`.
    let inside = format!("{}'", sheet.replace('\'', "''"));
    [sheet, &quoted, &inside].iter().any(|s| {
        let own = format!("{s}!{table}").to_lowercase();
        source.strip_suffix(own.as_str()).is_some_and(|book| book.is_empty() || book.ends_with(']'))
    })
}

impl Workbook {
    /// The pivot table a chart shows.
    pub(crate) fn chart_pivot(&self, c: &Chart) -> Option<&PivotDef> {
        let id = c.pivot?;
        self.pivots.iter().find(|p| p.id == id)
    }

    pub(crate) fn has_pivot_charts(&self) -> bool {
        self.charts.iter().any(|c| self.chart_pivot(c).is_some())
    }

    /// The data of a pivot chart, from what the pivot's rows and columns stand
    /// for. `None` for other charts, and when the layout is not known (the
    /// chart then shows its range).
    pub(crate) fn pivot_chart_data(&self, c: &Chart) -> Option<ChartData> {
        let def = self.chart_pivot(c)?;
        let plan = Plan::of(def)?;
        let sheet = def.sheet;
        let text = |r: i32, col: i32| self.model().get_formatted_cell_value(sheet, r, col).unwrap_or_default();
        let rows: Vec<i32> = plan.rows.iter().map(|l| def.row + l.offset).collect();
        let (first, last) = (rows.first().copied().unwrap_or(def.row + plan.head), rows.last().copied().unwrap_or(def.row + plan.head));
        let depth = plan.layout.row_fields.len();
        let mut levels: Vec<Vec<String>> = vec![Vec::with_capacity(rows.len()); depth];
        for (line, r) in plan.rows.iter().zip(&rows) {
            for (k, level) in levels.iter_mut().enumerate() {
                let label = match line.items.get(k) {
                    None => String::new(),
                    Some(_) if def.excel_items.is_none() => text(*r, def.col + k as i32),
                    // Excel's forms put the innermost label in different columns.
                    Some((_, item)) if k + 1 == line.items.len() => {
                        (0..plan.label_cols).rev().map(|j| text(*r, def.col + j)).find(|t| !t.is_empty()).unwrap_or_else(|| item.clone())
                    }
                    Some((_, item)) => item.clone(),
                };
                level.push(label);
            }
        }
        let categories = (0..rows.len())
            .map(|i| match depth {
                0 => "총합계".to_string(),
                _ => levels.iter().map(|l| l[i].as_str()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" - "),
            })
            .collect();
        let head = def.row + plan.head;
        let series: Vec<Series> = plan
            .columns
            .iter()
            .map(|line| {
                let col = def.col + line.offset;
                let heading = text(head, col);
                let name = if def.excel_items.is_none() {
                    heading.clone()
                } else {
                    let value = line.data.or(line.items.is_empty().then_some(0)).and_then(|d| plan.layout.data_fields.get(d)?.first());
                    line.items.iter().map(|(_, item)| item).chain(value).map(String::as_str).collect::<Vec<_>>().join(" - ")
                };
                Series {
                    name_ref: (name == heading).then_some((head, col)),
                    name,
                    values: rows.iter().map(|r| if let Ok(Scalar::Number(n)) = self.value(sheet, *r, col) { Some(n) } else { None }).collect(),
                    values_ref: ((first, col), (last, col)),
                    sizes: Vec::new(),
                    sizes_ref: None,
                }
            })
            .collect();
        let title = match series.as_slice() {
            _ if !c.title.is_empty() => c.title.clone(),
            [only] => only.name.clone(),
            _ => String::new(),
        };
        Some(ChartData {
            title,
            categories,
            x_values: None,
            categories_ref: (depth > 0 && plan.label_cols > 0).then(|| ((first, def.col), (last, def.col + plan.label_cols - 1))),
            series,
            sheet,
            hidden_series: Vec::new(),
            hidden_points: Vec::new(),
            first_point: 1,
            waterfall: None,
            boxes: None,
            error_bars: Vec::new(),
            tree: None,
            note: None,
            look: None,
            pivot: Some(PivotPoints { levels: if depth > 1 { levels } else { Vec::new() }, rows, rewritten: def.excel_items.is_none() }),
            theme: Vec::new(),
        })
    }

    /// 피벗 차트: a chart of a pivot table, beside it on its sheet.
    pub fn add_pivot_chart(&mut self, pivot: u32, kind: ChartKind) -> Result<Chart> {
        check_kind(kind)?;
        let def = self.pivots.iter().find(|p| p.id == pivot).cloned().ok_or_else(|| CellxError::Calc("피벗 테이블이 없습니다".into()))?;
        let whole = CellRange { r0: def.row, c0: def.col, r1: def.row + def.extent.0.max(1) - 1, c1: def.col + def.extent.1.max(1) - 1 };
        let mut chart = self.new_chart(def.sheet, kind, whole);
        chart.pivot = Some(pivot);
        let start = self.begin();
        self.charts.push(chart.clone());
        self.follow_pivot(&def);
        let id = chart.id;
        self.commit(start)?;
        Ok(self.charts.iter().find(|c| c.id == id).cloned().unwrap_or(chart))
    }

    /// The pivot a chart of this range would show: the one all its cells are in.
    pub(crate) fn pivot_of_range(&self, sheet: u32, range: CellRange) -> Option<u32> {
        let r = range.normalized();
        let pivot = self.pivot_at(sheet, r.r0, r.c0)?;
        (r.r1 < pivot.row + pivot.extent.0.max(1) && r.c1 < pivot.col + pivot.extent.1.max(1)).then_some(pivot.id)
    }

    /// A pivot chart being changed keeps its pivot and its cells. Says whether
    /// `chart` is one.
    pub(crate) fn keep_pivot(&self, chart: &mut Chart) -> Result<bool> {
        let old = self.charts.iter().find(|c| c.id == chart.id);
        chart.pivot = old.and_then(|c| self.chart_pivot(c)).map(|p| p.id);
        let (Some(old), true) = (old, chart.pivot.is_some()) else { return Ok(false) };
        for kind in chart.series_kinds.iter().flatten().chain([&chart.kind]) {
            check_kind(*kind)?;
        }
        chart.range = old.range.clone();
        chart.series_in_rows = old.series_in_rows;
        Ok(true)
    }

    /// The pivot was written: the ranges of its charts are its new cells.
    pub(crate) fn follow_pivot(&mut self, def: &PivotDef) {
        let Some(plan) = Plan::of(def) else { return };
        let a1 = range_a1(plan.range(def));
        let sheet = self.sheet_names().get(def.sheet as usize).cloned().unwrap_or_default();
        for c in self.charts.iter_mut().filter(|c| c.pivot == Some(def.id)) {
            c.range = if c.sheet == def.sheet { a1.clone() } else { format!("{}!{a1}", quote_sheet(&sheet)) };
            c.series_in_rows = false;
        }
    }

    /// Charts of pivots that are gone become ordinary charts of the last range.
    pub(crate) fn unlink_pivot_charts(&mut self) {
        let left: HashSet<u32> = self.pivots.iter().map(|p| p.id).collect();
        for c in &mut self.charts {
            c.pivot = c.pivot.filter(|p| left.contains(p));
        }
    }

    /// A sheet was copied: so are its pivot tables, and the charts of the copy
    /// show those.
    pub(crate) fn copy_pivots(&mut self, from: u32, to: u32) {
        let mut ids = HashMap::new();
        for mut def in self.pivots.iter().filter(|p| p.sheet == from).cloned().collect::<Vec<_>>() {
            ids.insert(def.id, self.next_object_id);
            def.id = self.next_object_id;
            self.next_object_id += 1;
            def.sheet = to;
            self.pivots.push(def);
        }
        for c in self.charts.iter_mut().filter(|c| c.sheet == to) {
            c.pivot = c.pivot.map(|p| ids.get(&p).copied().unwrap_or(p));
        }
        for def in self.pivots.iter().filter(|p| ids.values().any(|id| *id == p.id)).cloned().collect::<Vec<_>>() {
            self.follow_pivot(&def);
        }
    }

    /// Links a chart just read from a file.
    fn link_read_chart(&mut self, at: usize, pivot: u32) {
        let Some(def) = self.pivots.iter().find(|p| p.id == pivot).cloned() else { return };
        let kinds = &self.charts[at];
        if !kinds.kind.pivot_fed() || kinds.series_kinds.iter().flatten().any(|k| !k.pivot_fed()) {
            return;
        }
        self.charts[at].pivot = Some(pivot);
        self.follow_pivot(&def);
        // The file's part is of these cells, whatever its references look like.
        self.charts[at].rebase_original();
    }

    /// The charts of an xlsx file that name one of its pivot tables, given as
    /// (sheet, name, id).
    pub(crate) fn link_pivot_charts(&mut self, tables: &[(u32, String, u32)]) {
        let names = self.sheet_names();
        for at in 0..self.charts.len() {
            let Some(source) = self.charts[at].original.as_ref().and_then(|o| crate::chartkeep::pivot_source(&o.file.xml)) else { continue };
            let found = tables.iter().find(|(s, table, _)| names.get(*s as usize).is_some_and(|n| names_table(&source, n, table)));
            if let Some((_, _, id)) = found {
                self.link_read_chart(at, *id);
            }
        }
    }

    /// The links for a project file: pivots an xlsx file has only as cells
    /// cannot be named in its charts.
    pub(crate) fn pivot_chart_links(&self) -> Vec<PivotChartLink> {
        let mut counts: HashMap<u32, usize> = HashMap::new();
        let mut out = Vec::new();
        // Charts whose data cannot be found are not written.
        for c in self.charts.iter().filter(|c| self.resolve_chart(c).is_ok()) {
            let n = counts.entry(c.sheet).or_default();
            if let Some(p) = self.chart_pivot(c) {
                out.push(PivotChartLink { sheet: c.sheet, index: *n, pivot: p.id });
            }
            *n += 1;
        }
        out
    }

    /// After `set_pivots` of a project being opened.
    pub(crate) fn set_pivot_chart_links(&mut self, links: &[PivotChartLink]) {
        self.charts.iter_mut().for_each(|c| c.pivot = None);
        for link in links {
            let at = self.charts.iter().enumerate().filter(|(_, c)| c.sheet == link.sheet).nth(link.index).map(|(i, _)| i);
            if let Some(at) = at {
                self.link_read_chart(at, link.pivot);
            }
        }
    }
}

#[cfg(test)]
#[path = "pivotchart_tests.rs"]
mod tests;
