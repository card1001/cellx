//! Memos, charts, conditional formatting, paste special and pivot tables.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

pub use ironcalc_base::cf_types::{CfRuleInput, ConditionalFormattingView};
use ironcalc_base::types::{Comment, Style};
use serde::{Deserialize, Serialize};

use crate::data::quote_ident;
use crate::error::{CellxError, Result};
use crate::calcfield::PivotCalcField;
use crate::extras::{
    chart_data, default_series_in_rows, model_field, parse_model_field, parse_range, Aggregate, Anchor, Chart,
    ChartData, ChartKind, DateGroup, PivotDef, PivotFilter, PivotSource, PivotValue, ShowAs,
};
use crate::ooxml::{self, ChartXml, Marker, MemoXml, SheetParts, EMU_PER_PX};
use crate::refs::{self, column_name, Axis};
use crate::value::Scalar;
use crate::workbook::{quote_sheet, CellRange, RecalcStats, Workbook};

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Memo {
    pub row: i32,
    pub col: i32,
    pub text: String,
    pub author: String,
}

/// What "선택하여 붙여넣기" pastes.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
pub enum PasteWhat {
    All,
    Formulas,
    Values,
    Formats,
    ColumnWidths,
    AllExceptBorders,
    FormulasAndNumberFormats,
    ValuesAndNumberFormats,
    /// Notes and threaded comments.
    Comments,
    /// Data validation rules.
    Validation,
    /// 연결하여 붙여넣기: formulas that refer to the copied cells.
    Link,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
pub enum PasteOp {
    None,
    Add,
    Subtract,
    Multiply,
    Divide,
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct PasteSpecial {
    pub what: PasteWhat,
    pub op: PasteOp,
    pub skip_blanks: bool,
    pub transpose: bool,
}

fn parse_cell_ref(s: &str) -> Option<(i32, i32)> {
    let s = s.replace('$', "");
    let split = s.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = s.split_at(split);
    if letters.is_empty() {
        return None;
    }
    let mut col = 0i32;
    for ch in letters.chars() {
        if !ch.is_ascii_alphabetic() {
            return None;
        }
        col = col * 26 + (ch.to_ascii_uppercase() as i32 - 'A' as i32 + 1);
    }
    Some((digits.parse().ok()?, col))
}

/// New position of an index after inserting (`count` > 0) or deleting (`count` < 0) at `at`.
/// `None` when the index was deleted.
fn shift_index(v: i32, at: i32, count: i32) -> Option<i32> {
    if count > 0 {
        Some(if v >= at { v + count } else { v })
    } else if v >= at && v < at - count {
        None
    } else if v >= at - count {
        Some(v + count)
    } else {
        Some(v)
    }
}

pub(crate) fn range_a1(r: CellRange) -> String {
    let r = r.normalized();
    if r.r0 == r.r1 && r.c0 == r.c1 {
        format!("{}{}", column_name(r.c0), r.r0)
    } else {
        format!("{}{}:{}{}", column_name(r.c0), r.r0, column_name(r.c1), r.r1)
    }
}

/// How a value is typed back so that it stays the same value.
pub(crate) fn value_input(v: &Scalar) -> String {
    match v {
        Scalar::Empty => String::new(),
        Scalar::Number(n) => format!("{n}"),
        Scalar::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        Scalar::Error(e) => e.clone(),
        Scalar::Text(t) => {
            let upper = t.to_ascii_uppercase();
            let risky = t.starts_with(['=', '+', '-', '\'', '#'])
                || t.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '.')
                || upper == "TRUE"
                || upper == "FALSE"
                || t.ends_with('%');
            if risky {
                format!("'{t}")
            } else {
                t.clone()
            }
        }
    }
}

pub(crate) fn compare_keys(a: &Scalar, b: &Scalar) -> Ordering {
    let rank = |s: &Scalar| match s {
        Scalar::Number(_) => 0,
        Scalar::Text(_) => 1,
        Scalar::Bool(_) => 2,
        Scalar::Error(_) => 3,
        Scalar::Empty => 4,
    };
    match (a, b) {
        (Scalar::Number(x), Scalar::Number(y)) => x.partial_cmp(y).unwrap_or(Ordering::Equal),
        (Scalar::Text(x), Scalar::Text(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        (Scalar::Bool(x), Scalar::Bool(y)) => x.cmp(y),
        _ => rank(a).cmp(&rank(b)),
    }
}

pub(crate) fn key_text(s: &Scalar) -> String {
    match s {
        Scalar::Empty => "(비어 있음)".into(),
        Scalar::Text(t) => t.clone(),
        Scalar::Number(n) => format!("{n}"),
        Scalar::Bool(b) => if *b { "TRUE" } else { "FALSE" }.into(),
        Scalar::Error(e) => e.clone(),
    }
}

fn author_name() -> String {
    std::env::var("USERNAME").or_else(|_| std::env::var("USER")).unwrap_or_else(|_| "CellX".into())
}

impl Workbook {
    pub(crate) fn sheet_index(&self, name: Option<&str>, default: u32) -> Result<u32> {
        match name {
            None => Ok(default),
            Some(n) => self
                .sheet_names()
                .iter()
                .position(|s| s.eq_ignore_ascii_case(n))
                .map(|i| i as u32)
                .ok_or_else(|| CellxError::Calc(format!("시트를 찾을 수 없습니다: {n}"))),
        }
    }

    // ------------------------------------------------------------ keeping objects in step

    pub(crate) fn rename_in_objects(&mut self, old_prefix: &str, new_prefix: &str) {
        for c in &mut self.charts {
            c.rename_error_ranges(old_prefix, new_prefix);
            let old = old_prefix.trim_end_matches('!');
            let old = old.strip_prefix('\'').and_then(|o| o.strip_suffix('\'')).map_or(old.to_string(), |o| o.replace("''", "'"));
            c.follow_original(|r| crate::chartkeep::rename_sheet(r, &old, new_prefix));
            if c.range.starts_with(old_prefix) {
                c.range = c.range.replacen(old_prefix, new_prefix, 1);
            }
        }
        for p in &mut self.pictures {
            if let Some(link) = p.link.as_mut().filter(|l| l.starts_with(old_prefix)) {
                *link = link.replacen(old_prefix, new_prefix, 1);
            }
        }
        for g in &mut self.sparklines {
            for s in &mut g.items {
                if s.range.starts_with(old_prefix) {
                    s.range = s.range.replacen(old_prefix, new_prefix, 1);
                }
            }
        }
        for p in &mut self.pivots {
            if let PivotSource::Range { range } = &mut p.source {
                if range.starts_with(old_prefix) {
                    *range = range.replacen(old_prefix, new_prefix, 1);
                }
            }
        }
    }

    pub(crate) fn objects_after_sheet_delete(&mut self, sheet: u32) {
        self.watches_after_sheet_delete(sheet);
        self.ignored_errors_after_sheet_delete(sheet);
        self.threads.retain(|t| t.sheet != sheet);
        for t in &mut self.threads {
            if t.sheet > sheet {
                t.sheet -= 1;
            }
        }
        self.pictures.retain(|p| p.sheet != sheet);
        for p in &mut self.pictures {
            if p.sheet > sheet {
                p.sheet -= 1;
            }
        }
        self.data_tables.retain(|p| p.sheet != sheet);
        for p in &mut self.data_tables {
            if p.sheet > sheet {
                p.sheet -= 1;
            }
        }
        self.scenarios.retain(|p| p.sheet != sheet);
        for p in &mut self.scenarios {
            if p.sheet > sheet {
                p.sheet -= 1;
            }
        }
        self.solver_models.retain(|p| p.sheet != sheet);
        for p in &mut self.solver_models {
            if p.sheet > sheet {
                p.sheet -= 1;
            }
        }
        self.slicers.retain(|p| p.sheet != sheet);
        for p in &mut self.slicers {
            if p.sheet > sheet {
                p.sheet -= 1;
            }
        }
        self.sparklines.retain(|p| p.sheet != sheet);
        for p in &mut self.sparklines {
            if p.sheet > sheet {
                p.sheet -= 1;
            }
        }
        self.shapes.retain(|p| p.sheet != sheet);
        for p in &mut self.shapes {
            if p.sheet > sheet {
                p.sheet -= 1;
            }
        }
        self.charts.retain(|c| c.sheet != sheet);
        self.pivots.retain(|p| p.sheet != sheet);
        self.unlink_pivot_charts();
        self.filters.retain(|f| f.sheet != sheet);
        self.validations.retain(|v| v.sheet != sheet);
        for f in &mut self.filters {
            if f.sheet > sheet {
                f.sheet -= 1;
            }
        }
        for v in &mut self.validations {
            if v.sheet > sheet {
                v.sheet -= 1;
            }
        }
        for c in &mut self.charts {
            if c.sheet > sheet {
                c.sheet -= 1;
            }
        }
        for p in &mut self.pivots {
            if p.sheet > sheet {
                p.sheet -= 1;
            }
        }
    }

    /// Rows or columns were inserted or deleted: memos, chart ranges and positions,
    /// and pivot sources and positions follow, like cell references do.
    pub(crate) fn shift_objects(&mut self, sheet: u32, axis: Axis, at: i32, count: i32) {
        let names = self.sheet_names();
        let target = names.get(sheet as usize).cloned().unwrap_or_default();
        let shift_range = |range: &str, own: u32| -> String {
            let own = names.get(own as usize).cloned().unwrap_or_default();
            refs::shift_refs(&format!("={range}"), &own, &target, axis, at, count)
                .trim_start_matches('=')
                .to_string()
        };
        for p in &mut self.pictures {
            if let Some(link) = p.link.as_mut().filter(|l| l.as_str() != crate::linked_picture::BROKEN_LINK) {
                // Links name their sheet, so any sheet works as "own".
                let moved = shift_range(link, p.sheet);
                *link = if moved.contains("#REF!") { crate::linked_picture::BROKEN_LINK.into() } else { moved };
            }
            if p.sheet == sheet {
                let v = if axis == Axis::Row { &mut p.anchor.row } else { &mut p.anchor.col };
                *v = shift_index(*v, at, count).unwrap_or(at).max(1);
            }
        }
        self.shift_sparklines(sheet, axis, at, count);
        self.shift_solver_models(sheet, axis, at, count);
        self.shift_watches(sheet, axis, at, count);
        self.shift_ignored_errors(sheet, axis, at, count);
        let mv = |v: i32| shift_index(v, at, count);
        let row_axis = axis == Axis::Row;
        self.data_tables.retain_mut(|t| {
            if t.sheet != sheet {
                return true;
            }
            let (a, b) = if row_axis { (&mut t.range.r0, &mut t.range.r1) } else { (&mut t.range.c0, &mut t.range.c1) };
            match (mv(*a), mv(*b)) {
                (Some(x), Some(y)) => {
                    *a = x;
                    *b = y;
                }
                _ => return false,
            }
            for input in [&mut t.row_input, &mut t.col_input].into_iter().flatten() {
                let v = if row_axis { &mut input.0 } else { &mut input.1 };
                *v = mv(*v).unwrap_or(*v);
            }
            true
        });
        for s in self.scenarios.iter_mut().filter(|s| s.sheet == sheet) {
            s.cells.retain_mut(|(r, c, _)| {
                let v = if row_axis { r } else { c };
                match mv(*v) {
                    Some(x) => {
                        *v = x;
                        true
                    }
                    None => false,
                }
            });
        }
        for p in &mut self.slicers {
            if p.sheet == sheet {
                let v = if axis == Axis::Row { &mut p.anchor.row } else { &mut p.anchor.col };
                *v = shift_index(*v, at, count).unwrap_or(at).max(1);
            }
        }
        for p in &mut self.shapes {
            if p.sheet == sheet {
                let v = if axis == Axis::Row { &mut p.anchor.row } else { &mut p.anchor.col };
                *v = shift_index(*v, at, count).unwrap_or(at).max(1);
            }
        }
        for c in &mut self.charts {
            let range = shift_range(&c.range, c.sheet);
            let on = parse_range(&c.range).and_then(|(sheet, ..)| sheet).or_else(|| names.get(c.sheet as usize).cloned());
            // The points of a series in a column are rows.
            if c.series_in_rows == (axis == Axis::Column) && on.is_some_and(|n| n.eq_ignore_ascii_case(&target)) {
                c.shift_totals(&range, |v| shift_index(v, at, count));
            }
            c.range = range;
            let own = c.sheet;
            c.shift_error_ranges(|r| shift_range(r, own));
            c.follow_original(|r| shift_range(r, own));
            if c.sheet == sheet {
                let v = if axis == Axis::Row { &mut c.anchor.row } else { &mut c.anchor.col };
                *v = shift_index(*v, at, count).unwrap_or(at).max(1);
            }
        }
        for p in &mut self.pivots {
            if let PivotSource::Range { range } = &mut p.source {
                // Pivot sources name their sheet, so any sheet works as "own".
                *range = shift_range(range, p.sheet);
            }
            if p.sheet == sheet {
                let v = if axis == Axis::Row { &mut p.row } else { &mut p.col };
                *v = shift_index(*v, at, count).unwrap_or(at).max(1);
            }
        }
        for v in self.validations.iter_mut().filter(|v| v.sheet == sheet) {
            let parts: Vec<String> = v
                .range
                .split_whitespace()
                .map(|p| shift_range(p, sheet))
                .filter(|p| !p.contains("#REF!") && !p.is_empty())
                .collect();
            v.range = parts.join(" ");
        }
        self.validations.retain(|v| !v.range.is_empty());
        for f in self.filters.iter_mut().filter(|f| f.sheet == sheet) {
            let a1 = shift_range(&range_a1(f.range), sheet);
            match parse_range(&a1) {
                Some((_, r0, c0, r1, c1)) => {
                    let old_c0 = f.range.c0;
                    f.range = CellRange { r0, c0, r1, c1 };
                    if axis == Axis::Column {
                        let delta = c0 - old_c0;
                        for cf in &mut f.columns {
                            cf.col = shift_index(cf.col, at, count).unwrap_or(-1);
                        }
                        let _ = delta;
                        f.columns.retain(|cf| cf.col > 0);
                    }
                    f.sort = f.sort.take().and_then(|s| {
                        s.shifted(|col| if axis == Axis::Column { shift_index(col, at, count) } else { Some(col) })
                    });
                }
                None => f.columns.clear(),
            }
        }
        self.threads.retain_mut(|t| {
            if t.sheet != sheet {
                return true;
            }
            let v = if axis == Axis::Row { &mut t.row } else { &mut t.col };
            shift_index(*v, at, count).map(|to| *v = to).is_some()
        });
        if let Some(ws) = self.model_mut().workbook.worksheets.get_mut(sheet as usize) {
            let old = std::mem::take(&mut ws.comments);
            for mut c in old {
                let Some((r, col)) = parse_cell_ref(&c.cell_ref) else { continue };
                let moved = if axis == Axis::Row {
                    shift_index(r, at, count).map(|r| (r, col))
                } else {
                    shift_index(col, at, count).map(|col| (r, col))
                };
                if let Some((r, col)) = moved {
                    c.cell_ref = format!("{}{}", column_name(col), r);
                    ws.comments.push(c);
                }
            }
        }
    }

    // ------------------------------------------------------------ memos

    pub fn memos(&self, sheet: u32) -> Result<Vec<Memo>> {
        let ws = self.model().workbook.worksheet(sheet)?;
        Ok(ws
            .comments
            .iter()
            .filter_map(|c| {
                let (row, col) = parse_cell_ref(&c.cell_ref)?;
                Some(Memo { row, col, text: c.text.clone(), author: c.author_name.clone() })
            })
            .collect())
    }

    /// Adds, changes (`Some`) or deletes (`None`) the memo of a cell.
    pub fn set_memo(&mut self, sheet: u32, row: i32, col: i32, text: Option<&str>) -> Result<RecalcStats> {
        self.guard(sheet, CellRange { r0: row, c0: col, r1: row, c1: col }, crate::sheetopts::Guard::Objects)?;
        if text.is_some() && self.thread_at(sheet, row, col).is_some() {
            return Err(CellxError::Calc("댓글이 있는 셀에는 메모를 넣을 수 없습니다".into()));
        }
        let start = self.begin();
        let cell_ref = format!("{}{}", column_name(col), row);
        let author = author_name();
        let ws = self
            .model_mut()
            .workbook
            .worksheets
            .get_mut(sheet as usize)
            .ok_or_else(|| CellxError::Calc("시트가 없습니다".into()))?;
        let at = ws.comments.iter().position(|c| parse_cell_ref(&c.cell_ref) == Some((row, col)));
        match (text, at) {
            (Some(t), Some(i)) => ws.comments[i].text = t.to_string(),
            (Some(t), None) => ws.comments.push(Comment {
                text: t.to_string(),
                author_name: author,
                author_id: None,
                cell_ref,
            }),
            (None, Some(i)) => {
                ws.comments.remove(i);
            }
            (None, None) => {}
        }
        self.commit(start)
    }

    /// Deletes the memos and comments inside a range.
    pub fn clear_memos(&mut self, sheet: u32, range: CellRange) -> Result<RecalcStats> {
        self.guard(sheet, range, crate::sheetopts::Guard::Objects)?;
        let start = self.begin();
        self.threads.retain(|t| !(t.sheet == sheet && range.contains(t.row, t.col)));
        if let Some(ws) = self.model_mut().workbook.worksheets.get_mut(sheet as usize) {
            ws.comments
                .retain(|c| !parse_cell_ref(&c.cell_ref).is_some_and(|(r, col)| range.contains(r, col)));
        }
        self.commit(start)
    }

    // ------------------------------------------------------------ charts

    pub fn charts(&self, sheet: u32) -> Vec<Chart> {
        self.charts.iter().filter(|c| c.sheet == sheet).cloned().collect()
    }

    /// A chart of a range with Excel's defaults, not yet in the workbook.
    pub(crate) fn new_chart(&mut self, sheet: u32, kind: ChartKind, range: CellRange) -> Chart {
        let r = range.normalized();
        let series_in_rows = match kind.stock_series() {
            Some(n) => crate::stockfunnel::series_in_rows(r, n),
            // The last column of a treemap holds the values, the ones before it the labels.
            None => kind != ChartKind::Treemap && default_series_in_rows(r.r0, r.c0, r.r1, r.c1),
        };
        let id = self.next_object_id;
        self.next_object_id += 1;
        Chart {
            id,
            sheet,
            kind,
            title: String::new(),
            range: range_a1(r),
            series_in_rows,
            // One series named in the title needs no legend.
            legend: !matches!(kind, ChartKind::Histogram | ChartKind::BoxPlot | ChartKind::Funnel | ChartKind::Treemap),
            trendline: false,
            series_kinds: Vec::new(),
            secondary_axis_series: Vec::new(),
            secondary_axis_min: None,
            secondary_axis_max: None,
            show_hidden: false,
            grouping: Default::default(),
            data_labels: false,
            category_axis_title: String::new(),
            value_axis_title: String::new(),
            bins: Default::default(),
            totals: Vec::new(),
            waterfall_colors: Default::default(),
            quartile_inclusive: false,
            error_bars: Vec::new(),
            pivot: None,
            format: None,
            anchor: Anchor { row: r.r0, col: r.c1 + 2, dx: 0.0, dy: 0.0, width: 480.0, height: 288.0, no_print: false },
            original: None,
        }
    }

    /// Inserts a chart of `range` next to it (삽입 → 차트), 480×288 px like Excel's default.
    /// Cells of a pivot table give a pivot chart.
    pub fn add_chart(&mut self, sheet: u32, kind: ChartKind, range: CellRange) -> Result<Chart> {
        if let Some(pivot) = self.pivot_of_range(sheet, range) {
            return self.add_pivot_chart(pivot, kind);
        }
        let chart = self.new_chart(sheet, kind, range);
        if kind.stock() || kind == ChartKind::Treemap {
            crate::stockfunnel::check_series(kind, &self.resolve_chart(&chart)?)?;
        }
        let start = self.begin();
        self.charts.push(chart.clone());
        self.commit(start)?;
        Ok(chart)
    }

    pub fn update_chart(&mut self, mut chart: Chart) -> Result<()> {
        let of_pivot = self.keep_pivot(&mut chart)?;
        if parse_range(&chart.range).is_none() {
            return Err(CellxError::Calc(format!("데이터 범위가 올바르지 않습니다: {}", chart.range)));
        }
        // The file's own chart part stays with it (the frontend does not see it).
        if let Some(old) = self.charts.iter().find(|c| c.id == chart.id && c.original.is_some()) {
            chart.original = old.original.clone();
        }
        let resolved = self.resolve_chart(&chart)?;
        // Settings of series a pivot does not show now wait for them to return.
        let series = if of_pivot { usize::MAX } else { resolved.series.len() };
        if chart.series_kinds.len() > series {
            return Err(CellxError::Calc("계열별 차트 설정 개수가 데이터 계열 수보다 많습니다".into()));
        }
        let mut seen = std::collections::HashSet::new();
        if chart.secondary_axis_series.iter().any(|i| *i >= series || !seen.insert(*i)) {
            return Err(CellxError::Calc("보조축 계열 인덱스가 올바르지 않거나 중복되었습니다".into()));
        }
        crate::chartkinds::check(&chart)?;
        // There is only a file's formatting to take away.
        if let Some(f) = chart.format.as_mut().filter(|_| chart.original.is_none()) {
            f.reset = false;
        }
        chart.format = chart.format.take().filter(|f| *f != Default::default());
        if let Some(f) = &chart.format {
            f.check()?;
            if let Some(look) = self.chart_look(&chart, &resolved) {
                crate::chartkeep::format::check_scales(&look)?;
            }
        }
        // A change to a stock chart of the wrong shape is refused; data that
        // lost a column later is told about instead (`ChartData::note`).
        if self.charts.iter().any(|c| c.id == chart.id && (c.kind, &c.range, c.series_in_rows) != (chart.kind, &chart.range, chart.series_in_rows)) {
            crate::stockfunnel::check_series(chart.kind, &resolved)?;
        }
        self.check_error_bars(&mut chart, series)?;
        let has_combo = chart.series_kinds.iter().flatten().any(|kind| *kind != chart.kind);
        if has_combo {
            let supported = |kind: ChartKind| matches!(kind, ChartKind::Column | ChartKind::Line | ChartKind::Area);
            if !supported(chart.kind) || chart.series_kinds.iter().flatten().any(|kind| !supported(*kind)) {
                return Err(CellxError::Calc("복합 차트는 세로 막대형, 꺾은선형, 영역형만 조합할 수 있습니다".into()));
            }
        }
        if !chart.secondary_axis_series.is_empty() && matches!(chart.kind, ChartKind::Pie | ChartKind::Doughnut | ChartKind::Scatter | ChartKind::Bar | ChartKind::Radar | ChartKind::Histogram | ChartKind::Waterfall | ChartKind::Bubble | ChartKind::BoxPlot | ChartKind::StockHlc | ChartKind::StockOhlc | ChartKind::StockVhlc | ChartKind::StockVohlc | ChartKind::Funnel | ChartKind::Treemap) {
            return Err(CellxError::Calc("현재 차트 종류에서는 보조축을 사용할 수 없습니다".into()));
        }
        if chart.secondary_axis_min.is_some_and(|v| !v.is_finite())
            || chart.secondary_axis_max.is_some_and(|v| !v.is_finite())
            || matches!((chart.secondary_axis_min, chart.secondary_axis_max), (Some(min), Some(max)) if min >= max)
        {
            return Err(CellxError::Calc("보조축 범위가 올바르지 않습니다".into()));
        }
        let start = self.begin();
        match self.charts.iter_mut().find(|c| c.id == chart.id) {
            Some(c) => *c = chart,
            None => return Err(CellxError::Calc("차트가 없습니다".into())),
        }
        self.commit(start)?;
        Ok(())
    }

    pub fn delete_chart(&mut self, id: u32) -> Result<()> {
        let start = self.begin();
        self.charts.retain(|c| c.id != id);
        self.commit(start)?;
        Ok(())
    }

    pub fn chart_data(&self, id: u32) -> Result<ChartData> {
        let c = self
            .charts
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| CellxError::Calc("차트가 없습니다".into()))?;
        let mut data = self.drawn_chart(c)?;
        data.theme = crate::chartkeep::format::theme_palette(&self.model().workbook.theme);
        Ok(data)
    }

    /// The formatting to draw: the file's, with what the user set on top.
    fn chart_look(&self, c: &Chart, data: &ChartData) -> Option<crate::chartkeep::ChartLook> {
        let of_file = c.original.as_ref().and_then(|o| o.look(c, data));
        match &c.format {
            Some(f) => f.over(of_file, c, data.series.len(), &self.model().workbook.theme),
            None => of_file,
        }
    }

    /// The data of a chart with hidden cells marked, and bins or bars worked out.
    fn drawn_chart(&self, c: &Chart) -> Result<ChartData> {
        let mut data = self.resolve_chart(c)?;
        if c.kind == ChartKind::Treemap {
            data.look = self.chart_look(c, &data);
            return Ok(data);
        }
        if !c.show_hidden {
            let (m, sheet) = (self.model(), data.sheet);
            data.mark_hidden(
                c.series_in_rows,
                |r| m.is_row_hidden(sheet, r).unwrap_or(false),
                |col| m.is_column_hidden(sheet, col).unwrap_or(false),
            );
            if let Some(p) = &data.pivot {
                data.hidden_points = (0..p.rows.len()).filter(|i| m.is_row_hidden(sheet, p.rows[*i]).unwrap_or(false)).collect();
            }
        }
        let mut data = crate::chartkinds::derive(c, data);
        data.look = self.chart_look(c, &data);
        if let Some(o) = &c.original {
            if let Some((sheet, row, col)) = o.title_cell(c) {
                if let Ok(sheet) = self.sheet_index(Some(&sheet), c.sheet) {
                    data.title = self.model().get_formatted_cell_value(sheet, row, col).unwrap_or_default();
                }
            }
        }
        if c.kind.stock() {
            data.note = crate::stockfunnel::stock_note(c.kind, &data).map(String::from);
        }
        if !c.kind.derived() {
            data.error_bars = self.drawn_error_bars(c, &data);
        }
        Ok(data)
    }

    /// Runs `f` with the cells of the workbook.
    fn with_cells<T>(&self, c: &Chart, f: impl FnOnce(&crate::chartkeep::Cells) -> T) -> T {
        let used = std::cell::RefCell::new(std::collections::HashMap::new());
        f(&crate::chartkeep::Cells {
            sheet: &|name| self.sheet_index(Some(name), c.sheet).ok(),
            value: &|s, r, col| self.value(s, r, col).unwrap_or(Scalar::Empty),
            text: &|s, r, col| self.model().get_formatted_cell_value(s, r, col).unwrap_or_default(),
            used: &|s| *used.borrow_mut().entry(s).or_insert_with(|| self.dimensions(s).unwrap_or((1, 1))),
        })
    }

    pub(crate) fn resolve_chart(&self, c: &Chart) -> Result<ChartData> {
        if let Some(data) = self.pivot_chart_data(c) {
            return Ok(data);
        }
        // A treemap reads its range its own way, and keeps nothing of a file's chart.
        if c.kind == ChartKind::Treemap {
            return self.treemap_data(c);
        }
        if let Some(data) = c.original.as_ref().and_then(|o| self.with_cells(c, |cells| o.data(c, cells))) {
            return Ok(data);
        }
        let (sheet_name, r0, c0, r1, c1) =
            parse_range(&c.range).ok_or_else(|| CellxError::Calc(format!("데이터 범위가 올바르지 않습니다: {}", c.range)))?;
        let sheet = self.sheet_index(sheet_name.as_deref(), c.sheet)?;
        // Whole columns/rows: keep to the used part.
        let (last_row, last_col) = self.dimensions(sheet)?;
        let (r1, c1) = (r1.min(last_row.max(r0)), c1.min(last_col.max(c0)));
        let m = self.model();
        Ok(chart_data(
            c.kind,
            &c.title,
            sheet,
            (r0, c0, r1, c1),
            c.series_in_rows,
            c.original.as_ref().map_or((false, false), |o| o.headers(c)),
            |r, col| self.value(sheet, r, col).unwrap_or(Scalar::Empty),
            |r, col| m.get_formatted_cell_value(sheet, r, col).unwrap_or_default(),
        ))
    }

    pub(crate) fn col_px(&self, sheet: u32, col: i32) -> f64 {
        self.model().get_column_width(sheet, col).unwrap_or(72.0)
    }

    pub(crate) fn row_px(&self, sheet: u32, row: i32) -> f64 {
        self.model().get_row_height(sheet, row).unwrap_or(22.0)
    }

    pub(crate) fn to_marker(&self, sheet: u32, a: &Anchor) -> (Marker, Marker) {
        let from = Marker {
            col: a.col - 1,
            col_off: (a.dx * EMU_PER_PX) as i64,
            row: a.row - 1,
            row_off: (a.dy * EMU_PER_PX) as i64,
        };
        let mut rest = a.dx + a.width;
        let mut c = a.col;
        while c < refs::LAST_COL && rest >= self.col_px(sheet, c) {
            rest -= self.col_px(sheet, c);
            c += 1;
        }
        let mut rest_y = a.dy + a.height;
        let mut r = a.row;
        while r < refs::LAST_ROW && rest_y >= self.row_px(sheet, r) {
            rest_y -= self.row_px(sheet, r);
            r += 1;
        }
        let to = Marker {
            col: c - 1,
            col_off: (rest * EMU_PER_PX) as i64,
            row: r - 1,
            row_off: (rest_y * EMU_PER_PX) as i64,
        };
        (from, to)
    }

    /// Memos and charts of every sheet, for the xlsx writer.
    pub(crate) fn sheet_parts(&self) -> Vec<SheetParts> {
        let names = self.sheet_names();
        let mut parts: Vec<SheetParts> = (0..names.len()).map(|_| SheetParts::default()).collect();
        for (i, p) in parts.iter_mut().enumerate() {
            p.ignored_errors = self.ignored_errors_xml(i as u32);
            if let Ok(memos) = self.memos(i as u32) {
                p.memos = memos
                    .into_iter()
                    .map(|m| MemoXml { row: m.row, col: m.col, text: m.text, author: m.author, uid: None })
                    .collect();
            }
        }
        for (i, p) in parts.iter_mut().enumerate() {
            let sheet = i as u32;
            // A comment also goes out as the note Excel writes for older
            // versions, in place of any note on its cell.
            p.threads = self.thread_part(sheet);
            for (row, col, id, text) in self.thread_placeholders(sheet) {
                p.memos.retain(|m| (m.row, m.col) != (row, col));
                p.memos.push(MemoXml { row, col, text, author: format!("tc={id}"), uid: Some(id) });
            }
            let outline = self.outline(sheet);
            p.outline_rows = outline.rows;
            p.outline_cols = outline.cols;
            if let Ok(ws) = self.model().workbook.worksheet(sheet) {
                p.hidden_rows = ws.rows.iter().filter(|r| r.hidden).map(|r| r.r).collect();
                p.cols = ws.cols.clone();
            }
            p.protection = self.protections.iter().find(|x| x.sheet == sheet).cloned();
            p.unlocked = self.unlocked.iter().filter(|(s, _)| *s == sheet).map(|(_, r)| *r).collect();
            p.page = self.page_setups.iter().find(|x| x.sheet == sheet).cloned();
            p.view = Some(self.page_view(sheet)).filter(|v| *v != Default::default());
            p.tab_color = self
                .model()
                .workbook
                .worksheet(sheet)
                .ok()
                .map(|w| w.color.clone())
                .filter(|c| *c != ironcalc_base::types::Color::None);
            let filter = self.filters.iter().find(|f| f.sheet == sheet).cloned();
            let names = self.sheet_names();
            let mut tables: Vec<ironcalc_base::types::Table> =
                self.model().workbook.tables.values().filter(|t| names.get(i) == Some(&t.sheet_name)).cloned().collect();
            tables.sort_by(|a, b| a.name.cmp(&b.name));
            let mut claimed = false;
            for t in tables {
                // A filter over the table's data belongs to the table in xlsx.
                let owns = filter.as_ref().is_some_and(|f| {
                    parse_range(&t.reference).is_some_and(|(_, r0, c0, _, c1)| f.range.r0 == r0 && f.range.c0 == c0 && f.range.c1 == c1)
                });
                claimed |= owns;
                p.tables.push(ooxml::TableXml { table: t, filter: if owns { filter.clone() } else { None } });
            }
            if !claimed {
                p.filter = filter;
            }
        }
        for v in &self.validations {
            if let Some(p) = parts.get_mut(v.sheet as usize) {
                p.validations.push(v.clone());
            }
        }
        for (sheet, pic) in self.picture_parts() {
            if let Some(p) = parts.get_mut(sheet as usize) {
                p.pictures.push(pic);
            }
        }
        for (i, p) in parts.iter_mut().enumerate() {
            p.ext = self.sparkline_ext(i as u32);
            p.scenarios = self.scenarios_xml(i as u32);
            p.data_tables = self.data_table_formulas(i as u32);
            p.views = self.custom_sheet_views_xml(i as u32);
        }
        let pivot_xml = self.pivot_parts();
        for x in &pivot_xml {
            let k = (x.cache_id - crate::pivotxml::CACHE_ID_BASE) as usize;
            if let Some(p) = parts.get_mut(x.sheet as usize) {
                p.pivots.push((k, x.table.clone()));
            }
        }
        for (sheet, x) in self.slicer_parts(&pivot_xml) {
            if let Some(p) = parts.get_mut(sheet as usize) {
                p.slicers.push(x);
            }
        }
        for (sheet, shape) in self.shape_parts() {
            if let Some(p) = parts.get_mut(sheet as usize) {
                p.shapes.push(shape);
            }
        }
        // A treemap has no chart part an xlsx file could hold.
        for c in self.charts.iter().filter(|c| c.kind != ChartKind::Treemap) {
            let resolved = if c.kind.derived() { self.drawn_chart(c) } else { self.resolve_chart(c) };
            let Ok(data) = resolved else { continue };
            let Some(p) = parts.get_mut(c.sheet as usize) else { continue };
            let (from, to) = self.to_marker(c.sheet, &c.anchor);
            let mut xml = ChartXml {
                original: None,
                no_print: c.anchor.no_print,
                trendline: c.trendline,
                kind: c.kind,
                format: c.format.clone(),
                series_kinds: c.series_kinds.clone(),
                secondary_axis_series: c.secondary_axis_series.clone(),
                secondary_axis_min: c.secondary_axis_min,
                secondary_axis_max: c.secondary_axis_max,
                show_hidden: c.show_hidden,
                grouping: c.grouping,
                data_labels: c.data_labels,
                category_axis_title: c.category_axis_title.clone(),
                value_axis_title: c.value_axis_title.clone(),
                error_bars: if c.kind.derived() { Vec::new() } else { self.error_bar_parts(c, &data) },
                source: crate::chartkinds::ChartSource::of(c),
                legend: c.legend,
                pivot_source: c.pivot.and_then(|id| pivot_xml.iter().find(|x| x.id == id)).and_then(|x| Some(format!("{}!{}", names.get(x.sheet as usize)?, x.name))),
                data_sheet: names.get(data.sheet as usize).cloned().unwrap_or_default(),
                data,
                from,
                to,
            };
            if let Some(o) = &c.original {
                let part = self.with_cells(c, |cells| crate::chartkeep::patched(c, o, &xml, cells));
                xml.original = part.map(|part| (crate::chartkeep::set_pivot_source(part, xml.pivot_source.as_deref()), o.file.clone()));
            }
            p.charts.push(xml);
        }
        parts
    }

    /// Objects IronCalc does not read from xlsx: charts, AutoFilter, data validation.
    pub(crate) fn import_extras(&mut self, xlsx: &[u8]) {
        self.import_threads(xlsx);
        self.import_charts(xlsx);
        self.import_pictures(xlsx);
        self.import_shapes(xlsx);
        self.import_whatif(xlsx);
        self.import_book(xlsx);
        self.import_hidden_names(xlsx);
        self.external_links = ooxml::read_external_links(xlsx);
        self.power_query_parts = crate::powerquery::read_power_query_parts(xlsx);
        self.model_mut().external_books = std::sync::Arc::new(ooxml::external_books(&self.external_links));
        let pivot_names = self.import_pivot_tables(xlsx);
        self.link_pivot_charts(&pivot_names);
        self.import_slicers(xlsx, &pivot_names);
        self.import_sparklines(&ooxml::sheet_xmls(xlsx, "sparklineGroup"));
        self.import_ignored_errors(&ooxml::sheet_xmls(xlsx, "ignoredError"));
        // CellX writes these names itself on save.
        self.model_mut()
            .workbook
            .defined_names
            .retain(|d| {
                !d.name.eq_ignore_ascii_case("_xlnm._FilterDatabase")
                    && !d.name.eq_ignore_ascii_case("_xlnm.Print_Titles")
                    && !d.name.eq_ignore_ascii_case("_xlnm.Print_Area")
                    && crate::book::wvu_name(&d.name).is_none()
            });
        for o in ooxml::read_sheet_options(xlsx) {
            let sheet = o.sheet as u32;
            for (r, l) in o.outline_rows {
                self.outline_rows.insert((sheet, r), l);
            }
            for (c, l) in o.outline_cols {
                self.outline_cols.insert((sheet, c), l);
            }
            if let Some(p) = o.protection {
                self.protections.push(p);
            }
            self.unlocked.extend(o.unlocked.into_iter().map(|r| (sheet, r)));
            if let Some(p) = o.page {
                self.page_setups.push(p);
            }
            if let Some(v) = o.view {
                self.set_page_view(sheet, v);
            }
        }
        // IronCalc reads table parts without their style, filter and totals settings.
        let meta = ooxml::read_table_meta(xlsx);
        for t in self.model_mut().workbook.tables.values_mut() {
            if let Some(m) = meta.get(&t.name) {
                t.style_info = m.style.clone();
                t.has_filters = m.has_filters;
                for (c, (label, func)) in t.columns.iter_mut().zip(m.totals.iter()) {
                    c.totals_row_label = label.clone();
                    c.totals_row_function = func.clone();
                }
            }
        }
        // Table filters (inside the table part) become the sheet's AutoFilter.
        let names = self.sheet_names();
        let tables: Vec<ironcalc_base::types::Table> = self.model().workbook.tables.values().cloned().collect();
        for t in tables {
            let Some(sheet) = names.iter().position(|n| *n == t.sheet_name).map(|i| i as u32) else { continue };
            if !t.has_filters || self.filters.iter().any(|f| f.sheet == sheet) {
                continue;
            }
            if let Some((_, r0, c0, r1, c1)) = parse_range(&t.reference) {
                let range = CellRange { r0, c0, r1: r1 - t.totals_row_count as i32, c1 };
                let (columns, sort) = ooxml::read_table_filter(xlsx, &t.name).map(|f| (f.columns, f.sort)).unwrap_or_default();
                self.filters.push(crate::datatools::AutoFilter { sheet, range, columns, sort });
            }
        }
        self.model_mut().refresh_parser_tables();
        for (_, filter, validations) in ooxml::read_sheet_rules(xlsx) {
            if let Some(f) = filter {
                self.filters.retain(|x| x.sheet != f.sheet);
                self.filters.push(f);
            }
            self.validations.extend(validations.into_iter().filter(|v| v.kind != crate::datatools::ValidationKind::Any));
        }
        self.resolve_color_filters(xlsx);
    }

    /// Charts read from an xlsx become CellX charts over the same cells.
    pub(crate) fn import_charts(&mut self, xlsx: &[u8]) {
        let names = self.sheet_names();
        let theme = self.model().workbook.theme.clone();
        for ic in ooxml::read_charts(xlsx) {
            let sheet = ic.sheet as u32;
            let mut sheet_name: Option<String> = None;
            let mut bounds: Option<(i32, i32, i32, i32)> = None;
            let mut rows_wise = false;
            for (i, f) in ic.values.iter().chain(ic.categories.iter()).chain(ic.names.iter()).chain(ic.sizes.iter()).enumerate() {
                let Some((sn, r0, c0, r1, c1)) = parse_range(f) else { continue };
                if i == 0 {
                    rows_wise = r0 == r1 && c1 > c0;
                    sheet_name = sn.clone();
                }
                // Also of a list of ranges, `(Sheet1!$A$2:$A$3,Sheet1!$A$5)`.
                let (r1, c1) = refs::ref_spans(&format!("={f}")).iter().fold((r1, c1), |(r, c), s| (r.max(s.r1), c.max(s.c1)));
                bounds = Some(match bounds {
                    None => (r0, c0, r1, c1),
                    Some((a, b, c, d)) => (a.min(r0), b.min(c0), c.max(r1), d.max(c1)),
                });
            }
            let Some((r0, c0, r1, c1)) = bounds.or(ic.source.is_some().then_some((1, 1, 1, 1))) else { continue };
            let own = names.get(ic.sheet).cloned().unwrap_or_default();
            let a1 = range_a1(CellRange { r0, c0, r1, c1 });
            let range = match &sheet_name {
                Some(n) if !n.eq_ignore_ascii_case(&own) => format!("{}!{a1}", quote_sheet(n)),
                _ => a1,
            };
            let stand_in = ic.source.as_ref().is_some_and(|s| s.kind.stock());
            // A histogram or waterfall CellX saved says itself what it is made from.
            let (range, rows_wise, bins, totals, waterfall_colors, quartile_inclusive, format) = match ic.source {
                Some(s) => (s.range, s.series_in_rows, s.bins, s.totals, s.waterfall_colors, s.quartile_inclusive, s.format),
                None => (range, rows_wise, Default::default(), Vec::new(), Default::default(), false, None),
            };
            let dx = ic.from.col_off as f64 / EMU_PER_PX;
            let dy = ic.from.row_off as f64 / EMU_PER_PX;
            let (width, height) = match (ic.ext, ic.to) {
                (Some((cx, cy)), _) if cx > 0 => (cx as f64 / EMU_PER_PX, cy as f64 / EMU_PER_PX),
                (_, Some(to)) => {
                    let w: f64 = ((ic.from.col + 1)..=to.col).map(|c| self.col_px(sheet, c)).sum::<f64>() - dx
                        + to.col_off as f64 / EMU_PER_PX;
                    let h: f64 = ((ic.from.row + 1)..=to.row).map(|r| self.row_px(sheet, r)).sum::<f64>() - dy
                        + to.row_off as f64 / EMU_PER_PX;
                    (w, h)
                }
                _ => (480.0, 288.0),
            };
            let id = self.next_object_id;
            self.next_object_id += 1;
            let mut chart = Chart {
                id,
                sheet,
                kind: ic.kind,
                title: ic.title,
                range,
                series_in_rows: rows_wise,
                legend: ic.legend,
                trendline: ic.trendline,
                series_kinds: ic.series_kinds,
                secondary_axis_series: ic.secondary_axis_series,
                secondary_axis_min: ic.secondary_axis_min,
                secondary_axis_max: ic.secondary_axis_max,
                show_hidden: ic.show_hidden,
                grouping: ic.grouping,
                data_labels: ic.data_labels,
                category_axis_title: ic.category_axis_title,
                value_axis_title: ic.value_axis_title,
                bins,
                totals,
                waterfall_colors,
                quartile_inclusive,
                error_bars: if ic.kind.derived() {
                    Vec::new()
                } else {
                    ic.error_bars.into_iter().map(|mut b| {
                        b.plus = crate::errorbars::local_range(&b.plus, &own);
                        b.minus = crate::errorbars::local_range(&b.minus, &own);
                        b
                    }).collect()
                },
                anchor: Anchor {
                    row: ic.from.row + 1,
                    col: ic.from.col + 1,
                    dx,
                    dy,
                    width: width.max(60.0),
                    height: height.max(40.0),
                    no_print: ic.no_print,
                },
                pivot: None,
                format,
                original: None,
            };
            // A stock chart saved as a line chart, its columns not being those of a
            // stock chart, is written anew once they are.
            if let Some(xml) = ic.raw.filter(|_| !stand_in) {
                chart.original = crate::chartkeep::keep(&chart, xml, ic.parts, ic.frame, &theme);
            }
            self.charts.push(chart);
        }
    }

    // ------------------------------------------------------------ conditional formatting

    pub fn conditional_formats(&self, sheet: u32) -> Result<Vec<ConditionalFormattingView>> {
        Ok(self.um.get_conditional_formatting_list(sheet)?)
    }

    pub fn add_conditional_format(&mut self, sheet: u32, range: CellRange, rule: CfRuleInput) -> Result<RecalcStats> {
        self.guard(sheet, range, crate::sheetopts::Guard::FormatCells)?;
        let start = self.begin();
        self.um.add_conditional_formatting(sheet, &range_a1(range), rule)?;
        self.commit(start)
    }

    pub fn delete_conditional_format(&mut self, sheet: u32, index: u32) -> Result<RecalcStats> {
        let start = self.begin();
        self.um.delete_conditional_formatting(sheet, index)?;
        self.commit(start)
    }

    /// 규칙 지우기: rules that lie inside `range` (or the whole sheet when `None`).
    pub fn clear_conditional_formats(&mut self, sheet: u32, range: Option<CellRange>) -> Result<RecalcStats> {
        let start = self.begin();
        let mut doomed: Vec<usize> = self
            .um
            .get_conditional_formatting_list(sheet)?
            .into_iter()
            .filter(|v| match range {
                None => true,
                Some(sel) => v.range.split_whitespace().all(|part| {
                    parse_range(part).is_some_and(|(_, r0, c0, r1, c1)| sel.contains(r0, c0) && sel.contains(r1, c1))
                }),
            })
            .map(|v| v.index)
            .collect();
        doomed.sort_unstable_by(|a, b| b.cmp(a));
        for i in doomed {
            self.um.delete_conditional_formatting(sheet, i as u32)?;
        }
        self.commit(start)
    }

    // ------------------------------------------------------------ paste special

    /// 선택하여 붙여넣기 of what was last copied in CellX.
    pub fn paste_special(&mut self, sheet: u32, at_row: i32, at_col: i32, opts: PasteSpecial) -> Result<RecalcStats> {
        if self.multi_clipboard.is_some() {
            return self.paste_multi(sheet, at_row, at_col, opts);
        }
        let stored = self
            .clipboard
            .take()
            .ok_or_else(|| CellxError::Calc("먼저 셀을 복사하세요".into()))?;
        let result = self.paste_special_from(&stored, sheet, at_row, at_col, opts);
        if !stored.cut {
            self.clipboard = Some(stored);
        }
        result
    }

    fn paste_special_from(
        &mut self,
        stored: &crate::workbook::StoredClipboard,
        sheet: u32,
        at_row: i32,
        at_col: i32,
        opts: PasteSpecial,
    ) -> Result<RecalcStats> {
        let (sr0, sc0, sr1, sc1) = stored.clip.range();
        let src_sheet = stored.clip.sheet();
        let data = stored.clip.data();
        if matches!(opts.what, PasteWhat::Link | PasteWhat::Comments | PasteWhat::Validation) {
            let src = CellRange { r0: sr0, c0: sc0, r1: sr1, c1: sc1 };
            return self.paste_part(src_sheet, src, stored.cut, sheet, (at_row, at_col), opts);
        }
        let (h, w) = (sr1 - sr0 + 1, sc1 - sc0 + 1);
        let place = |dr: i32, dc: i32| if opts.transpose { (at_row + dc, at_col + dr) } else { (at_row + dr, at_col + dc) };
        let (th, tw) = if opts.transpose { (w, h) } else { (h, w) };
        let target = CellRange { r0: at_row, c0: at_col, r1: at_row + th - 1, c1: at_col + tw - 1 };

        struct Src {
            dr: i32,
            dc: i32,
            text: String,
            value: Scalar,
            style: Option<Style>,
            rich: Option<i32>,
        }
        let mut cells = Vec::new();
        for r in sr0..=sr1 {
            for c in sc0..=sc1 {
                let (dr, dc) = (r - sr0, c - sc0);
                let cell = data.get(&r).and_then(|m| m.get(&c));
                let text = stored
                    .bridges
                    .iter()
                    .find(|(br, bc, _)| *br == dr && *bc == dc)
                    .map(|(_, _, f)| f.clone())
                    .or_else(|| cell.map(|c| c.text().to_string()))
                    .unwrap_or_default();
                cells.push(Src {
                    dr,
                    dc,
                    value: self.value(src_sheet, r, c).unwrap_or(Scalar::Empty),
                    style: cell.map(|c| c.style().clone()),
                    rich: cell.and_then(|c| c.rich()),
                    text,
                });
            }
        }

        let start = self.begin();
        if opts.what == PasteWhat::ColumnWidths {
            for c in sc0..=sc1 {
                let px = self.col_px(src_sheet, c);
                let tc = at_col + (c - sc0);
                self.um.set_columns_width(sheet, tc, tc, px)?;
            }
            return self.commit(start);
        }
        let values = matches!(opts.what, PasteWhat::Values | PasteWhat::ValuesAndNumberFormats);
        let number_formats = matches!(opts.what, PasteWhat::FormulasAndNumberFormats | PasteWhat::ValuesAndNumberFormats);
        let contents = values || matches!(opts.what, PasteWhat::All | PasteWhat::AllExceptBorders | PasteWhat::Formulas | PasteWhat::FormulasAndNumberFormats);
        let formats = number_formats || matches!(opts.what, PasteWhat::All | PasteWhat::AllExceptBorders | PasteWhat::Formats);
        if contents {
            for s in &cells {
                let blank = s.text.is_empty();
                if blank && (opts.skip_blanks || opts.op != PasteOp::None) {
                    continue;
                }
                let (tr, tc) = place(s.dr, s.dc);
                let src_r = sr0 + s.dr;
                let src_c = sc0 + s.dc;
                let mut input = if values {
                    value_input(&s.value)
                } else if s.text.starts_with('=') && opts.transpose {
                    refs::transpose_refs(&s.text, (src_r, src_c), (tr, tc))
                } else if s.text.starts_with('=') {
                    refs::offset_refs(&s.text, tr - src_r, tc - src_c)
                } else {
                    s.text.clone()
                };
                if opts.op != PasteOp::None {
                    let sym = match opts.op {
                        PasteOp::Add => "+",
                        PasteOp::Subtract => "-",
                        PasteOp::Multiply => "*",
                        PasteOp::Divide => "/",
                        PasteOp::None => unreachable!(),
                    };
                    let old = self.input(sheet, tr, tc)?;
                    let operand = if input.starts_with('=') { format!("({})", &input[1..]) } else { input.clone() };
                    input = if old.starts_with('=') || input.starts_with('=') {
                        let left = if old.is_empty() { "0".into() } else if let Some(f) = old.strip_prefix('=') { format!("({f})") } else { old };
                        format!("={left}{sym}{operand}")
                    } else {
                        let a = match self.value(sheet, tr, tc)? {
                            Scalar::Number(n) => n,
                            Scalar::Empty => 0.0,
                            _ => continue, // Excel leaves text cells alone
                        };
                        let Scalar::Number(b) = s.value else { continue };
                        let v = match opts.op {
                            PasteOp::Add => a + b,
                            PasteOp::Subtract => a - b,
                            PasteOp::Multiply => a * b,
                            _ if b == 0.0 => {
                                input = "=#DIV/0!".into();
                                self.write_input(sheet, tr, tc, &input, true)?;
                                continue;
                            }
                            _ => a / b,
                        };
                        format!("{v}")
                    };
                }
                self.write_input(sheet, tr, tc, &input, true)?;
                if let Some(si) = s.rich.filter(|_| formats && opts.op == PasteOp::None) {
                    self.um.keep_rich_text(sheet, tr, tc, si);
                }
            }
        }
        if formats {
            let mut styles: Vec<Vec<Style>> = vec![vec![Style::default(); tw as usize]; th as usize];
            let mut any_blank_skip = false;
            for s in &cells {
                let (tr, tc) = place(s.dr, s.dc);
                let mut style = match &s.style {
                    Some(st) => st.clone(),
                    None => self.um.get_cell_style(src_sheet, sr0 + s.dr, sc0 + s.dc)?,
                };
                if number_formats {
                    let num_fmt = style.num_fmt;
                    style = self.um.get_cell_style(sheet, tr, tc)?;
                    style.num_fmt = num_fmt;
                } else if opts.what == PasteWhat::AllExceptBorders {
                    style.border = self.um.get_cell_style(sheet, tr, tc)?.border;
                }
                if opts.skip_blanks && s.text.is_empty() {
                    any_blank_skip = true;
                }
                styles[(tr - at_row) as usize][(tc - at_col) as usize] = style;
            }
            if any_blank_skip {
                // Keep the target style where the source cell is blank.
                for s in &cells {
                    if s.text.is_empty() {
                        let (tr, tc) = place(s.dr, s.dc);
                        styles[(tr - at_row) as usize][(tc - at_col) as usize] = self.um.get_cell_style(sheet, tr, tc)?;
                    }
                }
            }
            self.select(sheet, target)?;
            self.um.on_paste_styles(&styles)?;
        }
        if stored.cut && opts.what == PasteWhat::All {
            let src = CellRange { r0: sr0, c0: sc0, r1: sr1, c1: sc1 };
            self.comments_cut(src_sheet, src, sheet, at_row, at_col, opts.transpose);
        }
        self.commit(start)
    }

    // ------------------------------------------------------------ pivot tables

    /// Field names of a pivot source (the header row of a range, or a data sheet's columns).
    pub fn pivot_fields(&mut self, source: &PivotSource, default_sheet: u32) -> Result<Vec<String>> {
        match source {
            PivotSource::Table { name } => Ok(self.data().table_info(name)?.columns.into_iter().map(|c| c.name).collect()),
            PivotSource::Model => {
                // Every data sheet's columns as `table[column]`.
                let mut out = Vec::new();
                for t in self.tables()? {
                    out.extend(t.columns.iter().map(|c| model_field(&t.name, &c.name)));
                }
                Ok(out)
            }
            PivotSource::Range { range } => {
                let (sn, r0, c0, _, c1) =
                    parse_range(range).ok_or_else(|| CellxError::Calc(format!("범위가 올바르지 않습니다: {range}")))?;
                let sheet = self.sheet_index(sn.as_deref(), default_sheet)?;
                let (_, last_col) = self.dimensions(sheet)?;
                Ok(header_names(self, sheet, r0, c0, c1.min(last_col.max(c0))))
            }
        }
    }

    /// Checks the calculated fields of a pivot being edited and gives them as
    /// they would be saved (fields spelled as in the source).
    pub fn check_pivot_calculated(&mut self, def: &PivotDef) -> Result<Vec<PivotCalcField>> {
        if def.calculated.is_empty() {
            return Ok(Vec::new());
        }
        if matches!(def.source, PivotSource::Model) {
            return Err(CellxError::Calc("데이터 모델 피벗에서는 계산 필드 대신 측정값을 쓰세요".into()));
        }
        let fields = self.pivot_fields(&def.source, def.sheet)?;
        let before = self.pivots.iter().find(|p| p.id == def.id).map(|p| p.calculated.clone()).unwrap_or_default();
        crate::calcfield::check(&def.calculated, &fields, &before).map_err(CellxError::Calc)
    }

    /// The program for the calculated fields among a pivot's values.
    fn compile_calculated(&mut self, def: &PivotDef) -> Result<Option<crate::calcfield::Program>> {
        let used: Vec<usize> = def.values.iter().filter_map(|v| def.calculated_of(v)).collect();
        if used.is_empty() {
            return Ok(None);
        }
        let fields = self.pivot_fields(&def.source, def.sheet)?;
        let program = crate::calcfield::compile(&def.calculated, &fields, &used).map_err(CellxError::Calc)?;
        // A date group replaces the dates, so there is nothing to sum.
        if let Some(f) = program.sums.iter().find(|f| def.date_groups.iter().any(|g| g.field.eq_ignore_ascii_case(f))) {
            return Err(CellxError::Calc(format!("날짜 그룹을 쓴 필드는 계산 필드의 수식에 쓸 수 없습니다: {f}")));
        }
        Ok(Some(program))
    }

    pub fn pivots(&self) -> Vec<PivotDef> {
        self.pivots.clone()
    }

    pub(crate) fn set_pivots(&mut self, pivots: Vec<PivotDef>) {
        self.next_object_id = self.next_object_id.max(pivots.iter().map(|p| p.id + 1).max().unwrap_or(1));
        self.pivots = pivots;
        for k in 0..self.pivots.len() {
            let layout = self.pivot_layout(&self.pivots[k]).map(std::sync::Arc::new);
            self.pivots[k].lookup = layout;
        }
    }

    /// The pivot table whose output contains a cell.
    pub fn pivot_at(&self, sheet: u32, row: i32, col: i32) -> Option<PivotDef> {
        self.pivots
            .iter()
            .find(|p| {
                p.sheet == sheet
                    && row >= p.row
                    && col >= p.col
                    && row < p.row + p.extent.0.max(1)
                    && col < p.col + p.extent.1.max(1)
            })
            .cloned()
    }

    /// Creates (or with an existing id, changes) a pivot table and writes it out.
    pub fn save_pivot(&mut self, mut def: PivotDef, new_sheet: bool) -> Result<PivotDef> {
        if def.values.is_empty() && def.rows.is_empty() && def.columns.is_none() {
            return Err(CellxError::Calc("행, 열 또는 값에 필드를 하나 이상 넣으세요".into()));
        }
        if def.values.iter().any(|v| v.measure.is_some()) && !matches!(def.source, PivotSource::Model) {
            return Err(CellxError::Bridge("측정값은 데이터 모델 피벗에서만 쓸 수 있습니다".into()));
        }
        if matches!(def.source, PivotSource::Model) {
            // Fields as the data sheets spell their names; measures as saved.
            let mut canon = |f: &mut String| -> Result<()> {
                let (t, c) = self.model_column(f)?;
                *f = model_field(&t, &c);
                Ok(())
            };
            for f in def.rows.iter_mut().chain(def.columns.iter_mut()) {
                canon(f)?;
            }
            for v in &mut def.values {
                if v.measure.is_none() {
                    canon(&mut v.field)?;
                }
                if let Some(ShowAs::RunningTotal { field }) = &mut v.show_as {
                    canon(field)?;
                }
            }
            for f in &mut def.filters {
                canon(&mut f.field)?;
            }
            for g in &mut def.date_groups {
                canon(&mut g.field)?;
            }
            for p in &mut def.periods {
                canon(&mut p.field)?;
            }
            for s in &mut def.subtotals {
                canon(&mut s.field)?;
            }
            for c in &mut def.collapsed {
                canon(&mut c.field)?;
            }
            for v in &mut def.values {
                if let Some(m) = &v.measure {
                    let name = self.measure_name(m)?;
                    v.field = name.clone();
                    v.measure = Some(name);
                }
            }
        }
        def.calculated = self.check_pivot_calculated(&def)?;
        def.tidy_subtotals();
        def.tidy_collapsed();
        for k in 0..def.values.len() {
            // Excel always sums a calculated field.
            if def.calculated_of(&def.values[k]).is_some() {
                def.values[k].agg = Aggregate::Sum;
            }
        }
        for v in &def.values {
            if let Some(ShowAs::RunningTotal { field }) = &v.show_as {
                if !def.rows.iter().chain(def.columns.iter()).any(|f| f.eq_ignore_ascii_case(field)) {
                    return Err(CellxError::Calc(format!("누계의 기준 필드가 피벗의 행이나 열에 없습니다: {field}")));
                }
            }
        }
        let start = self.begin();
        if new_sheet {
            self.book_guard()?;
            self.um.new_sheet()?;
            def.sheet = self.sheet_names().len() as u32 - 1;
            def.row = 3;
            def.col = 1;
            def.extent = (0, 0);
        }
        if let PivotSource::Range { range } = &def.source {
            // Pivot sources always name their sheet so they survive moves.
            if !range.contains('!') {
                let name = self.sheet_names().get(def.sheet as usize).cloned().unwrap_or_default();
                def.source = PivotSource::Range { range: format!("{}!{range}", quote_sheet(&name)) };
            }
        }
        if def.id == 0 {
            def.id = self.next_object_id;
            self.next_object_id += 1;
        } else if let Some(old) = self.pivots.iter().find(|p| p.id == def.id) {
            def.extent = old.extent;
        }
        let out = self.write_pivot(&mut def);
        if out.is_ok() {
            self.pivots.retain(|p| p.id != def.id);
            self.pivots.push(def.clone());
        }
        let stats = self.commit(start);
        out?;
        stats?;
        Ok(def)
    }

    pub fn refresh_pivots(&mut self) -> Result<RecalcStats> {
        let start = self.begin();
        let mut defs = std::mem::take(&mut self.pivots);
        let mut first_err = None;
        for d in &mut defs {
            if let Err(e) = self.write_pivot(d) {
                first_err.get_or_insert(e);
            }
        }
        self.pivots = defs;
        let stats = self.commit(start)?;
        match first_err {
            Some(e) => Err(e),
            None => Ok(stats),
        }
    }

    /// A slicer's click: the values of `field` the pivot keeps (`None` for
    /// all), as the pivot's filter on that field, and the pivot refreshed.
    pub(crate) fn set_pivot_filters(&mut self, ids: &[u32], field: &str, values: Option<Vec<String>>) -> Result<RecalcStats> {
        self.change_pivot_filters(ids, crate::slicers::compatible, |def| {
            match (def.filters.iter().position(|f| f.field.eq_ignore_ascii_case(field)), values.clone().filter(|v| !v.is_empty())) {
                (Some(k), Some(values)) => def.filters[k].values = values,
                (None, Some(values)) => def.filters.push(PivotFilter { field: field.to_string(), values }),
                (Some(k), None) => { def.filters.remove(k); }
                (None, None) => {}
            }
        })
    }

    /// Changes the filters of several connected pivot tables and refreshes
    /// them, all or none, as one action.
    pub(crate) fn change_pivot_filters(&mut self, ids: &[u32], compatible: impl Fn(&PivotDef, &PivotDef) -> bool, change: impl Fn(&mut PivotDef)) -> Result<RecalcStats> {
        let mut updates = Vec::new();
        let mut base = None;
        // Prepare all queries before changing any worksheet.
        for &id in ids {
            let mut def = self.pivots.iter().find(|p| p.id == id).cloned().ok_or_else(|| CellxError::Calc("피벗 테이블이 없습니다".into()))?;
            if let Some(first) = &base {
                if !compatible(first, &def) {
                    return Err(CellxError::Calc("피벗 테이블의 원본이 변경되었습니다".into()));
                }
            } else { base = Some(def.clone()); }
            change(&mut def);
            let grid = self.compute_pivot(&def)?;
            updates.push((def, grid));
        }
        let start = self.begin();
        let before = self.pivots.clone();
        for (mut def, grid) in updates {
            if let Err(err) = self.write_pivot_grid(&mut def, grid) {
                let changed = self.um.undo_depth() > start.0 || self.pivots != before;
                self.commit(start)?;
                if changed { self.undo()?; }
                return Err(err);
            }
            if let Some(p) = self.pivots.iter_mut().find(|p| p.id == def.id) { *p = def; }
        }
        self.commit(start)
    }

    pub fn delete_pivot(&mut self, id: u32) -> Result<RecalcStats> {
        let start = self.begin();
        if let Some(p) = self.pivots.iter().find(|p| p.id == id).cloned() {
            if p.extent.0 > 0 {
                let area = CellRange { r0: p.row, c0: p.col, r1: p.row + p.extent.0 - 1, c1: p.col + p.extent.1 - 1 };
                self.um.range_clear_all(&area.area(p.sheet))?;
            }
            self.pivots.retain(|x| x.id != id);
            self.unlink_pivot_charts();
            for slicer in &mut self.slicers {
                slicer.linked_pivots.retain(|p| *p != id);
                if slicer.pivot == Some(id) && !slicer.linked_pivots.is_empty() {
                    slicer.pivot = Some(slicer.linked_pivots.remove(0));
                }
            }
            self.slicers.retain(|s| s.pivot != Some(id));
        }
        self.commit(start)
    }

    fn write_pivot(&mut self, def: &mut PivotDef) -> Result<()> {
        let grid = self.compute_pivot(def)?;
        self.write_pivot_grid(def, grid)
    }

    fn write_pivot_grid(&mut self, def: &mut PivotDef, grid: PivotGrid) -> Result<()> {
        if def.extent.0 > 0 {
            let old = CellRange {
                r0: def.row,
                c0: def.col,
                r1: def.row + def.extent.0 - 1,
                c1: def.col + def.extent.1 - 1,
            };
            self.um.range_clear_all(&old.area(def.sheet))?;
        }
        let rows = grid.cells.len() as i32;
        let cols = grid.cells.iter().map(|r| r.len()).max().unwrap_or(0) as i32;
        for (i, row) in grid.cells.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                if matches!(v, Scalar::Empty) {
                    continue;
                }
                let (r, c) = (def.row + i as i32, def.col + j as i32);
                self.write_input(def.sheet, r, c, &value_input(v), true)?;
            }
        }
        if rows > 0 && cols > 0 {
            let header = CellRange { r0: def.row, c0: def.col, r1: def.row + grid.header_rows - 1, c1: def.col + cols - 1 };
            self.um.update_range_style(&header.area(def.sheet), "fill.fg_color", "#DDEBF7")?;
            self.um.update_range_style(&header.area(def.sheet), "font.b", "true")?;
            if grid.total_row {
                let t = CellRange { r0: def.row + rows - 1, c0: def.col, r1: def.row + rows - 1, c1: def.col + cols - 1 };
                self.um.update_range_style(&t.area(def.sheet), "fill.fg_color", "#DDEBF7")?;
                self.um.update_range_style(&t.area(def.sheet), "font.b", "true")?;
            }
            for r in &grid.subtotal_rows {
                let t = CellRange { r0: def.row + r, c0: def.col, r1: def.row + r, c1: def.col + cols - 1 };
                self.um.update_range_style(&t.area(def.sheet), "font.b", "true")?;
            }
            let body = CellRange { r0: def.row + grid.header_rows, c0: def.col + grid.label_cols, r1: def.row + rows - 1, c1: def.col + cols - 1 };
            if body.r1 >= body.r0 && body.c1 >= body.c0 {
                // Which value a column holds, and whether it is a percentage.
                let nv = def.values.len().max(1) as i32;
                let percent = |c: i32| {
                    c >= grid.label_cols
                        && def.values.get(((c - grid.label_cols) % nv) as usize).and_then(|v| v.show_as.as_ref()).is_some_and(ShowAs::is_percent)
                };
                let all_whole = grid.cells.iter().skip(grid.header_rows as usize).flat_map(|r| r.iter().enumerate()).all(|(c, v)| match v {
                    Scalar::Number(n) => n.fract() == 0.0 || percent(c as i32),
                    _ => true,
                });
                let fmt = if all_whole { "#,##0" } else { "#,##0.00" };
                if (0..nv).all(|k| percent(grid.label_cols + k)) {
                    self.um.update_range_style(&body.area(def.sheet), "num_fmt", "0.00%")?;
                } else {
                    self.um.update_range_style(&body.area(def.sheet), "num_fmt", fmt)?;
                    for c in (grid.label_cols..cols).filter(|c| percent(*c)) {
                        let column = CellRange { c0: def.col + c, c1: def.col + c, ..body };
                        self.um.update_range_style(&column.area(def.sheet), "num_fmt", "0.00%")?;
                    }
                }
            }
        }
        def.extent = (rows, cols);
        def.excel_items = None;
        // Slicer buttons follow the data as of this refresh.
        self.pivot_slicer_items.clear();
        let text = |r: i32, c: i32| crate::pivotxml::layout_text(grid.cells.get(r as usize).and_then(|row| row.get(c as usize)).unwrap_or(&Scalar::Empty));
        def.lookup = crate::pivotxml::cellx_layout(def, text).map(std::sync::Arc::new);
        self.follow_pivot(def);
        Ok(())
    }

    /// Runs the pivot in the data engine: GROUPING SETS give the cells, row and column
    /// totals and the grand total in one query.
    fn compute_pivot(&mut self, def: &PivotDef) -> Result<PivotGrid> {
        let (table, temp) = match &def.source {
            PivotSource::Table { name } => (quote_ident(name), false),
            PivotSource::Range { range } => {
                self.load_range_table(range, def.sheet)?;
                (quote_ident(PIVOT_TABLE), true)
            }
            PivotSource::Model if def.values.iter().any(|v| v.measure.is_some()) => return self.measure_pivot(def),
            PivotSource::Model => {
                let parts = self.model_pivot_sources(def)?;
                return self.pivot_query(def, &parts);
            }
        };
        if def.values.iter().any(|v| v.measure.is_some()) {
            if temp {
                let _ = self.data().execute_internal(&format!("DROP TABLE IF EXISTS {table}"));
            }
            return Err(CellxError::Bridge("측정값은 데이터 모델 피벗에서만 쓸 수 있습니다".into()));
        }
        if def.values.iter().any(|v| v.agg == Aggregate::CountDistinct) {
            if temp {
                let _ = self.data().execute_internal(&format!("DROP TABLE IF EXISTS {table}"));
            }
            return Err(CellxError::Calc("고유 개수는 데이터 모델 피벗에서만 쓸 수 있습니다".into()));
        }
        let all: Vec<usize> = (0..def.values.len()).collect();
        let result = self
            .pivot_source(def, &table)
            .and_then(|source| self.pivot_query(def, &[(source, all)]));
        if temp {
            let _ = self.data().execute_internal(&format!("DROP TABLE IF EXISTS {table}"));
        }
        result
    }

    pub(crate) fn load_range_table(&mut self, range: &str, default_sheet: u32) -> Result<()> {
        self.load_range_table_numbered(range, default_sheet, None)
    }

    /// `load_range_table`, with each row's sheet row in a column `number`.
    pub(crate) fn load_range_table_numbered(&mut self, range: &str, default_sheet: u32, number: Option<&str>) -> Result<()> {
        let (sn, r0, c0, r1, c1) = parse_range(range).ok_or_else(|| CellxError::Calc(format!("범위가 올바르지 않습니다: {range}")))?;
        let sheet = self.sheet_index(sn.as_deref(), default_sheet)?;
        let (last_row, last_col) = self.dimensions(sheet)?;
        let (r1, c1) = (r1.min(last_row.max(r0)), c1.min(last_col.max(c0)));
        let names = header_names(self, sheet, r0, c0, c1);
        let width = names.len();
        let mut rows: Vec<Vec<Scalar>> = Vec::new();
        let mut sheet_rows: Vec<i32> = Vec::new();
        for r in (r0 + 1)..=r1 {
            let row: Vec<Scalar> = (c0..=c1).map(|c| self.value(sheet, r, c).unwrap_or(Scalar::Empty)).collect();
            if row.iter().all(|v| matches!(v, Scalar::Empty)) {
                continue;
            }
            rows.push(row);
            sheet_rows.push(r);
        }
        let numeric: Vec<bool> = (0..width)
            .map(|j| {
                let mut any = false;
                for row in &rows {
                    match &row[j] {
                        Scalar::Number(_) => any = true,
                        Scalar::Empty => {}
                        _ => return false,
                    }
                }
                any
            })
            .collect();
        let cols: Vec<String> = names
            .iter()
            .zip(&numeric)
            .map(|(n, num)| format!("{} {}", quote_ident(n), if *num { "DOUBLE" } else { "VARCHAR" }))
            .collect();
        let t = quote_ident(PIVOT_TABLE);
        let mut cols = cols;
        if let Some(n) = number {
            cols.push(format!("{} INTEGER", quote_ident(n)));
        }
        let mut sql = format!("CREATE OR REPLACE TABLE {t} ({});", cols.join(", "));
        for (at, chunk) in rows.chunks(500).enumerate() {
            let values: Vec<String> = chunk
                .iter()
                .zip(&sheet_rows[at * 500..])
                .map(|(row, sheet_row)| {
                    let vals: Vec<String> = row
                        .iter()
                        .zip(&numeric)
                        .map(|(v, num)| match v {
                            Scalar::Empty => "NULL".into(),
                            Scalar::Number(n) if *num => format!("{n}"),
                            other => format!("'{}'", key_text(other).replace('\'', "''")),
                        })
                        .chain(number.map(|_| sheet_row.to_string()))
                        .collect();
                    format!("({})", vals.join(", "))
                })
                .collect();
            sql.push_str(&format!("INSERT INTO {t} VALUES {};", values.join(", ")));
        }
        self.data().execute_internal(&sql)
    }

    /// The rows a pivot reads: the source with its filters applied and its
    /// date fields replaced by their group (year, quarter, month).
    pub(crate) fn pivot_source(&mut self, def: &PivotDef, table: &str) -> Result<String> {
        if def.filters.is_empty() && def.date_groups.is_empty() && def.periods.is_empty() {
            return Ok(table.to_string());
        }
        let text = |v: &str| format!("'{}'", v.replace('\'', "''"));
        let mut replace = Vec::new();
        for g in &def.date_groups {
            let f = quote_ident(&g.field);
            replace.push(format!("{} AS {f}", date_group_sql(&f, g.group)));
        }
        let mut conditions = Vec::new();
        for filter in &def.filters {
            if filter.values.is_empty() {
                continue;
            }
            let f = quote_ident(&filter.field);
            let list = filter.values.iter().map(|v| text(v)).collect::<Vec<_>>().join(", ");
            conditions.push(format!("COALESCE(CAST({f} AS VARCHAR), '') IN ({list})"));
        }
        for period in &def.periods {
            conditions.push(self.period_condition(&quote_ident(&period.field), table, period)?);
        }
        let replace = if replace.is_empty() { String::new() } else { format!(" REPLACE ({})", replace.join(", ")) };
        let filtered = if conditions.is_empty() { String::new() } else { format!(" WHERE {}", conditions.join(" AND ")) };
        // Filters see the original values (a date filter lists dates, not groups).
        Ok(format!("(SELECT *{replace} FROM {table}{filtered}) AS _pivot_source"))
    }

    /// The distinct values of a pivot field as filters compare them, for the
    /// filter list in the pivot dialog (at most 1,000).
    pub fn pivot_field_values(&mut self, def: &PivotDef, field: &str) -> Result<Vec<String>> {
        if matches!(def.source, PivotSource::Model) {
            // The values in the column's own data sheet, plus the blank item
            // when rows of a value's table find no match along the relationships.
            let (table, column) = self.model_column(field)?;
            let f = quote_ident(&column);
            let mut values: Vec<String> = self
                .data()
                .rows(
                    &format!(
                        "SELECT DISTINCT COALESCE(CAST({f} AS VARCHAR), '') AS v FROM {} ORDER BY v LIMIT 1000",
                        quote_ident(&table)
                    ),
                    &[],
                    1000,
                )
                .map(|(_, rows, _)| rows.into_iter().map(|r| match &r[0] { Scalar::Text(t) => t.clone(), other => other.display() }).collect())?;
            if !values.iter().any(String::is_empty) && self.model_has_unmatched(def, &table, &column)? {
                values.insert(0, String::new());
                values.truncate(1000);
            }
            return Ok(values);
        }
        let (table, temp) = match &def.source {
            PivotSource::Table { name } => (quote_ident(name), false),
            PivotSource::Model => unreachable!(),
            PivotSource::Range { range } => {
                self.load_range_table(range, def.sheet)?;
                (quote_ident(PIVOT_TABLE), true)
            }
        };
        let f = quote_ident(field);
        let result = self
            .data()
            .rows(&format!("SELECT DISTINCT COALESCE(CAST({f} AS VARCHAR), '') AS v FROM {table} ORDER BY v LIMIT 1000"), &[], 1000)
            .map(|(_, rows, _)| rows.into_iter().map(|r| match &r[0] { Scalar::Text(t) => t.clone(), other => other.display() }).collect());
        if temp {
            let _ = self.data().execute_internal(&format!("DROP TABLE IF EXISTS {table}"));
        }
        result
    }

    /// A pivot slicer's buttons: the field's values as the pivot's filters
    /// compare them (numbers in order, then text), each with whether some row
    /// is left by the pivot's filters on other fields. Data model pivots
    /// leave every value available.
    pub(crate) fn pivot_slicer_values(&mut self, def: &PivotDef, field: &str) -> Result<Vec<(String, bool)>> {
        if matches!(def.source, PivotSource::Model) {
            return Ok(self.pivot_field_values(def, field)?.into_iter().map(|v| (v, true)).collect());
        }
        let (table, temp) = match &def.source {
            PivotSource::Table { name } => (quote_ident(name), false),
            PivotSource::Model => unreachable!(),
            PivotSource::Range { range } => {
                self.load_range_table(range, def.sheet)?;
                (quote_ident(PIVOT_TABLE), true)
            }
        };
        let f = quote_ident(field);
        let distinct = |from: &str| {
            format!(
                "SELECT v FROM (SELECT DISTINCT COALESCE(CAST({f} AS VARCHAR), '') AS v FROM {from}) ORDER BY TRY_CAST(v AS DOUBLE) NULLS LAST, v LIMIT 1000"
            )
        };
        let texts = |rows: Vec<Vec<Scalar>>| -> Vec<String> {
            rows.into_iter().map(|r| match &r[0] { Scalar::Text(t) => t.clone(), other => other.display() }).collect()
        };
        let mut others = def.clone();
        others.date_groups.clear();
        others.filters.retain(|x| !x.field.eq_ignore_ascii_case(field) && !x.values.is_empty());
        let result = (|| -> Result<Vec<(String, bool)>> {
            let (_, rows, _) = self.data().rows(&distinct(&table), &[], 1000)?;
            let all = texts(rows);
            if others.filters.is_empty() && others.periods.is_empty() {
                return Ok(all.into_iter().map(|v| (v, true)).collect());
            }
            let source = self.pivot_source(&others, &table)?;
            let (_, rows, _) = self.data().rows(&distinct(&source), &[], 1000)?;
            let left: HashSet<String> = texts(rows).into_iter().collect();
            Ok(all.into_iter().map(|v| {
                let a = left.contains(&v);
                (v, a)
            }).collect())
        })();
        if temp {
            let _ = self.data().execute_internal(&format!("DROP TABLE IF EXISTS {table}"));
        }
        result
    }

    /// Whether joining a base table (the tables of the pivot's values, or every
    /// many side while it has none) to `table` leaves `column` blank in some row.
    fn model_has_unmatched(&mut self, def: &PivotDef, table: &str, column: &str) -> Result<bool> {
        let mut bases: Vec<String> = def.values.iter().filter_map(|v| parse_model_field(&v.field)).map(|(t, _)| t).collect();
        if bases.is_empty() {
            bases = self.data_model().relationships.iter().map(|r| r.from_table.clone()).collect();
        }
        for base in bases {
            if base.eq_ignore_ascii_case(table) {
                continue;
            }
            // A table that does not reach the field's table adds no blanks.
            let Ok(plan) = self.model_join(&base, &[table]) else { continue };
            let col = plan.column_sql(table, column).expect("joined table");
            let (_, rows, _) = self.data().rows(&format!("SELECT 1 FROM {} WHERE {col} IS NULL LIMIT 1", plan.from_sql()), &[], 1)?;
            if !rows.is_empty() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// A data model pivot's queries: one source per base table (the table of a
    /// value's column), each joining the tables of the row, column and filter
    /// fields along the relationships, with the indexes of the values it gives.
    /// The sources expose each field as a column named by the field itself.
    pub(crate) fn model_pivot_sources(&mut self, def: &PivotDef) -> Result<Vec<(String, Vec<usize>)>> {
        // Fields that slice the values: every query must reach their tables.
        let mut slicers: Vec<&String> = def.rows.iter().chain(def.columns.iter()).collect();
        slicers.extend(def.filters.iter().filter(|f| !f.values.is_empty()).map(|f| &f.field));
        slicers.extend(def.date_groups.iter().map(|g| &g.field));
        slicers.extend(def.periods.iter().map(|p| &p.field));
        let mut columns: HashMap<String, (String, String)> = HashMap::new();
        for f in slicers.iter().copied().chain(def.values.iter().map(|v| &v.field)) {
            if !columns.contains_key(f) {
                let tc = self.model_column(f)?;
                columns.insert(f.clone(), tc);
            }
        }
        let mut dims: Vec<String> = Vec::new();
        for f in &slicers {
            let t = &columns[*f].0;
            if !dims.iter().any(|d| d.eq_ignore_ascii_case(t)) {
                dims.push(t.clone());
            }
        }
        // Values grouped by their base table, in the order they first appear.
        let mut bases: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, v) in def.values.iter().enumerate() {
            let t = &columns[&v.field].0;
            match bases.iter_mut().find(|(b, _)| b.eq_ignore_ascii_case(t)) {
                Some((_, idx)) => idx.push(i),
                None => bases.push((t.clone(), vec![i])),
            }
        }
        let dim_refs: Vec<&str> = dims.iter().map(String::as_str).collect();
        let mut plans = Vec::new();
        if bases.is_empty() {
            // Only rows and columns: count the rows of a table that reaches
            // all of them (a field's own table first, then the many sides).
            let mut candidates = dims.clone();
            for r in &self.data_model().relationships {
                if !candidates.iter().any(|c| c.eq_ignore_ascii_case(&r.from_table)) {
                    candidates.push(r.from_table.clone());
                }
            }
            let mut first_err = None;
            for c in candidates {
                match self.model_join(&c, &dim_refs) {
                    Ok(plan) => {
                        plans.push((plan, Vec::new()));
                        break;
                    }
                    Err(e) => {
                        first_err.get_or_insert(e);
                    }
                }
            }
            if plans.is_empty() {
                return Err(first_err.unwrap_or_else(|| CellxError::Calc("피벗에 넣을 필드가 없습니다".into())));
            }
        } else {
            for (base, idx) in bases {
                let plan = self.model_join(&base, &dim_refs).map_err(|e| match e {
                    CellxError::Bridge(m) => CellxError::Bridge(format!(
                        "데이터 모델 피벗: {m}. 값 필드의 표에서 행·열·필터 필드의 표로 관계가 이어져야 합니다"
                    )),
                    other => other,
                })?;
                plans.push((plan, idx));
            }
        }
        let text = |v: &str| format!("'{}'", v.replace('\'', "''"));
        let mut out = Vec::new();
        for (plan, idx) in plans {
            let col = |f: &str| -> String {
                let (t, c) = &columns[f];
                plan.column_sql(t, c).expect("joined table")
            };
            let mut select: Vec<String> = Vec::new();
            let mut seen: HashSet<&str> = HashSet::new();
            let value_fields = idx.iter().map(|&i| &def.values[i].field);
            for f in def.rows.iter().chain(def.columns.iter()).chain(value_fields) {
                if !seen.insert(f.as_str()) {
                    continue;
                }
                let raw = col(f);
                let expr = match def.date_groups.iter().find(|g| g.field == *f) {
                    Some(g) => date_group_sql(&raw, g.group),
                    None => raw,
                };
                select.push(format!("{expr} AS {}", quote_ident(f)));
            }
            if select.is_empty() {
                select.push("1 AS _one".into());
            }
            let mut conditions = Vec::new();
            for filter in def.filters.iter().filter(|f| !f.values.is_empty()) {
                let list = filter.values.iter().map(|v| text(v)).collect::<Vec<_>>().join(", ");
                conditions.push(format!("COALESCE(CAST({} AS VARCHAR), '') IN ({list})", col(&filter.field)));
            }
            for period in &def.periods {
                conditions.push(self.period_condition(&col(&period.field), &plan.from_sql(), period)?);
            }
            let filtered = if conditions.is_empty() { String::new() } else { format!(" WHERE {}", conditions.join(" AND ")) };
            out.push((format!("(SELECT {} FROM {}{filtered}) AS _pivot_source", select.join(", "), plan.from_sql()), idx));
        }
        Ok(out)
    }

    /// A data model pivot with measures among its values: every value is
    /// compiled into aggregate items and arithmetic ([`crate::measure`]); a
    /// plain column value is one item. Rows and columns whose values are all
    /// blank are left out, as Excel does for measures.
    fn measure_pivot(&mut self, def: &PivotDef) -> Result<PivotGrid> {
        use crate::measure::{AggFunc, OuterCondition, OuterFilter, Program, Slicer};
        let mut slicers = Vec::new();
        for f in def.rows.iter().chain(def.columns.iter()) {
            let (table, column) = self.model_column(f)?;
            let group = def.date_groups.iter().find(|g| g.field == *f).map(|g| g.group);
            slicers.push(Slicer { table, column, group });
        }
        let mut outer = Vec::new();
        for f in def.filters.iter().filter(|f| !f.values.is_empty()) {
            let (table, column) = self.model_column(&f.field)?;
            outer.push(OuterFilter { table, column, condition: OuterCondition::Values(f.values.clone()) });
        }
        for period in &def.periods {
            let (table, column) = self.model_column(&period.field)?;
            let info = self.data().table_info(&table)?;
            let sql_type = info.columns.into_iter().find(|c| c.name == column).map(|c| c.sql_type).unwrap_or_default();
            let condition = OuterCondition::Period { days: crate::timeline::period_days(period)?, sql_type, date1904: self.date1904() };
            outer.push(OuterFilter { table, column, condition });
        }
        let mut prog = Program::default();
        for v in &def.values {
            match &v.measure {
                Some(m) => self.compile_measure(m, &mut prog)?,
                None => {
                    let (table, column) = self.model_column(&v.field)?;
                    let func = match v.agg {
                        Aggregate::Sum => AggFunc::Sum,
                        Aggregate::Count => AggFunc::Count,
                        Aggregate::Average => AggFunc::Average,
                        Aggregate::Max => AggFunc::Max,
                        Aggregate::Min => AggFunc::Min,
                        Aggregate::CountDistinct => AggFunc::DistinctCount,
                    };
                    prog.add_column(func, table, column);
                }
            }
        }
        let m = self.evaluate_program(&prog, &slicers, def.rows.len(), def.columns.is_some(), &def.group_prefixes(), &outer)?;
        self.pivot_layout_grid(def, m.row_keys, m.col_keys, m.cells, m.row_totals, m.col_totals, m.grand)
    }

    /// The data sheet and column of a data model field (`table[column]`),
    /// spelled as the data sheet spells them.
    pub(crate) fn model_column(&mut self, field: &str) -> Result<(String, String)> {
        let (table, column) = parse_model_field(field).ok_or_else(|| {
            CellxError::Calc(format!("데이터 모델 피벗의 필드는 표[열] 모양이어야 합니다: {field}"))
        })?;
        let table = self.data().canonical_table(&table).ok_or(CellxError::UnknownTable(table))?;
        let info = self.data().table_info(&table)?;
        let column = info
            .columns
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(&column))
            .map(|c| c.name.clone())
            .ok_or_else(|| CellxError::UnknownColumn(field.to_string()))?;
        Ok((table, column))
    }

    /// Runs a pivot's queries (a source and the indexes of the values it
    /// gives; one source unless it is a data model pivot over several base
    /// tables) and lays out the cells. Row and column items are those of all
    /// the queries together.
    fn pivot_query(&mut self, def: &PivotDef, parts: &[(String, Vec<usize>)]) -> Result<PivotGrid> {
        let mut fields: Vec<String> = def.rows.clone();
        if let Some(c) = &def.columns {
            fields.push(c.clone());
        }
        let nr = def.rows.len();
        let has_c = def.columns.is_some();
        let q: Vec<String> = fields.iter().map(|f| quote_ident(f)).collect();
        let nf = fields.len();
        let nv = def.values.len().max(1);
        // Calculated fields: the sums they read come after the values, and are
        // gone once every cell and total has its own result.
        let calculated = self.compile_calculated(def)?;
        let ns = nv + calculated.as_ref().map_or(0, |p| p.sums.len());
        let bit = |i: usize| 1u64 << (nf - 1 - i);
        let all_r: u64 = (0..nr).map(bit).sum();
        let c_bit = if has_c { bit(nr) } else { 0 };
        // Groups of the outer row fields, for subtotals: their values are kept
        // among the cells and row totals, by the group's items.
        let prefixes = def.group_prefixes();

        let mut row_keys: Vec<Vec<Scalar>> = Vec::new();
        let mut col_keys: Vec<Scalar> = Vec::new();
        let mut cells: HashMap<(String, String), Vec<Scalar>> = HashMap::new();
        let mut row_totals: HashMap<String, Vec<Scalar>> = HashMap::new();
        let mut col_totals: HashMap<String, Vec<Scalar>> = HashMap::new();
        let mut grand = vec![Scalar::Empty; ns];
        let id = |vals: &[Scalar]| vals.iter().map(key_text).collect::<Vec<_>>().join("\u{1f}");
        let place = |slot: &mut Vec<Scalar>, slots: &[usize], vals: Vec<Scalar>| {
            for (s, v) in slots.iter().zip(vals) {
                slot[*s] = v;
            }
        };
        for (table, idx) in parts {
            let (aggs, slots): (Vec<String>, Vec<usize>) = if def.values.is_empty() {
                (vec!["COUNT(*)".to_string()], vec![0])
            } else {
                let plain = idx.iter().copied().filter(|&i| calculated.is_none() || def.calculated_of(&def.values[i]).is_none());
                let mut slots: Vec<usize> = plain.collect();
                let mut aggs: Vec<String> = slots.iter().map(|&i| agg_sql(&def.values[i])).collect();
                for (k, field) in calculated.iter().flat_map(|p| &p.sums).enumerate() {
                    aggs.push(sum_sql(field));
                    slots.push(nv + k);
                }
                if aggs.is_empty() {
                    // Only formulas without fields; the query still gives the items.
                    aggs.push("NULL".into());
                }
                (aggs, slots)
            };
            let rows = self.pivot_rows(&q, nr, has_c, &prefixes, &aggs.join(", "), table)?;
            for row in rows {
                let g = match &row[nf] {
                    Scalar::Number(n) => *n as u64,
                    _ => 0,
                };
                let rk: Vec<Scalar> = row[..nr].to_vec();
                let ck = if has_c { row[nr].clone() } else { Scalar::Empty };
                let vals: Vec<Scalar> = row[nf + 1..].to_vec();
                let r_grouped = g & all_r == 0;
                let c_grouped = has_c && g & c_bit == 0;
                if let Some(&n) = prefixes.iter().find(|&&n| g & all_r == (n..nr).map(bit).sum::<u64>()) {
                    let key = id(&rk[..n]);
                    let blank = || vec![Scalar::Empty; ns];
                    let slot = if c_grouped { cells.entry((key, key_text(&ck))).or_insert_with(blank) } else { row_totals.entry(key).or_insert_with(blank) };
                    place(slot, &slots, vals);
                    continue;
                }
                match (nr > 0 && r_grouped, c_grouped) {
                    (true, true) => {
                        let slot = cells.entry((id(&rk), key_text(&ck))).or_insert_with(|| vec![Scalar::Empty; ns]);
                        place(slot, &slots, vals);
                    }
                    (true, false) => {
                        let slot = row_totals.entry(id(&rk)).or_insert_with(|| {
                            row_keys.push(rk.clone());
                            vec![Scalar::Empty; ns]
                        });
                        place(slot, &slots, vals);
                    }
                    (false, true) => {
                        let slot = col_totals.entry(key_text(&ck)).or_insert_with(|| {
                            col_keys.push(ck.clone());
                            vec![Scalar::Empty; ns]
                        });
                        place(slot, &slots, vals);
                    }
                    (false, false) => place(&mut grand, &slots, vals),
                }
            }
        }
        if let Some(program) = &calculated {
            for slot in cells.values_mut().chain(row_totals.values_mut()).chain(col_totals.values_mut()).chain([&mut grand]) {
                // A blank sum counts as 0, as in Excel.
                let sums: Vec<f64> = slot.drain(nv..).map(|v| if let Scalar::Number(n) = v { n } else { 0.0 }).collect();
                let results = program.evaluate(&sums);
                for (cell, v) in slot.iter_mut().zip(&def.values) {
                    if let Some(step) = def.calculated_of(v).and_then(|k| program.step(k)) {
                        *cell = match results[step] {
                            Ok(n) => Scalar::Number(n),
                            Err(e) => Scalar::Error(e.into()),
                        };
                    }
                }
            }
        }
        self.pivot_layout_grid(def, row_keys, col_keys, cells, row_totals, col_totals, grand)
    }

    /// One pivot query: GROUPING SETS give the cells, row and column totals
    /// and the grand total. Each row is the fields, the grouping id, then the
    /// aggregates.
    fn pivot_rows(&mut self, q: &[String], nr: usize, has_c: bool, prefixes: &[usize], aggs_sql: &str, table: &str) -> Result<Vec<Vec<Scalar>>> {
        let fields = q;
        let rset = q[..nr].join(", ");
        let mut sets = Vec::new();
        if has_c {
            sets.push(format!("({})", q.join(", ")));
            if nr > 0 {
                sets.push(format!("({rset})"));
            }
            sets.push(format!("({})", q[nr]));
        } else if nr > 0 {
            sets.push(format!("({rset})"));
        }
        for &n in prefixes {
            let group = q[..n].join(", ");
            if has_c {
                sets.push(format!("({group}, {})", q[nr]));
            }
            sets.push(format!("({group})"));
        }
        sets.push("()".into());
        let grouping = if fields.is_empty() { "0".to_string() } else { format!("GROUPING({})", q.join(", ")) };
        let select_fields = if q.is_empty() { String::new() } else { format!("{}, ", q.join(", ")) };
        let sql = format!(
            "SELECT {select_fields}{grouping} AS _g, {aggs_sql} FROM {table} GROUP BY GROUPING SETS ({})",
            sets.join(", ")
        );
        let (_, rows, _) = self.data().rows(&sql, &[], 5_000_000)?;
        Ok(rows)
    }

    #[allow(clippy::too_many_arguments)]
    fn pivot_layout_grid(
        &mut self,
        def: &PivotDef,
        mut row_keys: Vec<Vec<Scalar>>,
        mut col_keys: Vec<Scalar>,
        mut cells: HashMap<(String, String), Vec<Scalar>>,
        mut row_totals: HashMap<String, Vec<Scalar>>,
        mut col_totals: HashMap<String, Vec<Scalar>>,
        mut grand: Vec<Scalar>,
    ) -> Result<PivotGrid> {
        let nr = def.rows.len();
        let has_c = def.columns.is_some();
        let nv = def.values.len().max(1);
        let id = |vals: &[Scalar]| vals.iter().map(key_text).collect::<Vec<_>>().join("\u{1f}");
        // Fields of weekdays, months or a custom list are in that order, as in Excel.
        let lists = self.lists();
        let orders: Vec<_> = (0..row_keys.first().map_or(0, Vec::len))
            .map(|i| crate::custom_lists::ListOrder::of_field(&lists, row_keys.iter().map(|k| &k[i])))
            .collect();
        let by_list = |order: &Option<crate::custom_lists::ListOrder>, x: &Scalar, y: &Scalar| {
            let place = |v| order.as_ref().and_then(|o| o.place(v)).unwrap_or(usize::MAX);
            place(x).cmp(&place(y)).then_with(|| compare_keys(x, y))
        };
        row_keys.sort_by(|a, b| {
            a.iter().zip(b.iter()).zip(&orders).map(|((x, y), l)| by_list(l, x, y)).find(|o| *o != Ordering::Equal).unwrap_or(Ordering::Equal)
        });
        let column_order = crate::custom_lists::ListOrder::of_field(&lists, col_keys.iter());
        self.note_pivot_lists(def.id, orders.iter().chain([&column_order]).flatten().map(|o| o.list()));
        col_keys.sort_by(|a, b| by_list(&column_order, a, b));
        // Sorting by a value's row total (stable, so ties keep label order), then the top N.
        // Collapsed groups sort by their own totals, so they are sorted as groups.
        if def.has_subtotals() || (def.has_collapsed() && def.sort.is_some()) {
            let sort = def.sort.filter(|s| s.value < nv);
            crate::pivot_subtotals::sort_groups(&mut row_keys, |group| {
                let n = match row_totals.get(&id(group)).and_then(|v| v.get(sort?.value)) {
                    Some(Scalar::Number(n)) => *n,
                    _ => f64::NEG_INFINITY,
                };
                Some(if sort?.descending { -n } else { n })
            });
        } else if let Some(sort) = def.sort.filter(|s| s.value < nv) {
            let total = |k: &Vec<Scalar>| match row_totals.get(&id(k)).and_then(|v| v.get(sort.value)) {
                Some(Scalar::Number(n)) => *n,
                _ => f64::NEG_INFINITY,
            };
            row_keys.sort_by(|a, b| {
                let o = total(a).partial_cmp(&total(b)).unwrap_or(Ordering::Equal);
                if sort.descending { o.reverse() } else { o }
            });
        }
        if let Some(top) = def.top.filter(|t| *t > 0) {
            row_keys.truncate(top as usize);
        }
        // Sorted by the values themselves; what the cells show comes after.
        show_values_as(def, &row_keys, &col_keys, &mut cells, &mut row_totals, &mut col_totals, &mut grand);

        let labels: Vec<String> = if def.values.is_empty() {
            vec!["개수".into()]
        } else {
            def.value_labels()
        };
        let label_cols = nr.max(1);
        let mut out: Vec<Vec<Scalar>> = Vec::new();
        let text = |s: &str| Scalar::Text(s.to_string());
        let mut subtotal_rows = Vec::new();
        let lines = crate::pivot_subtotals::lines(def, &row_keys);
        let header_rows;
        if has_c {
            // Caption row: value label and "열 레이블".
            let mut cap = vec![Scalar::Empty; label_cols];
            cap[0] = text(if nv == 1 { &labels[0] } else { "값" });
            cap.push(text("열 레이블"));
            out.push(cap);
            let mut head: Vec<Scalar> =
                if nr > 0 { def.rows.iter().map(|r| text(&def.field_label(r))).collect() } else { vec![Scalar::Empty] };
            for ck in &col_keys {
                for l in &labels {
                    head.push(if nv == 1 { Scalar::Text(key_text(ck)) } else { text(&format!("{} - {l}", key_text(ck))) });
                }
            }
            for l in &labels {
                head.push(if nv == 1 { text("총합계") } else { text(&format!("전체 {l}")) });
            }
            out.push(head);
            header_rows = 2;
            if nr > 0 {
                for line in &lines {
                    let rk = line.key;
                    if line.subtotal {
                        subtotal_rows.push(out.len() as i32);
                    }
                    let mut line = line.labels(nr);
                    for ck in &col_keys {
                        match cells.get(&(id(rk), key_text(ck))) {
                            Some(v) => line.extend(v.iter().cloned()),
                            None => line.extend(std::iter::repeat_n(Scalar::Empty, nv)),
                        }
                    }
                    line.extend(row_totals.get(&id(rk)).cloned().unwrap_or_else(|| vec![Scalar::Empty; nv]));
                    out.push(line);
                }
            }
            let mut total = vec![Scalar::Empty; label_cols];
            total[0] = text(if nr > 0 { "총합계" } else { &labels[0] });
            for ck in &col_keys {
                total.extend(col_totals.get(&key_text(ck)).cloned().unwrap_or_else(|| vec![Scalar::Empty; nv]));
            }
            total.extend(grand.iter().cloned());
            out.push(total);
        } else {
            let mut head: Vec<Scalar> =
                if nr > 0 { def.rows.iter().map(|r| text(&def.field_label(r))).collect() } else { vec![] };
            head.extend(labels.iter().map(|l| text(l)));
            out.push(head);
            header_rows = 1;
            for line in &lines {
                let rk = line.key;
                if line.subtotal {
                    subtotal_rows.push(out.len() as i32);
                }
                let mut line = line.labels(nr);
                line.extend(row_totals.get(&id(rk)).cloned().unwrap_or_else(|| vec![Scalar::Empty; nv]));
                out.push(line);
            }
            let mut total = if nr > 0 { vec![Scalar::Empty; nr] } else { vec![] };
            if nr > 0 {
                total[0] = text("총합계");
            }
            total.extend(grand.iter().cloned());
            out.push(total);
        }
        Ok(PivotGrid { cells: out, header_rows, label_cols: if nr == 0 && !has_c { 0 } else { label_cols as i32 }, total_row: true, subtotal_rows })
    }
}

pub(crate) const PIVOT_TABLE: &str = "_cellx_pivot_source";

/// A date field's group (year, quarter, month) as SQL. Dates from a sheet
/// range are Excel serial numbers; from a data sheet, dates.
pub(crate) fn date_group_sql(f: &str, group: DateGroup) -> String {
    let d = format!(
        "(CASE WHEN TRY_CAST({f} AS DOUBLE) IS NOT NULL AND TRY_CAST(CAST({f} AS VARCHAR) AS DATE) IS NULL \
         THEN DATE '1899-12-30' + CAST(floor(TRY_CAST({f} AS DOUBLE)) AS INTEGER) ELSE TRY_CAST({f} AS DATE) END)"
    );
    match group {
        DateGroup::Year => format!("CAST(year({d}) AS VARCHAR)"),
        DateGroup::Quarter => format!("CAST(year({d}) AS VARCHAR) || '-Q' || CAST(quarter({d}) AS VARCHAR)"),
        DateGroup::Month => format!("printf('%02d', month({d}))"),
        DateGroup::YearMonth => format!("strftime({d}, '%Y-%m')"),
    }
}

/// 값 표시 형식: replaces the values that have one by what their cells show,
/// over the rows and columns in the order they are laid out. Percentages are
/// of the totals the pivot shows; an item without rows is 0%. A running total
/// has no total along its own field (blank, as in Excel) and starts again for
/// each combination of the other fields. The groups of the outer row fields
/// (`PivotDef::group_prefixes`) are rows like the others here.
fn show_values_as(
    def: &PivotDef,
    row_keys: &[Vec<Scalar>],
    col_keys: &[Scalar],
    cells: &mut HashMap<(String, String), Vec<Scalar>>,
    row_totals: &mut HashMap<String, Vec<Scalar>>,
    col_totals: &mut HashMap<String, Vec<Scalar>>,
    grand: &mut [Scalar],
) {
    if def.values.iter().all(|v| v.show_as.is_none()) {
        return;
    }
    let nv = def.values.len();
    let join = |vals: &[Scalar]| vals.iter().map(key_text).collect::<Vec<_>>().join("\u{1f}");
    // The rows, then the groups of each prefix from the innermost out.
    let mut levels: Vec<Vec<&[Scalar]>> = vec![row_keys.iter().map(Vec::as_slice).collect()];
    for &n in def.group_prefixes().iter().rev() {
        let mut seen = HashSet::new();
        levels.push(row_keys.iter().map(|k| &k[..n]).filter(|k| seen.insert(join(k))).collect());
    }
    let rows: Vec<String> = levels.iter().flatten().map(|k| join(k)).collect();
    let cols: Vec<String> = col_keys.iter().map(key_text).collect();
    let blank = || vec![Scalar::Empty; nv];
    // Cells without rows also show something (0%, or the running total so far).
    for r in &rows {
        for c in &cols {
            cells.entry((r.clone(), c.clone())).or_insert_with(blank);
        }
    }
    let ratio = |v: &Scalar, of: &Scalar| match (v, of) {
        (Scalar::Error(_), _) => v.clone(),
        (_, Scalar::Error(_)) => of.clone(),
        (Scalar::Number(_), Scalar::Number(d)) if *d == 0.0 => Scalar::Error("#DIV/0!".into()),
        (Scalar::Number(n), Scalar::Number(d)) => Scalar::Number(n / d),
        (Scalar::Empty, Scalar::Number(d)) if *d != 0.0 => Scalar::Number(0.0),
        _ => Scalar::Empty,
    };
    for (k, v) in def.values.iter().enumerate() {
        match &v.show_as {
            None => {}
            Some(ShowAs::RunningTotal { field }) => {
                // Adds a value to a running total; a blank shows the total so far.
                let run = |sum: &mut Scalar, v: &mut Scalar| {
                    *sum = match (&*sum, &*v) {
                        (Scalar::Error(_), _) | (_, Scalar::Empty) => sum.clone(),
                        (Scalar::Number(a), Scalar::Number(b)) => Scalar::Number(a + b),
                        _ => v.clone(),
                    };
                    *v = sum.clone();
                };
                if let Some(at) = def.rows.iter().position(|f| f.eq_ignore_ascii_case(field)) {
                    // The row's other fields: each combination runs on its own,
                    // apart from the other levels (their keys are of other
                    // lengths). A group of fields outside the running one has
                    // no total, like the grand total.
                    let others: Vec<String> = levels
                        .iter()
                        .flatten()
                        .map(|key| format!("{}\u{1e}", key.len()) + &join(&key.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, x)| x.clone()).collect::<Vec<_>>()))
                        .collect();
                    for c in &cols {
                        let mut sums: HashMap<&str, Scalar> = HashMap::new();
                        for ((r, other), key) in rows.iter().zip(&others).zip(levels.iter().flatten()) {
                            if let Some(slot) = cells.get_mut(&(r.clone(), c.clone())) {
                                if at < key.len() {
                                    run(sums.entry(other).or_insert(Scalar::Empty), &mut slot[k]);
                                } else {
                                    slot[k] = Scalar::Empty;
                                }
                            }
                        }
                        if let Some(slot) = col_totals.get_mut(c) {
                            slot[k] = Scalar::Empty;
                        }
                    }
                    let mut sums: HashMap<&str, Scalar> = HashMap::new();
                    for ((r, other), key) in rows.iter().zip(&others).zip(levels.iter().flatten()) {
                        if let Some(slot) = row_totals.get_mut(r) {
                            if at < key.len() {
                                run(sums.entry(other).or_insert(Scalar::Empty), &mut slot[k]);
                            } else {
                                slot[k] = Scalar::Empty;
                            }
                        }
                    }
                } else if def.columns.as_ref().is_some_and(|f| f.eq_ignore_ascii_case(field)) {
                    for r in &rows {
                        let mut sum = Scalar::Empty;
                        for c in &cols {
                            if let Some(slot) = cells.get_mut(&(r.clone(), c.clone())) {
                                run(&mut sum, &mut slot[k]);
                            }
                        }
                        if let Some(slot) = row_totals.get_mut(r) {
                            slot[k] = Scalar::Empty;
                        }
                    }
                    let mut sum = Scalar::Empty;
                    for c in &cols {
                        if let Some(slot) = col_totals.get_mut(c) {
                            run(&mut sum, &mut slot[k]);
                        }
                    }
                } else {
                    // A base field no longer on the pivot: #N/A, as in Excel.
                    let na = Scalar::Error("#N/A".into());
                    for slot in cells.values_mut().chain(row_totals.values_mut()).chain(col_totals.values_mut()) {
                        slot[k] = na.clone();
                    }
                    grand[k] = na;
                    continue;
                }
                grand[k] = Scalar::Empty;
            }
            Some(ShowAs::PercentOfParentRow) => {
                // Rows before the groups they are in, whose own values they need.
                for (r, key) in rows.iter().zip(levels.iter().flatten()) {
                    let parent = (key.len() > 1).then(|| join(&key[..key.len() - 1]));
                    for c in &cols {
                        let of = match &parent {
                            Some(p) => cells.get(&(p.clone(), c.clone())),
                            None => col_totals.get(c),
                        };
                        let of = of.map_or(Scalar::Empty, |s| s[k].clone());
                        if let Some(slot) = cells.get_mut(&(r.clone(), c.clone())) {
                            slot[k] = ratio(&slot[k], &of);
                        }
                    }
                    let of = match &parent {
                        Some(p) => row_totals.get(p).map_or(Scalar::Empty, |s| s[k].clone()),
                        None => grand[k].clone(),
                    };
                    if let Some(slot) = row_totals.get_mut(r) {
                        slot[k] = ratio(&slot[k], &of);
                    }
                }
                for slot in col_totals.values_mut().map(|s| &mut s[k]).chain([&mut grand[k]]) {
                    *slot = ratio(slot, slot);
                }
            }
            Some(percent) => {
                // With one column field, a column's parent is the row's total.
                let of_row = matches!(percent, ShowAs::PercentOfRow | ShowAs::PercentOfParentColumn);
                let all = grand[k].clone();
                let total = |m: &HashMap<String, Vec<Scalar>>, key: &str| m.get(key).map_or(Scalar::Empty, |s| s[k].clone());
                for ((r, c), slot) in cells.iter_mut() {
                    let of = match percent {
                        _ if of_row => total(row_totals, r),
                        ShowAs::PercentOfColumn => total(col_totals, c),
                        _ => all.clone(),
                    };
                    slot[k] = ratio(&slot[k], &of);
                }
                for slot in row_totals.values_mut() {
                    let of = if of_row { slot[k].clone() } else { all.clone() };
                    slot[k] = ratio(&slot[k], &of);
                }
                for slot in col_totals.values_mut() {
                    let of = if *percent == ShowAs::PercentOfColumn { slot[k].clone() } else { all.clone() };
                    slot[k] = ratio(&slot[k], &of);
                }
                grand[k] = ratio(&all, &all);
            }
        }
    }
}

fn sum_sql(field: &str) -> String {
    format!("SUM(TRY_CAST({} AS DOUBLE))", quote_ident(field))
}

/// A pivot value's aggregate over its field's column in the pivot source.
fn agg_sql(v: &PivotValue) -> String {
    let f = quote_ident(&v.field);
    match v.agg {
        Aggregate::Count => format!("COUNT({f})"),
        Aggregate::Sum => sum_sql(&v.field),
        Aggregate::Average => format!("AVG(TRY_CAST({f} AS DOUBLE))"),
        Aggregate::Max => format!("MAX(TRY_CAST({f} AS DOUBLE))"),
        Aggregate::Min => format!("MIN(TRY_CAST({f} AS DOUBLE))"),
        // DAX DISTINCTCOUNT: the blank value counts as one more.
        Aggregate::CountDistinct => format!("(COUNT(DISTINCT {f}) + MAX(CASE WHEN {f} IS NULL THEN 1 ELSE 0 END))"),
    }
}

struct PivotGrid {
    cells: Vec<Vec<Scalar>>,
    header_rows: i32,
    label_cols: i32,
    total_row: bool,
    /// Rows of subtotals, from the first one of `cells`.
    subtotal_rows: Vec<i32>,
}

pub(crate) fn header_names_pub(wb: &Workbook, sheet: u32, row: i32, c0: i32, c1: i32) -> Vec<String> {
    header_names(wb, sheet, row, c0, c1)
}

fn header_names(wb: &Workbook, sheet: u32, row: i32, c0: i32, c1: i32) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for c in c0..=c1 {
        let raw = wb.model().get_formatted_cell_value(sheet, row, c).unwrap_or_default();
        let mut name = if raw.trim().is_empty() { format!("열{}", c - c0 + 1) } else { raw.trim().to_string() };
        let base = name.clone();
        let mut n = 2;
        while names.iter().any(|x| x.eq_ignore_ascii_case(&name)) {
            name = format!("{base}{n}");
            n += 1;
        }
        names.push(name);
    }
    names
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn imported_chart_formatting_is_kept_when_the_chart_changes() {
        use std::io::{Read, Write};
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(0, &[(1, 1, "a".into()), (1, 2, "b".into()), (2, 1, "x".into()), (2, 2, "1".into()), (3, 1, "y".into()), (3, 2, "3".into())]).unwrap();
        let c = wb.add_chart(0, ChartKind::Line, CellRange { r0: 1, c0: 1, r1: 3, c1: 2 }).unwrap();
        let mut c2 = c.clone();
        c2.trendline = true;
        wb.update_chart(c2).unwrap();
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("c.xlsx");
        wb.save_xlsx(&path).unwrap();
        // Formatting CellX does not draw, as Excel would write it, plus a style part.
        let bytes = std::fs::read(&path).unwrap();
        let mut zin = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..zin.len() {
            let mut f = zin.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            let mut data = Vec::new();
            f.read_to_end(&mut data).unwrap();
            if name == "xl/charts/chart1.xml" {
                data = String::from_utf8(data).unwrap().replace("<c:roundedCorners val=\"0\"/>", "<c:roundedCorners val=\"0\"/><c:style val=\"42\"/>").into_bytes();
            }
            if name == "[Content_Types].xml" {
                data = String::from_utf8(data).unwrap().replace("</Types>", "<Override PartName=\"/xl/charts/style1.xml\" ContentType=\"application/vnd.ms-office.chartstyle+xml\"/></Types>").into_bytes();
            }
            out.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            out.write_all(&data).unwrap();
        }
        out.start_file("xl/charts/style1.xml", zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(b"<cs:chartStyle xmlns:cs=\"http://schemas.microsoft.com/office/drawing/2012/chartStyle\" id=\"227\"/>").unwrap();
        out.start_file("xl/charts/_rels/chart1.xml.rels", zip::write::SimpleFileOptions::default()).unwrap();
        out.write_all(br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.microsoft.com/office/2011/relationships/chartStyle" Target="style1.xml"/></Relationships>"#).unwrap();
        let patched = out.finish().unwrap().into_inner();
        std::fs::write(&path, patched).unwrap();
        let chart_part = |p: &std::path::Path, name: &str| -> Option<String> {
            let mut z = zip::ZipArchive::new(std::fs::File::open(p).unwrap()).unwrap();
            let mut s = String::new();
            z.by_name(name).ok()?.read_to_string(&mut s).ok()?;
            Some(s)
        };
        let mut back = Workbook::open_xlsx(&path).unwrap();
        let bc = back.charts(0)[0].clone();
        assert!(bc.trendline);
        // Moving it keeps the formatting.
        let mut moved = bc.clone();
        moved.anchor.row += 3;
        back.update_chart(moved.clone()).unwrap();
        let p2 = dir.join("c2.xlsx");
        back.save_xlsx(&p2).unwrap();
        let x = chart_part(&p2, "xl/charts/chart1.xml").unwrap();
        assert!(x.contains("c:style val=\"42\""));
        let rels = chart_part(&p2, "xl/charts/_rels/chart1.xml.rels").unwrap();
        assert!(rels.contains("chartStyle"));
        let style = rels.split("Target=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
        assert!(chart_part(&p2, &format!("xl/charts/{style}")).is_some());
        // Changing what it shows changes only that.
        let mut titled = moved;
        titled.title = "매출".into();
        back.update_chart(titled).unwrap();
        back.save_xlsx(&p2).unwrap();
        let x = chart_part(&p2, "xl/charts/chart1.xml").unwrap();
        assert!(x.contains("c:style val=\"42\"") && x.contains("매출") && x.contains("c:trendline"));
    }
    use crate::extras::PivotValue;

    fn sample() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let rows = [
            ["지역", "상품", "금액"],
            ["서울", "A", "100"],
            ["부산", "A", "50"],
            ["서울", "B", "30"],
            ["서울", "A", "20"],
        ];
        let mut cells = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            for (j, v) in r.iter().enumerate() {
                cells.push((i as i32 + 1, j as i32 + 1, v.to_string()));
            }
        }
        wb.set_inputs(0, &cells).unwrap();
        wb
    }

    #[test]
    fn memos_follow_rows_and_undo() {
        let mut wb = Workbook::new().unwrap();
        wb.set_memo(0, 3, 2, Some("확인 필요")).unwrap();
        wb.insert_rows(0, 1, 2).unwrap();
        assert_eq!(wb.memos(0).unwrap()[0].row, 5);
        wb.undo().unwrap();
        assert_eq!(wb.memos(0).unwrap()[0].row, 3);
        wb.undo().unwrap();
        assert!(wb.memos(0).unwrap().is_empty());
    }

    #[test]
    fn paste_values_and_transpose() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "2").unwrap();
        wb.set_input(0, 1, 2, "=A1*10").unwrap();
        wb.copy(0, CellRange { r0: 1, c0: 1, r1: 1, c1: 2 }, false).unwrap();
        let opts = PasteSpecial { what: PasteWhat::Values, op: PasteOp::None, skip_blanks: false, transpose: true };
        wb.paste_special(0, 3, 1, opts).unwrap();
        assert_eq!(wb.input(0, 3, 1).unwrap(), "2");
        assert_eq!(wb.input(0, 4, 1).unwrap(), "20");
        // Formulas transposed move their references to the new place.
        let opts = PasteSpecial { what: PasteWhat::Formulas, op: PasteOp::None, skip_blanks: false, transpose: true };
        wb.paste_special(0, 3, 3, opts).unwrap();
        assert_eq!(wb.input(0, 4, 3).unwrap(), "=C3*10");
        // Multiply: target 5 × copied 2.
        wb.set_input(0, 6, 1, "5").unwrap();
        wb.copy(0, CellRange { r0: 1, c0: 1, r1: 1, c1: 1 }, false).unwrap();
        let opts = PasteSpecial { what: PasteWhat::Values, op: PasteOp::Multiply, skip_blanks: false, transpose: false };
        wb.paste_special(0, 6, 1, opts).unwrap();
        assert_eq!(wb.value(0, 6, 1).unwrap(), Scalar::Number(10.0));
    }

    #[test]
    fn pivot_with_rows_columns_and_totals() {
        let mut wb = sample();
        let def = PivotDef {
            id: 0,
            source: PivotSource::Range { range: "A1:C5".into() },
            rows: vec!["지역".into()],
            columns: Some("상품".into()),
            values: vec![PivotValue { field: "금액".into(), agg: Aggregate::Sum, measure: None, show_as: None }],
            calculated: Vec::new(),
            sheet: 0,
            row: 1,
            col: 6,
            extent: (0, 0),
            filters: Vec::new(),
            date_groups: Vec::new(),
            periods: Vec::new(),
            sort: None,
            top: None,
            subtotals: Vec::new(),
            collapsed: Vec::new(),
            excel_items: None,
            lookup: None,
        };
        let def = wb.save_pivot(def, false).unwrap();
        // F1 caption, F2 headers: 지역 | A | B | 총합계; rows 부산, 서울; 총합계.
        assert_eq!(wb.input(0, 2, 7).unwrap(), "A");
        assert_eq!(wb.input(0, 3, 6).unwrap(), "부산");
        assert_eq!(wb.value(0, 4, 7).unwrap(), Scalar::Number(120.0)); // 서울 A
        assert_eq!(wb.value(0, 4, 9).unwrap(), Scalar::Number(150.0)); // 서울 total
        assert_eq!(wb.value(0, 5, 9).unwrap(), Scalar::Number(200.0)); // grand total
        assert_eq!(def.extent, (5, 4));
        // Source changes, refresh picks them up.
        wb.set_input(0, 3, 3, "70").unwrap();
        wb.refresh_pivots().unwrap();
        assert_eq!(wb.value(0, 5, 9).unwrap(), Scalar::Number(220.0));
        assert!(wb.data().table_names().unwrap().is_empty());
    }

    /// A pivot's cells as text, one line per row, blank cells as `.`.
    fn shown(wb: &Workbook, p: &PivotDef) -> Vec<String> {
        (0..p.extent.0)
            .map(|r| {
                (0..p.extent.1)
                    .map(|c| wb.model().get_formatted_cell_value(p.sheet, p.row + r, p.col + c).unwrap())
                    .map(|t| if t.is_empty() { ".".to_string() } else { t })
                    .collect::<Vec<_>>()
                    .join("|")
            })
            .collect()
    }

    #[test]
    fn pivot_values_show_as_percentages_and_running_totals() {
        let mut wb = Workbook::new().unwrap();
        // 부산 sells no B.
        let rows = [["지역", "상품", "금액"], ["서울", "A", "40"], ["부산", "A", "60"], ["서울", "B", "60"], ["대구", "A", "20"], ["대구", "B", "20"]];
        let cells: Vec<_> = rows.iter().enumerate()
            .flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (i as i32 + 1, j as i32 + 1, v.to_string())))
            .collect();
        wb.set_inputs(0, &cells).unwrap();
        let value = |show_as| PivotValue { field: "금액".into(), agg: Aggregate::Sum, measure: None, show_as };
        let base = PivotDef {
            id: 0,
            source: PivotSource::Range { range: "Sheet1!A1:C6".into() },
            rows: vec!["지역".into()],
            columns: Some("상품".into()),
            values: vec![],
            calculated: Vec::new(),
            sheet: 0,
            row: 1,
            col: 8,
            extent: (0, 0),
            filters: vec![],
            date_groups: vec![],
            periods: Vec::new(),
            sort: None,
            top: None,
            subtotals: Vec::new(),
            collapsed: Vec::new(),
            excel_items: None,
            lookup: None,
        };
        let mut id = 0;
        let mut show = |wb: &mut Workbook, def: PivotDef| {
            let p = wb.save_pivot(PivotDef { id, ..def }, false).unwrap();
            id = p.id;
            shown(wb, &p)
        };
        let one = |s: ShowAs| PivotDef { values: vec![value(Some(s))], ..base.clone() };
        let run = |f: &str| ShowAs::RunningTotal { field: f.into() };
        assert_eq!(show(&mut wb, one(ShowAs::PercentOfTotal))[2..], ["대구|10.00%|10.00%|20.00%", "부산|30.00%|0.00%|30.00%", "서울|20.00%|30.00%|50.00%", "총합계|60.00%|40.00%|100.00%"]);
        assert_eq!(show(&mut wb, one(ShowAs::PercentOfColumn))[2..], ["대구|16.67%|25.00%|20.00%", "부산|50.00%|0.00%|30.00%", "서울|33.33%|75.00%|50.00%", "총합계|100.00%|100.00%|100.00%"]);
        assert_eq!(show(&mut wb, one(ShowAs::PercentOfRow))[2..], ["대구|50.00%|50.00%|100.00%", "부산|100.00%|0.00%|100.00%", "서울|40.00%|60.00%|100.00%", "총합계|60.00%|40.00%|100.00%"]);
        // Along the rows: no grand total row; along the columns: no total column.
        assert_eq!(show(&mut wb, one(run("지역")))[2..], ["대구|20|20|40", "부산|80|20|100", "서울|120|80|200", "총합계|.|.|."]);
        assert_eq!(show(&mut wb, one(run("상품")))[2..], ["대구|20|40|.", "부산|60|60|.", "서울|40|100|.", "총합계|120|200|."]);

        // Two row fields: the inner one starts again for each outer item, the
        // outer one runs for each inner item. The value itself stays beside it.
        let two = |s: Option<ShowAs>| PivotDef { rows: vec!["지역".into(), "상품".into()], columns: None, values: vec![value(None), value(s)], ..base.clone() };
        assert_eq!(
            show(&mut wb, two(Some(run("상품")))),
            ["지역|상품|합계 : 금액|합계 : 금액2", "대구|A|20|20", "대구|B|20|40", "부산|A|60|60", "서울|A|40|40", "서울|B|60|100", "총합계|.|200|."]
        );
        assert_eq!(show(&mut wb, two(Some(run("지역"))))[1..], ["대구|A|20|20", "대구|B|20|20", "부산|A|60|80", "서울|A|40|120", "서울|B|60|80", "총합계|.|200|."]);
        assert_eq!(show(&mut wb, two(Some(ShowAs::PercentOfColumn)))[1..3], ["대구|A|20|10.00%", "대구|B|20|10.00%"]);
        // Sorted by value, the total runs in the order shown.
        let sorted = PivotDef { columns: None, values: vec![value(Some(run("지역")))], sort: Some(crate::extras::PivotSort { value: 0, descending: true }), ..base.clone() };
        assert_eq!(show(&mut wb, sorted)[1..], ["서울|100", "부산|160", "대구|200", "총합계|."]);

        // GETPIVOTDATA finds the second value by its own heading.
        show(&mut wb, two(Some(ShowAs::PercentOfTotal)));
        wb.set_input(0, 20, 1, r#"=GETPIVOTDATA("합계 : 금액2",H1,"지역","서울","상품","B")"#).unwrap();
        assert_eq!(wb.value(0, 20, 1).unwrap(), Scalar::Number(0.3));

        // The base field has to be on the pivot.
        assert!(wb.save_pivot(PivotDef { rows: vec!["상품".into()], columns: None, ..one(run("지역")) }, false).is_err());

        // Old projects have no such setting, and it is left out when not used.
        let json = serde_json::to_string(&value(None)).unwrap();
        assert!(!json.contains("show_as"));
        assert_eq!(serde_json::from_str::<PivotValue>(&json).unwrap(), value(None));
        let json = serde_json::to_string(&value(Some(run("지역")))).unwrap();
        assert!(json.contains(r#""show_as":{"kind":"RunningTotal","field":"지역"}"#));
    }

    fn calculated_def(source: PivotSource, calculated: &[(&str, &str)], values: &[(&str, Option<ShowAs>)]) -> PivotDef {
        PivotDef {
            id: 0,
            source,
            rows: vec!["지역".into()],
            columns: None,
            values: values.iter().map(|(f, s)| PivotValue { field: f.to_string(), agg: Aggregate::Sum, measure: None, show_as: s.clone() }).collect(),
            calculated: calculated.iter().map(|(n, f)| PivotCalcField { name: n.to_string(), formula: f.to_string() }).collect(),
            sheet: 0,
            row: 1,
            col: 8,
            extent: (0, 0),
            filters: vec![],
            date_groups: vec![],
            periods: Vec::new(),
            sort: None,
            top: None,
            subtotals: Vec::new(),
            collapsed: Vec::new(),
            excel_items: None,
            lookup: None,
        }
    }

    /// 대구 sells only A and has no 매출 there.
    fn sales_and_costs() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let rows = [
            ["지역", "상품", "매출", "비용", "단위 가격"],
            ["서울", "A", "100", "60", "2"],
            ["서울", "B", "300", "140", "3"],
            ["부산", "A", "50", "50", "1"],
            ["서울", "A", "100", "100", "5"],
            ["부산", "B", "50", "0", "4"],
            ["대구", "A", "", "10", "0"],
        ];
        let cells: Vec<_> = rows.iter().enumerate()
            .flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (i as i32 + 1, j as i32 + 1, v.to_string())))
            .collect();
        wb.set_inputs(0, &cells).unwrap();
        wb
    }

    fn sales_range() -> PivotSource {
        PivotSource::Range { range: "Sheet1!A1:E7".into() }
    }

    #[test]
    fn calculated_fields_work_on_the_sums_of_every_cell_and_total() {
        let mut wb = sales_and_costs();
        let calc = [("이익", "=매출 - 비용"), ("이익 률", "이익 / 매출"), ("가격 합", "'단위 가격' * 2")];
        let def = calculated_def(sales_range(), &calc, &[("매출", None), ("이익", None), ("이익 률", None), ("가격 합", None)]);
        let p = wb.save_pivot(def, false).unwrap();
        // The ratio of the sums, not a sum of ratios; a zero sum gives an error in its cell alone.
        assert_eq!(
            shown(&wb, &p),
            [
                "지역|합계 : 매출|합계 : 이익|합계 : 이익 률|합계 : 가격 합",
                "대구|.|-10.00|#DIV/0!|0.00",
                "부산|100.00|50.00|0.50|10.00",
                "서울|500.00|200.00|0.40|20.00",
                "총합계|600.00|240.00|0.40|30.00",
            ]
        );
        assert_eq!(p.calculated[0].formula, "매출 - 비용");
        assert_eq!(wb.value(0, 2, 11).unwrap(), Scalar::Error("#DIV/0!".into()));

        // Column totals too; items without rows stay blank.
        let columns = PivotDef { id: p.id, columns: Some("상품".into()), ..calculated_def(sales_range(), &calc[..1], &[("이익", None)]) };
        let p = wb.save_pivot(columns, false).unwrap();
        assert_eq!(shown(&wb, &p)[2..], ["대구|-10|.|-10", "부산|0|50|50", "서울|40|160|200", "총합계|30|210|240"]);
        wb.set_input(0, 30, 1, r#"=GETPIVOTDATA("이익",H1,"지역","서울","상품","B")"#).unwrap();
        assert_eq!(wb.value(0, 30, 1).unwrap(), Scalar::Number(160.0));

        // A formula without fields, and 개수 is always the sum.
        let mut five = PivotDef { id: p.id, ..calculated_def(sales_range(), &[("다섯", "5")], &[("다섯", None)]) };
        five.values[0].agg = Aggregate::Count;
        let p = wb.save_pivot(five, false).unwrap();
        assert_eq!(shown(&wb, &p), ["지역|합계 : 다섯", "대구|5", "부산|5", "서울|5", "총합계|5"]);
    }

    #[test]
    fn calculated_fields_show_as_percentages_and_sort_rows() {
        let mut wb = sales_and_costs();
        let mut def = calculated_def(
            sales_range(),
            &[("이익", "매출 - 비용")],
            &[("이익", None), ("이익", Some(ShowAs::PercentOfTotal)), ("이익", Some(ShowAs::RunningTotal { field: "지역".into() }))],
        );
        def.sort = Some(crate::extras::PivotSort { value: 0, descending: true });
        def.filters = vec![PivotFilter { field: "지역".into(), values: vec!["서울".into(), "부산".into()] }];
        let p = wb.save_pivot(def, false).unwrap();
        assert_eq!(
            shown(&wb, &p),
            ["지역|합계 : 이익|합계 : 이익2|합계 : 이익3", "서울|200|80.00%|200", "부산|50|20.00%|250", "총합계|250|100.00%|."]
        );
    }

    #[test]
    fn calculated_fields_of_a_data_sheet() {
        let mut wb = Workbook::new().unwrap();
        wb.data().create_table_from_sql("sales", r#"SELECT * FROM (VALUES ('서울', 100, 60), ('서울', 300, 140), ('부산', 0, 5)) t("지역", "Unit Sales", "비용")"#).unwrap();
        let def = calculated_def(PivotSource::Table { name: "sales".into() }, &[("이익률", "('unit sales' - 비용) / 'unit sales'")], &[("이익률", None)]);
        let p = wb.save_pivot(def, false).unwrap();
        assert_eq!(p.calculated[0].formula, "('Unit Sales' - 비용) / 'Unit Sales'");
        assert_eq!(shown(&wb, &p)[1..], ["부산|#DIV/0!", "서울|0.50", "총합계|0.49"]);
    }

    #[test]
    fn wrong_calculated_fields_are_not_saved() {
        let mut wb = sales_and_costs();
        for (name, formula) in [("매출", "비용"), ("이익", "매출 - 없음"), ("이익", "이익 + 1"), ("이익", "")] {
            let def = calculated_def(sales_range(), &[(name, formula)], &[("비용", None)]);
            assert!(wb.check_pivot_calculated(&def).is_err());
            assert!(wb.save_pivot(def, false).is_err(), "{name} = {formula}");
        }
        assert!(wb.pivots().is_empty());
        let model = calculated_def(PivotSource::Model, &[("이익", "1")], &[]);
        assert!(wb.check_pivot_calculated(&model).is_err());

        // A date group leaves nothing to sum.
        let mut grouped = calculated_def(sales_range(), &[("이익", "비용 + 매출")], &[("이익", None)]);
        grouped.rows = vec!["비용".into()];
        grouped.date_groups = vec![crate::extras::PivotDateGroup { field: "비용".into(), group: DateGroup::Year }];
        assert!(wb.save_pivot(grouped, false).unwrap_err().to_string().contains("날짜 그룹"));

        // Older projects have no calculated fields, and none are written then.
        let json = serde_json::to_string(&calculated_def(sales_range(), &[], &[("매출", None)])).unwrap();
        assert!(!json.contains("calculated"));
        assert!(serde_json::from_str::<PivotDef>(&json).unwrap().calculated.is_empty());
    }

    #[test]
    fn percentages_of_a_zero_total_are_div_errors() {
        let mut wb = Workbook::new().unwrap();
        let cells = [(1, 1, "k"), (1, 2, "v"), (2, 1, "a"), (2, 2, "5"), (3, 1, "b"), (3, 2, "-5")];
        wb.set_inputs(0, &cells.map(|(r, c, v)| (r, c, v.to_string()))).unwrap();
        let def = PivotDef {
            id: 0,
            source: PivotSource::Range { range: "Sheet1!A1:B3".into() },
            rows: vec!["k".into()],
            columns: None,
            values: vec![PivotValue { field: "v".into(), agg: Aggregate::Sum, measure: None, show_as: Some(ShowAs::PercentOfTotal) }],
            calculated: Vec::new(),
            sheet: 0,
            row: 1,
            col: 5,
            extent: (0, 0),
            filters: vec![],
            date_groups: vec![],
            periods: Vec::new(),
            sort: None,
            top: None,
            subtotals: Vec::new(),
            collapsed: Vec::new(),
            excel_items: None,
            lookup: None,
        };
        let p = wb.save_pivot(def, false).unwrap();
        assert_eq!(shown(&wb, &p)[1..], ["a|#DIV/0!", "b|#DIV/0!", "총합계|#DIV/0!"]);
    }

    #[test]
    fn getpivotdata_finds_values_in_cellx_pivots() {
        let mut wb = sample();
        let def = PivotDef {
            id: 0,
            source: PivotSource::Range { range: "A1:C5".into() },
            rows: vec!["지역".into()],
            columns: Some("상품".into()),
            values: vec![PivotValue { field: "금액".into(), agg: Aggregate::Sum, measure: None, show_as: None }],
            calculated: Vec::new(),
            sheet: 0,
            row: 1,
            col: 6,
            extent: (0, 0),
            filters: Vec::new(),
            date_groups: Vec::new(),
            periods: Vec::new(),
            sort: None,
            top: None,
            subtotals: Vec::new(),
            collapsed: Vec::new(),
            excel_items: None,
            lookup: None,
        };
        wb.save_pivot(def, false).unwrap();
        let formulas = [
            (10, r#"=GETPIVOTDATA("금액",F1,"지역","서울","상품","A")"#),
            (11, r#"=GETPIVOTDATA("합계 : 금액",$G$4)"#),
            (12, r#"=GETPIVOTDATA("Sum of 금액",F1,"지역","서울")"#),
            (13, r#"=GETPIVOTDATA("금액",F1,"상품","b")"#),
            (14, r#"=GETPIVOTDATA("금액",F1,"지역","대구")"#),
            (15, r#"=GETPIVOTDATA("금액",A1,"지역","서울")"#),
            (16, r#"=GETPIVOTDATA("수량",F1)"#),
            (17, r#"=GETPIVOTDATA("금액",F1,"지역","부산","상품","B")"#),
        ];
        for (r, f) in formulas {
            wb.set_input(0, r, 1, f).unwrap();
        }
        let n = |wb: &Workbook, r| wb.value(0, r, 1).unwrap();
        assert_eq!(n(&wb, 10), Scalar::Number(120.0));
        assert_eq!(n(&wb, 11), Scalar::Number(200.0));
        assert_eq!(n(&wb, 12), Scalar::Number(150.0));
        assert_eq!(n(&wb, 13), Scalar::Number(30.0));
        for r in 14..=17 {
            assert_eq!(n(&wb, r), Scalar::Error("#REF!".into()), "row {r}");
        }
        // The value follows the table when it is refreshed.
        wb.set_input(0, 2, 3, "200").unwrap();
        wb.refresh_pivots().unwrap();
        assert_eq!(n(&wb, 10), Scalar::Number(220.0));
        assert_eq!(n(&wb, 11), Scalar::Number(300.0));
    }

    #[test]
    fn getpivotdata_reads_pivots_laid_out_by_excel() {
        use ironcalc_base::{PivotLayout, PivotLine};
        let line = |offset: i32, items: &[(&str, &str)]| PivotLine {
            offset,
            items: items.iter().map(|(f, i)| (f.to_string(), i.to_string())).collect(),
            data: None,
        };
        // POI 54436.xlsx: compact form, one row field, cells as Excel left them.
        let mut wb = Workbook::new().unwrap();
        let cells = [
            (1, 1, "Category"), (1, 2, "Score"),
            (2, 1, "Category 1"), (2, 2, "2"), (3, 1, "Category 2"), (3, 2, "3"), (4, 1, "Category 1"), (4, 2, "4"),
            (8, 1, "Row Labels"), (8, 2, "Sum of Score"),
            (9, 1, "Category 1"), (9, 2, "6"), (10, 1, "Category 2"), (10, 2, "3"), (11, 1, "Grand Total"), (11, 2, "9"),
        ];
        wb.set_inputs(0, &cells.iter().map(|(r, c, v)| (*r, *c, v.to_string())).collect::<Vec<_>>()).unwrap();
        wb.set_pivots(vec![PivotDef {
            id: 1,
            source: PivotSource::Range { range: "Sheet1!A1:B4".into() },
            rows: vec!["Category".into()],
            columns: None,
            values: vec![PivotValue { field: "Score".into(), agg: Aggregate::Sum, measure: None, show_as: None }],
            calculated: Vec::new(),
            sheet: 0,
            row: 8,
            col: 1,
            extent: (4, 2),
            filters: Vec::new(),
            date_groups: Vec::new(),
            periods: Vec::new(),
            sort: None,
            top: None,
            subtotals: Vec::new(),
            collapsed: Vec::new(),
            excel_items: Some(PivotLayout {
                data_fields: vec![vec!["Sum of Score".into(), "Score".into()]],
                row_fields: vec!["Category".into()],
                column_fields: Vec::new(),
                rows: vec![line(1, &[("Category", "Category 1")]), line(2, &[("Category", "Category 2")]), line(3, &[])],
                columns: vec![line(1, &[])],
                date_groups: Vec::new(),
            }),
            lookup: None,
        }]);
        wb.set_input(0, 13, 1, r#"=GETPIVOTDATA("Sum of Score",A8, "Category", "Category 1")"#).unwrap();
        wb.set_input(0, 14, 1, r#"=GETPIVOTDATA("Score",B10)"#).unwrap();
        wb.set_input(0, 15, 1, r#"=GETPIVOTDATA("Sum of Score",A8,"Category","Grand Total")"#).unwrap();
        assert_eq!(wb.value(0, 13, 1).unwrap(), Scalar::Number(6.0));
        assert_eq!(wb.value(0, 14, 1).unwrap(), Scalar::Number(9.0));
        assert_eq!(wb.value(0, 15, 1).unwrap(), Scalar::Error("#REF!".into()));
        // Rows inserted above move the table; its items go with it.
        wb.insert_rows(0, 1, 1).unwrap();
        assert_eq!(wb.value(0, 14, 1).unwrap(), Scalar::Number(6.0));
        // A project keeps Excel's items: the cells are still Excel's.
        let pivots: Vec<PivotDef> = serde_json::from_str(&serde_json::to_string(&wb.pivots()).unwrap()).unwrap();
        assert!(pivots[0].lookup.is_none() && pivots[0].excel_items.is_some());
        wb.set_pivots(pivots);
        assert!(wb.pivots()[0].lookup.is_some());
        assert_eq!(wb.value(0, 15, 1).unwrap(), Scalar::Number(9.0));
    }

    #[test]
    fn pivots_filter_group_dates_and_keep_the_top_rows() {
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(0, &[
            (1, 1, "지역".into()), (1, 2, "날짜".into()), (1, 3, "금액".into()),
            (2, 1, "서울".into()), (2, 2, "2026-01-15".into()), (2, 3, "100".into()),
            (3, 1, "서울".into()), (3, 2, "2026-02-10".into()), (3, 3, "50".into()),
            (4, 1, "부산".into()), (4, 2, "2026-01-20".into()), (4, 3, "70".into()),
            (5, 1, "대구".into()), (5, 2, "2026-04-01".into()), (5, 3, "30".into()),
            (6, 1, "제주".into()), (6, 2, "2026-04-05".into()), (6, 3, "500".into()),
        ]).unwrap();
        let base = |rows: Vec<String>, col: i32| PivotDef {
            id: 0,
            source: PivotSource::Range { range: "A1:C6".into() },
            rows,
            columns: None,
            values: vec![PivotValue { field: "금액".into(), agg: Aggregate::Sum, measure: None, show_as: None }],
            calculated: Vec::new(),
            sheet: 0,
            row: 1,
            col,
            extent: (0, 0),
            filters: Vec::new(),
            date_groups: Vec::new(),
            periods: Vec::new(),
            sort: None,
            top: None,
            subtotals: Vec::new(),
            collapsed: Vec::new(),
            excel_items: None,
            lookup: None,
        };
        let grid = |wb: &Workbook, col: i32, rows: i32| -> Vec<(String, Scalar)> {
            (1..=rows).map(|r| (wb.value(0, r, col).unwrap().display(), wb.value(0, r, col + 1).unwrap())).collect()
        };

        let mut by_quarter = base(vec!["날짜".into()], 6);
        by_quarter.date_groups = vec![crate::extras::PivotDateGroup { field: "날짜".into(), group: crate::extras::DateGroup::Quarter }];
        let by_quarter = wb.save_pivot(by_quarter, false).unwrap();
        let q = grid(&wb, 6, by_quarter.extent.0);
        assert!(q.contains(&("2026-Q1".into(), Scalar::Number(220.0))), "{q:?}");
        assert!(q.contains(&("2026-Q2".into(), Scalar::Number(530.0))), "{q:?}");
        // GETPIVOTDATA finds a quarter by a date in it.
        wb.set_input(0, 20, 1, r#"=GETPIVOTDATA("금액",F1,"날짜",DATE(2026,5,10))"#).unwrap();
        wb.set_input(0, 21, 1, r#"=GETPIVOTDATA("금액",F1,"날짜","2026-Q1")"#).unwrap();
        assert_eq!(wb.value(0, 20, 1).unwrap(), Scalar::Number(530.0));
        assert_eq!(wb.value(0, 21, 1).unwrap(), Scalar::Number(220.0));

        let mut top = base(vec!["지역".into()], 10);
        top.filters = vec![crate::extras::PivotFilter { field: "지역".into(), values: vec!["서울".into(), "부산".into(), "제주".into()] }];
        top.sort = Some(crate::extras::PivotSort { value: 0, descending: true });
        top.top = Some(2);
        let top = wb.save_pivot(top, false).unwrap();
        let t = grid(&wb, 10, top.extent.0);
        let labels: Vec<&str> = t.iter().map(|(l, _)| l.as_str()).collect();
        let seoul = labels.iter().position(|l| *l == "서울").unwrap();
        let jeju = labels.iter().position(|l| *l == "제주").unwrap();
        assert!(jeju < seoul, "sorted by total, largest first: {t:?}");
        assert!(!labels.contains(&"부산") && !labels.contains(&"대구"), "top 2 of the filtered rows: {t:?}");
        assert_eq!(t.last().unwrap().1, Scalar::Number(720.0), "the grand total covers the filtered rows: {t:?}");

        assert_eq!(wb.pivot_field_values(&top, "지역").unwrap(), vec!["대구", "부산", "서울", "제주"]);
        assert!(wb.data().table_names().unwrap().is_empty());
    }

    /// sales(sid, cid, pid, amount, day) → customers(cid, region), sales → products(pid, category).
    /// Customer 99 is not in customers, one sale has no customer, customer 12 has no sales.
    pub(crate) fn model_book() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let d = wb.data();
        d.create_table_from_sql(
            "sales",
            "SELECT sid, cid, pid, amount, CAST(day AS DATE) AS day FROM (VALUES
               (1, 10, 'p1', 5.0::DOUBLE, '2026-01-05'), (2, 10, 'p2', 7.0, '2026-02-10'),
               (3, 11, 'p1', 1.0, '2026-04-01'), (4, 99, 'p1', 2.0, '2026-01-20'),
               (5, NULL, 'p2', 4.0, '2026-05-01')) AS t(sid, cid, pid, amount, day)",
        )
        .unwrap();
        d.create_table_from_sql("customers", "SELECT * FROM (VALUES (10, '서울'), (11, '부산'), (12, '서울')) AS t(cid, region)")
            .unwrap();
        d.create_table_from_sql("products", "SELECT * FROM (VALUES ('p1', 'A'), ('p2', 'B')) AS t(pid, category)").unwrap();
        wb.add_relationship("sales", "cid", "customers", "cid").unwrap();
        wb.add_relationship("sales", "pid", "products", "pid").unwrap();
        wb
    }

    pub(crate) fn model_pivot(rows: &[&str], columns: Option<&str>, values: &[(&str, Aggregate)], col: i32) -> PivotDef {
        PivotDef {
            id: 0,
            source: PivotSource::Model,
            rows: rows.iter().map(|r| r.to_string()).collect(),
            columns: columns.map(str::to_string),
            values: values.iter().map(|(f, agg)| PivotValue { field: f.to_string(), agg: *agg, measure: None, show_as: None }).collect(),
            calculated: Vec::new(),
            sheet: 0,
            row: 1,
            col,
            extent: (0, 0),
            filters: Vec::new(),
            date_groups: Vec::new(),
            periods: Vec::new(),
            sort: None,
            top: None,
            subtotals: Vec::new(),
            collapsed: Vec::new(),
            excel_items: None,
            lookup: None,
        }
    }

    fn cells(wb: &Workbook, p: &PivotDef) -> Vec<Vec<String>> {
        (0..p.extent.0)
            .map(|r| (0..p.extent.1).map(|c| wb.value(p.sheet, p.row + r, p.col + c).unwrap().display()).collect())
            .collect()
    }

    #[test]
    fn model_fields_parse_and_print() {
        use crate::extras::{model_field, parse_model_field};
        let tc = |t: &str, c: &str| Some((t.to_string(), c.to_string()));
        assert_eq!(parse_model_field("sales[amount]"), tc("sales", "amount"));
        assert_eq!(parse_model_field(" '판매 표'[금액] "), tc("판매 표", "금액"));
        assert_eq!(parse_model_field("'it''s'[a]]b]"), tc("it's", "a]b"));
        for bad in ["amount", "sales[]", "[amount]", "sales[a]b]", "'sales[amount]", "sales[amount"] {
            assert_eq!(parse_model_field(bad), None, "{bad}");
        }
        assert_eq!(model_field("sales", "amount"), "sales[amount]");
        assert_eq!(model_field("판매_2", "금액"), "판매_2[금액]");
        assert_eq!(model_field("it's x", "a]b"), "'it''s x'[a]]b]");
        assert_eq!(parse_model_field(&model_field("it's x", "a]b")), tc("it's x", "a]b"));
    }

    #[test]
    fn model_pivot_merges_queries_per_base_table() {
        let mut wb = model_book();
        let fields = wb.pivot_fields(&PivotSource::Model, 0).unwrap();
        assert!(fields.contains(&"customers[region]".to_string()) && fields.contains(&"sales[amount]".to_string()));
        // Sales values and a customers value side by side: two queries, one row per region of either.
        let p = model_pivot(
            &["customers[region]"],
            None,
            &[("sales[amount]", Aggregate::Sum), ("sales[cid]", Aggregate::CountDistinct), ("Customers[CID]", Aggregate::Count)],
            1,
        );
        let p = wb.save_pivot(p, false).unwrap();
        assert_eq!(
            cells(&wb, &p),
            vec![
                // Two `cid` columns from different tables keep their table in the heading.
                vec!["region", "합계 : amount", "고유 개수 : sales[cid]", "개수 : customers[cid]"],
                vec!["부산", "1", "1", "1"],
                vec!["서울", "12", "1", "2"],
                // Sales whose customer is missing (99) or empty: their own item.
                // Distinct customers there: 99 and the blank one (DISTINCTCOUNT counts the blank).
                vec!["(비어 있음)", "6", "2", ""],
                vec!["총합계", "19", "4", "3"],
            ]
        );
        // GETPIVOTDATA finds fields by their column name.
        wb.set_input(0, 30, 1, r#"=GETPIVOTDATA("amount",A1,"region","서울")"#).unwrap();
        assert_eq!(wb.value(0, 30, 1).unwrap(), Scalar::Number(12.0));

        // Rows and a column from two dimension tables, counted over the fact table that reaches both.
        let p = model_pivot(&["customers[region]"], Some("products[category]"), &[], 10);
        let p = wb.save_pivot(p, false).unwrap();
        assert_eq!(
            cells(&wb, &p),
            vec![
                vec!["개수", "열 레이블", "", ""],
                vec!["region", "A", "B", "총합계"],
                vec!["부산", "1", "", "1"],
                vec!["서울", "1", "1", "2"],
                vec!["(비어 있음)", "1", "1", "2"],
                vec!["총합계", "3", "2", "5"],
            ]
        );
    }

    #[test]
    fn model_pivot_values_show_as_percentages_and_running_totals() {
        let mut wb = model_book();
        let mut p = model_pivot(&["customers[region]"], None, &[("sales[amount]", Aggregate::Sum); 3], 1);
        p.values[1].show_as = Some(ShowAs::PercentOfTotal);
        p.values[2].show_as = Some(ShowAs::RunningTotal { field: "Customers[Region]".into() });
        let p = wb.save_pivot(p, false).unwrap();
        // Spelled as the data sheet spells it.
        assert_eq!(p.values[2].show_as, Some(ShowAs::RunningTotal { field: "customers[region]".into() }));
        assert_eq!(
            shown(&wb, &p),
            [
                "region|합계 : amount|합계 : amount2|합계 : amount3",
                "부산|1|5.26%|1",
                "서울|12|63.16%|13",
                "(비어 있음)|6|31.58%|19",
                "총합계|19|100.00%|.",
            ]
        );
    }

    #[test]
    fn model_pivot_filter_values_include_unmatched_keys() {
        let mut wb = model_book();
        // sales has an unknown customer and a blank one: the list offers the blank item.
        let p = model_pivot(&[], None, &[("sales[amount]", Aggregate::Sum)], 1);
        assert_eq!(wb.pivot_field_values(&p, "customers[region]").unwrap(), vec!["", "부산", "서울"]);
        let none = model_pivot(&[], None, &[], 1);
        assert_eq!(wb.pivot_field_values(&none, "customers[region]").unwrap(), vec!["", "부산", "서울"]);
        // Every sale has a product, and a value of the field's own table adds nothing.
        assert_eq!(wb.pivot_field_values(&p, "products[category]").unwrap(), vec!["A", "B"]);
        let own = model_pivot(&[], None, &[("customers[cid]", Aggregate::Count)], 1);
        assert_eq!(wb.pivot_field_values(&own, "customers[region]").unwrap(), vec!["부산", "서울"]);
    }

    #[test]
    fn model_pivot_refuses_fields_a_value_cannot_reach() {
        let mut wb = model_book();
        // customers cannot reach products (relationships lead from sales).
        let p = model_pivot(&["products[category]"], None, &[("sales[amount]", Aggregate::Sum), ("customers[cid]", Aggregate::Count)], 1);
        let e = wb.save_pivot(p, false).unwrap_err().to_string();
        assert!(e.contains("닿지 않습니다") && e.contains("customers"), "{e}");
        // A filter on an unreachable table fails too.
        let mut p = model_pivot(&["customers[region]"], None, &[("customers[cid]", Aggregate::Count)], 1);
        p.filters = vec![crate::extras::PivotFilter { field: "products[category]".into(), values: vec!["A".into()] }];
        assert!(wb.save_pivot(p, false).unwrap_err().to_string().contains("닿지 않습니다"));
        // Fields must be table[column] and exist.
        let p = model_pivot(&["region"], None, &[("sales[amount]", Aggregate::Sum)], 1);
        assert!(wb.save_pivot(p, false).unwrap_err().to_string().contains("표[열]"));
        let p = model_pivot(&["customers[nope]"], None, &[("sales[amount]", Aggregate::Sum)], 1);
        assert!(matches!(wb.save_pivot(p, false), Err(CellxError::UnknownColumn(_))));
        let p = model_pivot(&["nope[x]"], None, &[("sales[amount]", Aggregate::Sum)], 1);
        assert!(matches!(wb.save_pivot(p, false), Err(CellxError::UnknownTable(_))));
        assert!(wb.pivots().is_empty());
        // Distinct count belongs to data model pivots.
        wb.set_inputs(0, &[(1, 1, "k".into()), (2, 1, "a".into()), (3, 1, "a".into())]).unwrap();
        let mut p = model_pivot(&[], None, &[("k", Aggregate::CountDistinct)], 1);
        p.source = PivotSource::Range { range: "A1:A3".into() };
        assert!(wb.save_pivot(p, false).unwrap_err().to_string().contains("데이터 모델"));
    }

    #[test]
    fn model_pivot_keeps_filters_date_groups_sorting_and_top() {
        let mut wb = model_book();
        let mut p = model_pivot(&["sales[day]"], None, &[("sales[amount]", Aggregate::Sum)], 1);
        p.date_groups = vec![crate::extras::PivotDateGroup { field: "sales[day]".into(), group: DateGroup::YearMonth }];
        p.filters = vec![crate::extras::PivotFilter { field: "products[category]".into(), values: vec!["A".into()] }];
        let p = wb.save_pivot(p, false).unwrap();
        assert_eq!(
            cells(&wb, &p),
            vec![vec!["day", "합계 : amount"], vec!["2026-01", "7"], vec!["2026-04", "1"], vec!["총합계", "8"]]
        );
        // Sorted by the total, smallest first, and the top one kept; the grand total covers the filtered rows.
        let mut p2 = p.clone();
        p2.sort = Some(crate::extras::PivotSort { value: 0, descending: false });
        p2.top = Some(1);
        let p2 = wb.save_pivot(p2, false).unwrap();
        assert_eq!(cells(&wb, &p2), vec![vec!["day", "합계 : amount"], vec!["2026-04", "1"], vec!["총합계", "8"]]);
        // An empty filter value picks the sales whose customer is missing.
        let mut p3 = model_pivot(&["products[category]"], None, &[("sales[amount]", Aggregate::Sum)], 10);
        p3.filters = vec![crate::extras::PivotFilter { field: "customers[region]".into(), values: vec!["".into()] }];
        let p3 = wb.save_pivot(p3, false).unwrap();
        assert_eq!(cells(&wb, &p3), vec![vec!["category", "합계 : amount"], vec!["A", "2"], vec!["B", "4"], vec!["총합계", "6"]]);
        assert_eq!(wb.pivot_field_values(&p3, "customers[region]").unwrap(), vec!["", "부산", "서울"]);
        // Refreshing after the dimension table changes reads it again.
        wb.data().execute_internal("UPDATE customers SET region = '대구' WHERE cid = 11").unwrap();
        wb.refresh_pivots().unwrap();
        let p = wb.pivots().into_iter().find(|x| x.col == 10).unwrap();
        assert_eq!(cells(&wb, &p)[3], vec!["총합계", "6"]);
    }

    #[test]
    fn combo_chart_and_secondary_axis_round_trip_through_xlsx() {
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(0, &[
            (1, 1, "월".into()), (1, 2, "매출".into()), (1, 3, "이익률".into()),
            (2, 1, "1월".into()), (2, 2, "1200".into()), (2, 3, "12".into()),
            (3, 1, "2월".into()), (3, 2, "1500".into()), (3, 3, "15".into()),
            (4, 1, "3월".into()), (4, 2, "1800".into()), (4, 3, "18".into()),
        ]).unwrap();
        let mut chart = wb.add_chart(0, ChartKind::Column, CellRange { r0: 1, c0: 1, r1: 4, c1: 3 }).unwrap();
        chart.series_kinds = vec![None, Some(ChartKind::Line)];
        chart.secondary_axis_series = vec![1];
        chart.secondary_axis_min = Some(0.0);
        chart.secondary_axis_max = Some(20.0);
        wb.update_chart(chart).unwrap();

        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("combo.xlsx");
        wb.save_xlsx(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let imported = crate::ooxml::read_charts(&bytes);
        assert_eq!(imported.len(), 1);
        assert_eq!(imported[0].kind, ChartKind::Column);
        assert_eq!(imported[0].series_kinds, vec![None, Some(ChartKind::Line)]);
        assert_eq!(imported[0].secondary_axis_series, vec![1]);
        assert_eq!(imported[0].secondary_axis_min, Some(0.0));
        assert_eq!(imported[0].secondary_axis_max, Some(20.0));
        let xml = imported[0].raw.as_deref().unwrap();
        assert!(xml.contains("<c:lineChart>"));
        assert!(xml.contains("<c:valAx><c:axId val=\"333333333\"/>"));
        assert!(xml.contains("<c:min val=\"0\"/>"));
        assert!(xml.contains("<c:max val=\"20\"/>"));

        let reopened = Workbook::open_xlsx(&path).unwrap();
        let charts = reopened.charts(0);
        assert_eq!(charts.len(), 1);
        assert_eq!(charts[0].series_kinds, vec![None, Some(ChartKind::Line)]);
        assert_eq!(charts[0].secondary_axis_series, vec![1]);
        assert_eq!(charts[0].secondary_axis_min, Some(0.0));
        assert_eq!(charts[0].secondary_axis_max, Some(20.0));
    }

    #[test]
    fn combo_series_keep_their_order_and_the_secondary_axis_has_its_own_category_axis() {
        let mut wb = Workbook::new().unwrap();
        wb.set_inputs(0, &[
            (1, 1, "월".into()), (1, 2, "매출".into()), (1, 3, "이익률".into()), (1, 4, "비용".into()),
            (2, 1, "1월".into()), (2, 2, "1200".into()), (2, 3, "12".into()), (2, 4, "900".into()),
            (3, 1, "2월".into()), (3, 2, "1500".into()), (3, 3, "15".into()), (3, 4, "1000".into()),
            (4, 1, "3월".into()), (4, 2, "1800".into()), (4, 3, "18".into()), (4, 4, "1100".into()),
            (5, 1, "4월".into()), (5, 2, "1700".into()), (5, 3, "16".into()), (5, 4, "1050".into()),
        ]).unwrap();
        let mut chart = wb.add_chart(0, ChartKind::Column, CellRange { r0: 1, c0: 1, r1: 5, c1: 4 }).unwrap();
        assert!(!chart.series_in_rows, "three series, one per column");
        // The middle series is the odd one out, so the file groups it after the other two.
        chart.series_kinds = vec![None, Some(ChartKind::Line), None];
        chart.secondary_axis_series = vec![1];
        wb.update_chart(chart).unwrap();

        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("combo-order.xlsx");
        wb.save_xlsx(&path).unwrap();
        let imported = crate::ooxml::read_charts(&std::fs::read(&path).unwrap());
        assert_eq!(imported[0].series_kinds, vec![None, Some(ChartKind::Line), None]);
        assert_eq!(imported[0].secondary_axis_series, vec![1]);
        let xml = imported[0].raw.as_deref().unwrap();
        assert!(xml.contains(r#"<c:lineChart><c:grouping val="standard"/>"#));
        assert!(xml.contains(r#"<c:axId val="444444444"/><c:axId val="333333333"/></c:lineChart>"#));
        assert!(xml.contains(r#"<c:catAx><c:axId val="444444444"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="1"/>"#));
        assert!(xml.contains(r#"<c:crossAx val="444444444"/><c:crosses val="max"/>"#));

        let reopened = Workbook::open_xlsx(&path).unwrap();
        let charts = reopened.charts(0);
        assert_eq!(charts[0].series_kinds, vec![None, Some(ChartKind::Line), None]);
        assert_eq!(charts[0].secondary_axis_series, vec![1]);
    }

    #[test]
    fn stacked_charts_labels_and_axis_titles_round_trip_through_xlsx() {
        use crate::extras::ChartGrouping;
        let mut wb = Workbook::new().unwrap();
        let rows = [["", "x", "y"], ["a", "1", "2"], ["b", "3", "4"], ["c", "5", "6"]];
        let cells: Vec<_> = rows.iter().enumerate()
            .flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (i as i32 + 1, j as i32 + 1, v.to_string())))
            .collect();
        wb.set_inputs(0, &cells).unwrap();
        let mut chart = wb.add_chart(0, ChartKind::Column, CellRange { r0: 1, c0: 1, r1: 4, c1: 3 }).unwrap();
        assert_eq!((chart.grouping, chart.data_labels), (ChartGrouping::Clustered, false));
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("stacked.xlsx");

        use ChartKind::*;
        // (kind, grouping, in the file, label position)
        let cases = [
            (Column, ChartGrouping::Clustered, Some("clustered"), Some("outEnd")),
            (Column, ChartGrouping::Stacked, Some("stacked"), Some("ctr")),
            (Bar, ChartGrouping::Percent, Some("percentStacked"), Some("ctr")),
            (Line, ChartGrouping::Stacked, Some("stacked"), Some("t")),
            (Line, ChartGrouping::Clustered, Some("standard"), Some("t")),
            (Area, ChartGrouping::Percent, Some("percentStacked"), None),
            (Scatter, ChartGrouping::Clustered, None, Some("t")),
            (Pie, ChartGrouping::Clustered, None, Some("inEnd")),
            (Doughnut, ChartGrouping::Clustered, None, None),
        ];
        for (kind, grouping, in_file, label_pos) in cases {
            chart.kind = kind;
            chart.grouping = grouping;
            chart.data_labels = true;
            chart.trendline = true;
            chart.category_axis_title = "분기 <1>".into();
            chart.value_axis_title = "매출 & 비용".into();
            wb.update_chart(chart.clone()).unwrap();
            wb.save_xlsx(&path).unwrap();
            let xml = crate::ooxml::read_charts(&std::fs::read(&path).unwrap())[0].raw.clone().unwrap();
            let doc = roxmltree::Document::parse(&xml).unwrap();
            let vals = |tag: &str| doc.descendants().filter(|n| n.has_tag_name(tag)).filter_map(|n| n.attribute("val")).collect::<Vec<_>>();
            assert_eq!(vals("grouping").first().copied(), in_file, "{kind:?}");
            assert_eq!(vals("dLblPos").first().copied(), label_pos, "{kind:?}");
            // Schema order: labels before the trendline and the data, titles before the number format.
            for ser in doc.descendants().filter(|n| n.has_tag_name("ser")) {
                let names: Vec<_> = ser.children().map(|n| n.tag_name().name()).collect();
                let at = |t: &str| names.iter().position(|n| *n == t);
                assert!(at("dLbls") < at("trendline").or(at("cat")).or(at("xVal")), "{names:?}");
                let trend = grouping == ChartGrouping::Clustered && !matches!(kind, Pie | Doughnut);
                assert_eq!(at("trendline").is_some(), trend, "{kind:?}");
            }
            for axis in doc.descendants().filter(|n| n.tag_name().name().ends_with("Ax") && n.children().any(|c| c.has_tag_name("title"))) {
                let names: Vec<_> = axis.children().map(|n| n.tag_name().name()).collect();
                let at = |t: &str| names.iter().position(|n| *n == t).unwrap();
                assert!(at("axPos") < at("title") && at("title") < at("numFmt"), "{names:?}");
            }

            let back = Workbook::open_xlsx(&path).unwrap().charts(0).remove(0);
            let axes = !matches!(kind, Pie | Doughnut);
            assert_eq!((back.kind, back.grouping, back.data_labels), (kind, grouping, true));
            assert_eq!(back.category_axis_title, if axes { "분기 <1>" } else { "" });
            assert_eq!(back.value_axis_title, if axes { "매출 & 비용" } else { "" });
        }

        // A stacked chart with a line on the secondary axis: only its own kind is stacked.
        chart.kind = Column;
        chart.grouping = ChartGrouping::Stacked;
        chart.trendline = false;
        chart.series_kinds = vec![None, Some(Line)];
        chart.secondary_axis_series = vec![1];
        wb.update_chart(chart.clone()).unwrap();
        wb.save_xlsx(&path).unwrap();
        let xml = crate::ooxml::read_charts(&std::fs::read(&path).unwrap())[0].raw.clone().unwrap();
        assert!(xml.contains(r#"<c:lineChart><c:grouping val="standard"/>"#));
        assert!(xml.contains(r#"<c:overlap val="100"/>"#));
        let back = Workbook::open_xlsx(&path).unwrap().charts(0).remove(0);
        assert_eq!((back.grouping, back.series_kinds, back.secondary_axis_series), (ChartGrouping::Stacked, vec![None, Some(Line)], vec![1]));
        assert_eq!((back.category_axis_title.as_str(), back.value_axis_title.as_str()), ("분기 <1>", "매출 & 비용"));
    }

    /// Projects saved before these settings existed open as before.
    #[test]
    fn a_chart_without_the_newer_settings_is_read() {
        let old = r#"{"id":1,"sheet":0,"kind":"Column","title":"","range":"A1:B2","series_in_rows":false,"legend":true,
            "anchor":{"row":1,"col":1,"dx":0.0,"dy":0.0,"width":1.0,"height":1.0}}"#;
        let chart: Chart = serde_json::from_str(old).unwrap();
        assert_eq!((chart.grouping, chart.data_labels), (Default::default(), false));
        assert!(chart.category_axis_title.is_empty() && chart.value_axis_title.is_empty());
    }

    #[test]
    fn charts_leave_out_hidden_rows_and_columns() {
        let mut wb = Workbook::new().unwrap();
        let rows = [["", "x", "y"], ["a", "1", "2"], ["b", "3", "4"], ["c", "5", "6"]];
        let cells: Vec<_> = rows.iter().enumerate()
            .flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (i as i32 + 1, j as i32 + 1, v.to_string())))
            .collect();
        wb.set_inputs(0, &cells).unwrap();
        let chart = wb.add_chart(0, ChartKind::Column, CellRange { r0: 1, c0: 1, r1: 4, c1: 3 }).unwrap();
        assert!(!chart.show_hidden);
        let data = wb.chart_data(chart.id).unwrap();
        assert_eq!((data.hidden_series.len(), data.hidden_points.len()), (0, 0));

        // Row 3 ("b") and column C ("y") hidden: Excel draws neither.
        wb.set_hidden(0, crate::refs::Axis::Row, 3, 3, true).unwrap();
        wb.set_hidden(0, crate::refs::Axis::Column, 3, 3, true).unwrap();
        let data = wb.chart_data(chart.id).unwrap();
        assert_eq!(data.categories, vec!["a", "b", "c"]);
        assert_eq!(data.hidden_points, vec![1]);
        assert_eq!(data.hidden_series, vec![1]);

        // Saved as plotVisOnly 1 with every point in the cache, as Excel does.
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("hidden.xlsx");
        wb.save_xlsx(&path).unwrap();
        let xml = crate::ooxml::read_charts(&std::fs::read(&path).unwrap())[0].raw.clone().unwrap();
        assert!(xml.contains(r#"<c:plotVisOnly val="1"/>"#));
        assert!(xml.contains(r#"<c:ptCount val="3"/>"#));

        // 숨겨진 셀 데이터 표시: everything drawn, kept through xlsx.
        wb.update_chart(Chart { show_hidden: true, ..chart.clone() }).unwrap();
        let data = wb.chart_data(chart.id).unwrap();
        assert_eq!((data.hidden_series.len(), data.hidden_points.len()), (0, 0));
        wb.save_xlsx(&path).unwrap();
        let back = Workbook::open_xlsx(&path).unwrap();
        assert!(back.charts(0)[0].show_hidden);
        let xml = crate::ooxml::read_charts(&std::fs::read(&path).unwrap())[0].raw.clone().unwrap();
        assert!(xml.contains(r#"<c:plotVisOnly val="0"/>"#));
        let data = back.chart_data(back.charts(0)[0].id).unwrap();
        assert!(data.hidden_series.is_empty() && data.hidden_points.is_empty());
    }

    #[test]
    fn charts_round_trip_through_xlsx() {
        let mut wb = sample();
        let chart = wb.add_chart(0, ChartKind::Column, CellRange { r0: 1, c0: 2, r1: 5, c1: 3 }).unwrap();
        let data = wb.chart_data(chart.id).unwrap();
        assert_eq!(data.series.len(), 1);
        assert_eq!(data.series[0].name, "금액");
        assert_eq!(data.categories, vec!["A", "A", "B", "A"]);
        wb.set_memo(0, 1, 1, Some("메모")).unwrap();
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("c.xlsx");
        wb.save_xlsx(&path).unwrap();
        let back = Workbook::open_xlsx(&path).unwrap();
        let charts = back.charts(0);
        assert_eq!(charts.len(), 1);
        assert_eq!(charts[0].kind, ChartKind::Column);
        assert_eq!(charts[0].range, "B1:C5");
        assert_eq!(charts[0].anchor.row, 1);
        assert_eq!(charts[0].anchor.col, 5);
        assert!((charts[0].anchor.width - 480.0).abs() < 1.0);
        assert_eq!(back.memos(0).unwrap()[0].text, "메모");
    }

    /// `CELLX_SAMPLE=/tmp/x.xlsx cargo test --workspace -- --ignored write_sample` writes a
    /// workbook with a chart, a memo and a pivot table for checking in Excel or LibreOffice.
    #[test]
    #[ignore]
    fn write_sample() {
        let Ok(path) = std::env::var("CELLX_SAMPLE") else { return };
        let mut wb = sample();
        wb.add_chart(0, ChartKind::Column, CellRange { r0: 1, c0: 2, r1: 5, c1: 3 }).unwrap();
        let mut line = wb.add_chart(0, ChartKind::Pie, CellRange { r0: 1, c0: 2, r1: 5, c1: 3 }).unwrap();
        line.anchor.row = 17;
        wb.update_chart(line).unwrap();
        wb.set_memo(0, 2, 1, Some("본사 포함")).unwrap();
        wb.toggle_auto_filter(0, CellRange { r0: 1, c0: 1, r1: 5, c1: 3 }).unwrap();
        wb.set_filter_column(
            0,
            crate::datatools::ColumnFilter { col: 1, values: Some(vec!["서울".into()]), conditions: vec![], and: true, color: None },
        )
        .unwrap();
        let v = crate::datatools::Validation {
            sheet: 0,
            range: String::new(),
            kind: crate::datatools::ValidationKind::List,
            op: crate::datatools::ValidationOp::Between,
            formula1: "\"A,B,C\"".into(),
            formula2: String::new(),
            allow_blank: true,
            in_cell_dropdown: true,
            show_input: false,
            input_title: String::new(),
            input_message: String::new(),
            show_error: true,
            error_style: crate::datatools::ErrorStyle::Stop,
            error_title: String::new(),
            error_message: String::new(),
        };
        wb.set_validation(0, CellRange { r0: 2, c0: 2, r1: 5, c1: 2 }, v).unwrap();
        wb.group(0, crate::refs::Axis::Row, 3, 4).unwrap();
        wb.group(0, crate::refs::Axis::Column, 2, 2).unwrap();
        wb.toggle_group(0, crate::refs::Axis::Row, 3, 1, true).unwrap();
        let mut ps = wb.page_setup(0);
        ps.landscape = true;
        ps.fit = crate::sheetopts::FitMode::Width;
        ps.title_rows = Some((1, 1));
        ps.row_breaks = vec![4];
        ps.page_numbers = true;
        wb.set_page_setup(ps).unwrap();
        wb.set_locked(0, CellRange { r0: 2, c0: 3, r1: 5, c1: 3 }, false).unwrap();
        wb.protect_sheet(0, Some("abc"), crate::sheetopts::ProtectOptions { auto_filter: true, ..Default::default() }).unwrap();
        wb.add_sheet().unwrap();
        wb.set_inputs(1, &[(1, 1, "품목".into()), (1, 2, "수량".into()), (2, 1, "사과".into()), (2, 2, "3".into()), (3, 1, "배".into()), (3, 2, "5".into())]).unwrap();
        wb.create_table(1, CellRange { r0: 1, c0: 1, r1: 3, c1: 2 }, true, "TableStyleMedium3").unwrap();
        wb.save_xlsx(std::path::Path::new(&path)).unwrap();
    }

    #[test]
    fn conditional_format_shows_in_viewport() {
        let mut wb = sample();
        let rule: CfRuleInput = serde_json::from_str(
            r##"{"type":"CellIs","operator":"GreaterThan","formula":"60","formula2":null,"format":{"font":null,"fill":{"color":"#FFC7CE"},"border":null,"num_fmt":null,"alignment":null},"stop_if_true":false}"##,
        )
        .unwrap();
        wb.add_conditional_format(0, CellRange { r0: 2, c0: 3, r1: 5, c1: 3 }, rule).unwrap();
        let vp = wb.viewport(0, 1, 1, 5, 3).unwrap();
        let fill = |r: i32| vp.cells.iter().find(|c| c.row == r && c.col == 3).and_then(|c| c.style.as_ref()).and_then(|s| s.fill.clone());
        assert_eq!(fill(2).map(|f| f.to_uppercase()), Some("#FFC7CE".into()));
        assert_eq!(fill(3), None);
        wb.clear_conditional_formats(0, None).unwrap();
        assert!(wb.conditional_formats(0).unwrap().is_empty());
    }
}
