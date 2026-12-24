//! 시간 표시 막대 (timeline): filters pivot tables by a period of one of their
//! date fields (삽입 → 시간 표시 막대). The object on the sheet is a [`Slicer`]
//! with [`Timeline`] options, so drawing, report connections, undo and saving
//! are the slicer's; the filter itself is the pivot's [`PivotPeriod`], one date
//! interval applied by the data engine.
//!
//! CellX writes no xlsx timeline parts (x15 `timelines`, `timelineCaches`);
//! timelines are kept in the project file (`slicers.json`).

use ironcalc_base::formatter::lexer::is_likely_date_number_format;
use serde::{Deserialize, Serialize};

use crate::data::ColumnKind;
use crate::datatools::date_serial;
use crate::error::{CellxError, Result};
use crate::extras::{model_field, parse_model_field, Anchor, PivotDef, PivotSource};
use crate::slicers::{Slicer, SlicerView};
use crate::value::Scalar;
use crate::workbook::{RecalcStats, Workbook};

/// Days between the 1900 and 1904 date systems.
const DAYS_1904: i64 = 1462;

/// Only rows whose date field is on a day from `from` to `to` (both included,
/// `yyyy-mm-dd`); times of day count with their day, blanks are left out.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PivotPeriod {
    pub field: String,
    pub from: String,
    pub to: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimeLevel {
    Years,
    Quarters,
    #[default]
    Months,
    Days,
}

/// What a timeline shows besides its caption (Excel's 표시 options).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Timeline {
    #[serde(default)]
    pub level: TimeLevel,
    #[serde(default = "shown")]
    pub header: bool,
    #[serde(default = "shown")]
    pub selection_label: bool,
    #[serde(default = "shown")]
    pub level_picker: bool,
    #[serde(default = "shown")]
    pub scrollbar: bool,
}

fn shown() -> bool {
    true
}

impl Default for Timeline {
    fn default() -> Self {
        Timeline { level: TimeLevel::default(), header: true, selection_label: true, level_picker: true, scrollbar: true }
    }
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct TimelineView {
    /// The selected period.
    pub from: Option<String>,
    pub to: Option<String>,
    /// The first and last date of the field's data.
    pub min: Option<String>,
    pub max: Option<String>,
}

/// `yyyy-mm-dd` of a 1900-system serial number.
pub(crate) fn iso_day(serial: i64) -> String {
    let (y, m, d) = crate::pivotxml::serial_date(serial as f64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// A period as serial numbers of its first and last day.
pub(crate) fn period_days(p: &PivotPeriod) -> Result<(i64, i64)> {
    let day = |t: &str| date_serial(t).map(|v| v as i64).ok_or_else(|| CellxError::Calc(format!("날짜가 올바르지 않습니다: {t}")));
    Ok((day(&p.from)?, day(&p.to)?))
}

/// The condition that `column` (quoted, of the engine type `sql_type`) holds a
/// day of the period. Dates, timestamps and serial numbers are compared as they
/// are, so the engine can skip whole blocks of rows; only text is converted.
pub(crate) fn period_sql(column: &str, sql_type: &str, (from, to): (i64, i64), date1904: bool) -> String {
    let ty = sql_type.to_ascii_uppercase();
    let shift = if date1904 { DAYS_1904 } else { 0 };
    let next = to + 1;
    if ty == "DATE" {
        format!("{column} >= DATE '{}' AND {column} < DATE '{}'", iso_day(from), iso_day(next))
    } else if ty.starts_with("TIMESTAMP") {
        format!("{column} >= TIMESTAMP '{} 00:00:00' AND {column} < TIMESTAMP '{} 00:00:00'", iso_day(from), iso_day(next))
    } else if ["DOUBLE", "FLOAT", "INTEGER", "BIGINT", "HUGEINT", "SMALLINT", "TINYINT"].contains(&ty.as_str()) || ty.starts_with("DECIMAL") {
        format!("{column} >= {} AND {column} < {}", from - shift, next - shift)
    } else {
        let serial = format!("TRY_CAST({column} AS DOUBLE)");
        format!(
            "(CASE WHEN {serial} IS NOT NULL THEN {serial} >= {} AND {serial} < {} \
             ELSE TRY_CAST({column} AS DATE) >= DATE '{}' AND TRY_CAST({column} AS DATE) <= DATE '{}' END)",
            from - shift,
            next - shift,
            iso_day(from),
            iso_day(to)
        )
    }
}

impl Workbook {
    /// The condition of a period on `column` of the rows `from` gives.
    pub(crate) fn period_condition(&mut self, column: &str, from: &str, period: &PivotPeriod) -> Result<String> {
        let days = period_days(period)?;
        let (_, rows, _) = self.data().rows(&format!("SELECT typeof({column}) FROM {from} LIMIT 1"), &[], 1)?;
        // No rows: there is nothing to compare.
        let Some(Scalar::Text(ty)) = rows.first().and_then(|r| r.first()) else { return Ok("FALSE".into()) };
        Ok(period_sql(column, ty, days, self.date1904()))
    }

    /// The source cells of a sheet-range pivot: (sheet, header row, first
    /// column, last data row, field names).
    fn range_fields(&mut self, def: &PivotDef) -> Result<(u32, i32, i32, i32, Vec<String>)> {
        let PivotSource::Range { range } = &def.source else { return Err(CellxError::Calc("범위가 올바르지 않습니다".into())) };
        let (sn, r0, c0, r1, _) = crate::extras::parse_range(range).ok_or_else(|| CellxError::Calc(format!("범위가 올바르지 않습니다: {range}")))?;
        let sheet = self.sheet_index(sn.as_deref(), def.sheet)?;
        let r1 = r1.min(self.dimensions(sheet)?.0.max(r0));
        let fields = self.pivot_fields(&def.source, def.sheet)?;
        Ok((sheet, r0, c0, r1, fields))
    }

    /// The pivot's source fields that hold dates, which can have a timeline.
    pub fn pivot_date_fields(&mut self, pivot: u32) -> Result<Vec<String>> {
        let def = self.pivot_by_id(pivot)?;
        let date = |k: ColumnKind| matches!(k, ColumnKind::Date | ColumnKind::Timestamp);
        match &def.source {
            PivotSource::Table { name } => Ok(self.data().table_info(name)?.columns.into_iter().filter(|c| date(c.kind)).map(|c| c.name).collect()),
            PivotSource::Model => {
                let mut out = Vec::new();
                for t in self.tables()? {
                    out.extend(t.columns.iter().filter(|c| date(c.kind)).map(|c| model_field(&t.name, &c.name)));
                }
                Ok(out)
            }
            PivotSource::Range { .. } => {
                let (sheet, r0, c0, r1, fields) = self.range_fields(&def)?;
                let mut out = Vec::new();
                for (i, name) in fields.into_iter().enumerate() {
                    let col = c0 + i as i32;
                    // The first 200 filled cells: numbers must all be shown as dates.
                    let (mut seen, mut dates, mut other) = (0, 0, 0);
                    for row in (r0 + 1)..=r1 {
                        if seen == 200 {
                            break;
                        }
                        match self.value(sheet, row, col)? {
                            Scalar::Empty => continue,
                            Scalar::Number(n) => {
                                let format = self.model().get_style_for_cell(sheet, row, col)?.num_fmt;
                                if n >= 1.0 && is_likely_date_number_format(&format) {
                                    dates += 1;
                                } else {
                                    other += 1;
                                }
                            }
                            _ => {}
                        }
                        seen += 1;
                    }
                    if dates > 0 && other == 0 {
                        out.push(name);
                    }
                }
                Ok(out)
            }
        }
    }

    fn pivot_by_id(&self, id: u32) -> Result<PivotDef> {
        self.pivots.iter().find(|p| p.id == id).cloned().ok_or_else(|| CellxError::Calc("피벗 테이블이 없습니다".into()))
    }

    /// 삽입 → 시간 표시 막대: a timeline for a date field of the pivot, below it.
    pub fn add_timeline(&mut self, pivot: u32, field: &str, sheet: u32) -> Result<Slicer> {
        let def = self.pivot_by_id(pivot)?;
        let field = self
            .pivot_date_fields(pivot)?
            .into_iter()
            .find(|f| f.eq_ignore_ascii_case(field))
            .ok_or_else(|| CellxError::Calc(format!("날짜 필드가 아닙니다: {field}")))?;
        let caption = match &def.source {
            PivotSource::Model => parse_model_field(&field).map(|(_, c)| c).unwrap_or_else(|| field.clone()),
            _ => field.clone(),
        };
        let name = self.new_slicer_name(&caption).replacen("슬라이서_", "시간_표시_막대_", 1);
        let name = std::iter::once(name.clone())
            .chain((1..).map(|n| format!("{name}{n}")))
            .find(|n| !self.slicers.iter().any(|s| s.name.eq_ignore_ascii_case(n)))
            .unwrap_or(name);
        let n = self.slicers.iter().filter(|s| s.sheet == sheet && s.timeline.is_some()).count() as f64;
        let (row, col) = if sheet == def.sheet { (def.row + def.extent.0 + 1, def.col) } else { (1, 1) };
        let anchor = Anchor { row: row.max(1), col: col.max(1), dx: n * 24.0, dy: n * 24.0, width: 360.0, height: 130.0, no_print: false };
        self.guard_object(sheet, &anchor)?;
        let timeline = Slicer {
            id: self.next_object_id,
            sheet,
            name,
            caption,
            table: String::new(),
            column: field,
            anchor,
            columns: 1,
            pivot: Some(pivot),
            linked_pivots: Vec::new(),
            timeline: Some(Timeline::default()),
        };
        self.next_object_id += 1;
        let start = self.begin();
        self.slicers.push(timeline.clone());
        self.commit(start)?;
        Ok(timeline)
    }

    /// First and last day of a pivot field's data, whatever is filtered.
    fn date_span(&mut self, def: &PivotDef, field: &str) -> Result<Option<(i64, i64)>> {
        let (table, column) = match &def.source {
            PivotSource::Range { .. } => {
                let (sheet, r0, c0, r1, fields) = self.range_fields(def)?;
                let Some(i) = fields.iter().position(|f| f.eq_ignore_ascii_case(field)) else { return Ok(None) };
                let shift = if self.date1904() { DAYS_1904 } else { 0 };
                let mut span: Option<(i64, i64)> = None;
                for row in (r0 + 1)..=r1 {
                    let day = match self.value(sheet, row, c0 + i as i32)? {
                        Scalar::Number(n) if n >= 1.0 => n.floor() as i64 + shift,
                        Scalar::Text(t) => match date_serial(&t) {
                            Some(v) => v as i64,
                            None => continue,
                        },
                        _ => continue,
                    };
                    span = Some(span.map_or((day, day), |(a, b)| (a.min(day), b.max(day))));
                }
                return Ok(span);
            }
            PivotSource::Table { name } => (name.clone(), field.to_string()),
            PivotSource::Model => parse_model_field(field).ok_or_else(|| CellxError::Calc(format!("필드가 없습니다: {field}")))?,
        };
        let quote = |s: &str| format!("\"{}\"", s.replace('"', "\"\""));
        let column = format!("TRY_CAST({} AS DATE)", quote(&column));
        let sql = format!("SELECT CAST(min({column}) AS VARCHAR), CAST(max({column}) AS VARCHAR) FROM {}", quote(&table));
        let (_, rows, _) = self.data().rows(&sql, &[], 1)?;
        let day = |v: Option<&Scalar>| match v {
            Some(Scalar::Text(t)) => date_serial(t).map(|v| v as i64),
            _ => None,
        };
        Ok(rows.first().and_then(|r| Some((day(r.first())?, day(r.get(1))?))))
    }

    pub(crate) fn timeline_view(&mut self, s: &Slicer, pivot: u32) -> SlicerView {
        let mut view = TimelineView::default();
        if let Ok(def) = self.pivot_by_id(pivot) {
            if let Some(p) = def.periods.iter().find(|p| p.field.eq_ignore_ascii_case(&s.column)) {
                view.from = Some(p.from.clone());
                view.to = Some(p.to.clone());
            }
            // Kept with the slicer buttons: both are as of the last refresh.
            let key = format!("T{pivot}\u{1}{}\u{1}{}", s.column.to_lowercase(), serde_json::to_string(&def.source).unwrap_or_default());
            let span = match self.pivot_slicer_items.get(&key) {
                Some(v) => v.clone(),
                None => {
                    let v: Vec<(String, bool)> = match self.date_span(&def, &s.column) {
                        Ok(Some((a, b))) => vec![(iso_day(a), true), (iso_day(b), true)],
                        _ => Vec::new(),
                    };
                    self.pivot_slicer_items.insert(key, v.clone());
                    v
                }
            };
            view.min = span.first().map(|v| v.0.clone());
            view.max = span.get(1).map(|v| v.0.clone());
        }
        let filtered = view.from.is_some();
        SlicerView { slicer: s.clone(), items: Vec::new(), filtered, timeline: Some(view) }
    }

    /// Selecting on a timeline: the first and last day to keep, or `None` for
    /// 필터 지우기. Every connected pivot table gets it, as one action.
    pub fn timeline_select(&mut self, id: u32, period: Option<(String, String)>) -> Result<RecalcStats> {
        let s = self
            .slicers
            .iter()
            .find(|s| s.id == id && s.timeline.is_some())
            .cloned()
            .ok_or_else(|| CellxError::Calc("시간 표시 막대가 없습니다".into()))?;
        let period = period
            .map(|(from, to)| {
                let p = PivotPeriod { field: s.column.clone(), from, to };
                let (a, b) = period_days(&p)?;
                Ok::<_, CellxError>(PivotPeriod { from: iso_day(a.min(b)), to: iso_day(a.max(b)), ..p })
            })
            .transpose()?;
        let mut ids: Vec<u32> = s.pivot.into_iter().chain(s.linked_pivots.iter().copied()).collect();
        ids.sort_unstable();
        ids.dedup();
        self.change_pivot_filters(&ids, |a, b| a.source == b.source, |def| set_period(def, &s.column, period.clone()))
    }

    /// Timelines and period filters, which xlsx does not keep as such.
    pub fn has_timelines(&self) -> bool {
        self.slicers.iter().any(|s| s.timeline.is_some()) || self.pivots.iter().any(|p| !p.periods.is_empty())
    }
}

fn set_period(def: &mut PivotDef, field: &str, period: Option<PivotPeriod>) {
    def.periods.retain(|p| !p.field.eq_ignore_ascii_case(field));
    def.periods.extend(period);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extras::{Aggregate, PivotFilter, PivotSubtotal, PivotValue, ShowAs};

    /// 날짜 (with a time on one row and a blank), 지역, 상품, 금액.
    fn book() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let rows = [
            ["날짜", "지역", "상품", "금액"],
            ["2025-12-31", "서울", "A", "1"],
            ["2026-01-01", "서울", "A", "10"],
            ["2026-03-31", "부산", "B", "100"],
            ["2026-04-01", "서울", "B", "1000"],
            ["", "서울", "A", "10000"],
        ];
        let mut cells = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            for (j, v) in r.iter().enumerate() {
                cells.push((i as i32 + 1, j as i32 + 1, v.to_string()));
            }
        }
        wb.set_inputs(0, &cells).unwrap();
        // 2026-03-31 18:00: the time counts with its day.
        wb.set_input(0, 4, 1, "46112.75").unwrap();
        for row in 2..=5 {
            wb.set_style(0, CellRange { r0: row, c0: 1, r1: row, c1: 1 }, "num_fmt", "yyyy-mm-dd").unwrap();
        }
        wb
    }

    use crate::workbook::CellRange;

    fn pivot(col: i32) -> PivotDef {
        PivotDef {
            id: 0,
            source: PivotSource::Range { range: "A1:D6".into() },
            rows: vec!["지역".into()],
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
        }
    }

    fn total(wb: &Workbook, id: u32) -> Scalar {
        let p = wb.pivots().into_iter().find(|p| p.id == id).unwrap();
        wb.value(p.sheet, p.row + p.extent.0 - 1, p.col + p.extent.1 - 1).unwrap()
    }

    fn days(from: &str, to: &str) -> Option<(String, String)> {
        Some((from.into(), to.into()))
    }

    #[test]
    fn a_timeline_filters_connected_pivots_by_days_and_undoes() {
        let mut wb = book();
        let p = wb.save_pivot(pivot(6), false).unwrap();
        let mut second = pivot(10);
        second.values[0].show_as = Some(ShowAs::PercentOfTotal);
        second.rows = vec!["지역".into(), "상품".into()];
        second.subtotals = vec![PivotSubtotal { field: "지역".into(), top: false }];
        let second = wb.save_pivot(second, false).unwrap();
        assert_eq!(wb.pivot_date_fields(p.id).unwrap(), vec!["날짜"]);
        assert!(wb.add_timeline(p.id, "지역", 0).is_err());
        let t = wb.add_timeline(p.id, "날짜", 0).unwrap();
        assert_eq!(t.name, "시간_표시_막대_날짜");
        let view = wb.slicers(0)[0].clone();
        assert!(!view.filtered);
        let shown = view.timeline.unwrap();
        assert_eq!((shown.min.as_deref(), shown.max.as_deref()), (Some("2025-12-31"), Some("2026-04-01")));
        assert!(wb.slicer_select(t.id, None).is_err());

        let mut linked = t.clone();
        linked.linked_pivots = vec![second.id];
        linked.timeline = Some(Timeline { level: TimeLevel::Quarters, ..Default::default() });
        wb.update_slicer(linked).unwrap();
        // The first quarter, given backwards: blanks and other days are out.
        wb.timeline_select(t.id, days("2026-03-31", "2026-01-01")).unwrap();
        assert_eq!(total(&wb, p.id), Scalar::Number(110.0));
        assert_eq!(total(&wb, second.id), Scalar::Number(1.0));
        assert_eq!(wb.pivots()[0].periods[0].from, "2026-01-01");
        // With a values filter (a slicer) on another field.
        let goods = wb.add_pivot_slicer(p.id, "상품", 0).unwrap();
        wb.slicer_select(goods.id, Some(vec!["B".into()])).unwrap();
        assert_eq!(total(&wb, p.id), Scalar::Number(100.0));
        let region = wb.add_pivot_slicer(p.id, "지역", 0).unwrap();
        let view = wb.slicers(0).into_iter().find(|v| v.slicer.id == region.id).unwrap();
        assert!(view.items.iter().any(|i| i.text == "부산" && i.available));
        assert!(view.items.iter().any(|i| i.text == "서울" && !i.available));
        wb.undo().unwrap();
        wb.undo().unwrap();
        wb.undo().unwrap();
        assert_eq!(total(&wb, p.id), Scalar::Number(110.0));
        wb.undo().unwrap();
        assert_eq!(total(&wb, p.id), Scalar::Number(11111.0));
        assert!(wb.pivots().iter().all(|p| p.periods.is_empty()));
        wb.redo().unwrap();
        assert_eq!(total(&wb, p.id), Scalar::Number(110.0));
        // A period without rows leaves an empty pivot table; clearing restores.
        wb.timeline_select(t.id, days("2030-01-01", "2030-12-31")).unwrap();
        wb.timeline_select(t.id, None).unwrap();
        assert_eq!(total(&wb, p.id), Scalar::Number(11111.0));
    }

    #[test]
    fn a_period_filter_is_saved_to_xlsx_as_shown_dates() {
        let mut wb = book();
        let p = wb.save_pivot(pivot(6), false).unwrap();
        let t = wb.add_timeline(p.id, "날짜", 0).unwrap();
        wb.timeline_select(t.id, days("2026-01-01", "2026-03-31")).unwrap();
        assert!(wb.has_timelines());
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("timeline.xlsx");
        wb.save_xlsx(&path).unwrap();
        let mut back = Workbook::open_xlsx(&path).unwrap();
        // No timeline in xlsx, but the filter is still the same period.
        assert!(back.slicers(0).is_empty());
        let def = back.pivots()[0].clone();
        assert!(def.filters.is_empty());
        assert_eq!(def.periods, vec![PivotPeriod { field: "날짜".into(), from: "2026-01-01".into(), to: "2026-03-31".into() }]);
        back.refresh_pivots().unwrap();
        assert_eq!(total(&back, def.id), Scalar::Number(110.0));

        let path = dir.join("timeline.cellx");
        crate::project::save_project(&mut wb, &path).unwrap();
        let mut back = crate::project::open_project(&path).unwrap();
        let view = back.slicers(0)[0].clone();
        assert_eq!(view.timeline.unwrap().to.as_deref(), Some("2026-03-31"));
        back.timeline_select(view.slicer.id, None).unwrap();
        assert_eq!(total(&back, p.id), Scalar::Number(11111.0));

        // Also filtered by values on the same field: xlsx cannot say both.
        let mut def = wb.pivots()[0].clone();
        def.filters = vec![PivotFilter { field: "날짜".into(), values: vec!["x".into()] }];
        wb.save_pivot(def, false).unwrap();
        wb.save_xlsx(&dir.join("both.xlsx")).unwrap();
        assert!(Workbook::open_xlsx(&dir.join("both.xlsx")).unwrap().pivots().is_empty());
    }

    #[test]
    fn data_sheet_and_model_pivots_take_periods_on_dates_and_timestamps() {
        let mut wb = Workbook::new().unwrap();
        let dir = crate::project::new_work_dir().unwrap();
        let csv = dir.join("sales.csv");
        std::fs::write(&csv, "day,at,amount\n2026-01-31,2026-01-31 23:59:00,1\n2026-02-01,2026-02-01 00:00:00,2\n,,4\n").unwrap();
        wb.import_data(&csv, "sales").unwrap();
        let def = PivotDef { source: PivotSource::Table { name: "sales".into() }, rows: Vec::new(), values: vec![PivotValue { field: "amount".into(), agg: Aggregate::Sum, measure: None, show_as: None }], col: 1, ..pivot(1) };
        let p = wb.save_pivot(def, false).unwrap();
        assert_eq!(wb.pivot_date_fields(p.id).unwrap(), vec!["day", "at"]);
        for field in ["day", "at"] {
            let t = wb.add_timeline(p.id, field, 0).unwrap();
            wb.timeline_select(t.id, days("2026-01-01", "2026-01-31")).unwrap();
            assert_eq!(total(&wb, p.id), Scalar::Number(1.0), "{field}");
            wb.timeline_select(t.id, None).unwrap();
        }
        let model = PivotDef { source: PivotSource::Model, rows: Vec::new(), values: vec![PivotValue { field: "sales[amount]".into(), agg: Aggregate::Sum, measure: None, show_as: None }], ..pivot(8) };
        let model = wb.save_pivot(model, false).unwrap();
        let t = wb.add_timeline(model.id, "sales[day]", 0).unwrap();
        wb.timeline_select(t.id, days("2026-02-01", "2026-02-28")).unwrap();
        assert_eq!(total(&wb, model.id), Scalar::Number(2.0));
        let view = wb.slicers(0).into_iter().find(|v| v.slicer.id == t.id).unwrap().timeline.unwrap();
        assert_eq!((view.min.as_deref(), view.max.as_deref()), (Some("2026-01-31"), Some("2026-02-01")));
    }

    #[test]
    fn period_conditions_compare_in_the_columns_type() {
        let p = (46023, 46053); // January 2026
        assert_eq!(period_sql("d", "DATE", p, false), "d >= DATE '2026-01-01' AND d < DATE '2026-02-01'");
        assert_eq!(period_sql("d", "DOUBLE", p, false), "d >= 46023 AND d < 46054");
        assert_eq!(period_sql("d", "DOUBLE", p, true), "d >= 44561 AND d < 44592");
        assert!(period_sql("d", "VARCHAR", p, false).contains("TRY_CAST(d AS DOUBLE) >= 46023"));
    }

    #[test]
    fn a_protected_sheet_keeps_its_timeline() {
        let mut wb = book();
        let p = wb.save_pivot(pivot(6), false).unwrap();
        let t = wb.add_timeline(p.id, "날짜", 0).unwrap();
        wb.protect_sheet(0, None, Default::default()).unwrap();
        assert!(wb.update_slicer(t.clone()).is_err());
        assert!(wb.delete_slicer(t.id).is_err());
        assert!(wb.add_timeline(p.id, "날짜", 0).is_err());
        assert_eq!(wb.slicers(0).len(), 1);
    }
}
