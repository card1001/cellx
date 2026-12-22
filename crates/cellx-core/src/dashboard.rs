//! Dashboards: a page of indicator cards, charts and pivot tables that show
//! the workbook's current numbers.
//!
//! A dashboard holds no data of its own. Cards are aggregate queries over a
//! data sheet, charts and pivots refer to the workbook's own by id, so every
//! refresh of a data sheet or recalculation shows up the next time the
//! dashboard is read.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

use crate::data::{quote_ident, ColumnKind};
use crate::error::{CellxError, Result};
use crate::extras::{model_field, parse_model_field};
use crate::measure::{OuterCondition, OuterFilter, Program};
use crate::workbook::Workbook;
use crate::Scalar;

type FilterSources = BTreeMap<String, Vec<(String, String, ColumnKind)>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CardAggregate {
    Sum,
    Count,
    CountDistinct,
    Average,
    Min,
    Max,
}

/// What a card adds up: a data sheet, optionally only rows whose column holds one of `values`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardFilter {
    /// A column of the card's data sheet; for a measure card also
    /// `table[column]` of a table the measure's tables reach.
    pub column: String,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Widget {
    /// One number from a data sheet.
    Card {
        title: String,
        table: String,
        /// The column aggregated; `None` counts rows.
        column: Option<String>,
        aggregate: CardAggregate,
        #[serde(default)]
        filter: Option<CardFilter>,
        /// Text before the number (e.g. "₩").
        #[serde(default)]
        prefix: String,
        /// Text after the number (e.g. "건").
        #[serde(default)]
        suffix: String,
        /// Digits after the decimal point.
        #[serde(default)]
        decimals: u8,
        /// A data model measure shown instead of `aggregate` over `column`
        /// (`table` is then where a plain filter column is looked up).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        measure: Option<String>,
    },
    /// One of the workbook's charts.
    Chart { chart_id: u32 },
    /// One of the workbook's pivot tables, as its output cells show it.
    Pivot { pivot_id: u32 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashboardItem {
    pub widget: Widget,
    /// Width in columns of a four-column grid (1–4).
    #[serde(default = "default_span")]
    pub span: u8,
}

fn default_span() -> u8 {
    1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RangeKind {
    Date,
    Number,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DashboardFilter {
    Values {
        column: String,
        values: Vec<String>,
    },
    Range {
        column: String,
        kind: RangeKind,
        from: Option<String>,
        to: Option<String>,
    },
}

impl DashboardFilter {
    fn active_column(&self) -> Option<&str> {
        match self {
            Self::Values { column, values } if !values.is_empty() => Some(column),
            Self::Range {
                column, from, to, ..
            } if from.is_some() || to.is_some() => Some(column),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dashboard {
    pub id: u32,
    pub name: String,
    pub items: Vec<DashboardItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub filters: Vec<DashboardFilter>,
}

/// What an item shows right now.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ItemView {
    Card {
        title: String,
        value: Option<f64>,
        text: String,
        unapplied_filters: Vec<String>,
        mismatched_filters: Vec<String>,
        partial_filters: Vec<String>,
    },
    /// The frontend draws the chart from `chart_data` like a sheet's chart.
    Chart { chart_id: u32, title: String },
    Pivot { title: String, cells: Vec<Vec<String>> },
    /// The item points at something that no longer exists, or failed.
    Missing { message: String },
}

fn bad(message: impl Into<String>) -> CellxError {
    CellxError::Bridge(message.into())
}

/// `1234567.8` with `decimals` places and thousands separators.
pub fn format_number(value: f64, decimals: u8) -> String {
    let decimals = decimals.min(6) as usize;
    let text = format!("{:.*}", decimals, value.abs());
    let (int, frac) = text.split_once('.').map_or((text.as_str(), ""), |(i, f)| (i, f));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if value < 0.0 && text.chars().any(|c| c != '0' && c != '.') { "-" } else { "" };
    if frac.is_empty() { format!("{sign}{grouped}") } else { format!("{sign}{grouped}.{frac}") }
}

impl Workbook {
    pub fn dashboards(&self) -> Vec<Dashboard> {
        self.dashboards.clone()
    }

    pub(crate) fn set_dashboards(&mut self, dashboards: Vec<Dashboard>) {
        self.next_object_id = self.next_object_id.max(dashboards.iter().map(|d| d.id + 1).max().unwrap_or(1));
        self.dashboards = dashboards;
    }

    /// Adds (id 0) or replaces a dashboard and returns it with its id.
    pub fn save_dashboard(&mut self, mut dashboard: Dashboard) -> Result<Dashboard> {
        if dashboard.name.trim().is_empty() {
            return Err(bad("대시보드 이름을 입력하세요"));
        }
        for item in &mut dashboard.items {
            item.span = item.span.clamp(1, 4);
        }
        if dashboard.id == 0 {
            dashboard.id = self.next_object_id;
            self.next_object_id += 1;
            self.dashboards.push(dashboard.clone());
        } else if let Some(existing) = self.dashboards.iter_mut().find(|d| d.id == dashboard.id) {
            let old = std::mem::replace(existing, dashboard.clone());
            if old.filters != dashboard.filters {
                self.record_dashboard_filters(old.id, old.filters);
            }
        } else {
            return Err(bad("대시보드를 찾을 수 없습니다"));
        }
        Ok(dashboard)
    }

    /// Puts a dashboard at position `to` among the dashboard tabs.
    pub fn move_dashboard(&mut self, id: u32, to: usize) -> Result<()> {
        let from = self.dashboards.iter().position(|d| d.id == id).ok_or_else(|| bad("대시보드를 찾을 수 없습니다"))?;
        let dashboard = self.dashboards.remove(from);
        self.dashboards.insert(to.min(self.dashboards.len()), dashboard);
        Ok(())
    }

    /// The quality rules kept for a data sheet.
    pub fn quality_rules(&self, table: &str) -> Vec<crate::quality::QualityRule> {
        self.quality_rules.get(&table.to_lowercase()).cloned().unwrap_or_default()
    }

    pub fn set_quality_rules(&mut self, table: &str, rules: Vec<crate::quality::QualityRule>) {
        if rules.is_empty() {
            self.quality_rules.remove(&table.to_lowercase());
        } else {
            self.quality_rules.insert(table.to_lowercase(), rules);
        }
    }

    pub(crate) fn all_quality_rules(&self) -> std::collections::BTreeMap<String, Vec<crate::quality::QualityRule>> {
        self.quality_rules.clone()
    }

    pub(crate) fn set_all_quality_rules(&mut self, rules: std::collections::BTreeMap<String, Vec<crate::quality::QualityRule>>) {
        self.quality_rules = rules;
    }

    pub fn delete_dashboard(&mut self, id: u32) {
        self.forget_dashboard_filters(id);
        self.dashboards.retain(|d| d.id != id);
    }

    /// What every item of a dashboard shows now. An item that fails shows why
    /// instead of failing the whole dashboard.
    pub fn dashboard_view(&mut self, id: u32) -> Result<Vec<ItemView>> {
        let dashboard = self.dashboards.iter().find(|d| d.id == id).cloned().ok_or_else(|| bad("대시보드를 찾을 수 없습니다"))?;
        let mut views = Vec::with_capacity(dashboard.items.len());
        for item in &dashboard.items {
            let view = match &item.widget {
                Widget::Card { .. } => self.card_view(&item.widget, &dashboard.filters),
                Widget::Chart { chart_id } => Ok(self.chart_view(*chart_id)),
                Widget::Pivot { pivot_id } => self.pivot_view(*pivot_id),
            };
            views.push(view.unwrap_or_else(|e| ItemView::Missing { message: e.to_string() }));
        }
        Ok(views)
    }

    fn card_program(&mut self, name: &str) -> Result<Program> {
        let mut prog = Program::default();
        self.compile_measure(name, &mut prog)?;
        Ok(prog)
    }

    // Every aggregate of a measure must be able to join the field. A partial
    // filter on just one side of a ratio would silently change its meaning.
    fn can_filter_measure(&mut self, prog: &Program, table: &str) -> bool {
        !prog.items.is_empty() && prog.items.iter().all(|item| self.model_join(&item.table, &[table]).is_ok())
    }

    // Plain names pool values across cards. Qualified names also expose the
    // dimension tables available to measures.
    fn filter_sources(&mut self, id: u32) -> Result<FilterSources> {
        let dashboard = self.dashboards.iter().find(|d| d.id == id).cloned().ok_or_else(|| bad("대시보드를 찾을 수 없습니다"))?;
        let mut plain = HashSet::new();
        let mut qualified = HashSet::new();
        for item in dashboard.items {
            let Widget::Card { table, measure, .. } = item.widget else { continue };
            let scope = if let Some(name) = measure {
                let Ok(prog) = self.card_program(&name) else { continue };
                let Some(first) = prog.items.first() else { continue };
                let mut scope = self.model_reach(&first.table);
                scope.retain(|t| self.can_filter_measure(&prog, t));
                scope
            } else {
                HashSet::from([table.to_lowercase()])
            };
            if scope.contains(&table.to_lowercase()) {
                plain.insert(table.to_lowercase());
            }
            qualified.extend(scope);
        }
        let mut sources = FilterSources::new();
        for t in qualified {
            let Some(table) = self.data().canonical_table(&t) else { continue };
            for col in self.data().table_info(&table)?.columns {
                let kind = match col.kind {
                    ColumnKind::Timestamp => ColumnKind::Date,
                    ColumnKind::Text if col.sql_type == "UUID" => ColumnKind::Other,
                    other => other,
                };
                let source = (table.clone(), col.name.clone(), kind);
                if plain.contains(&t) && parse_model_field(&col.name).is_none() {
                    sources.entry(col.name.clone()).or_default().push(source.clone());
                }
                sources.entry(model_field(&table, &col.name)).or_default().push(source);
            }
        }
        Ok(sources)
    }

    pub fn dashboard_filter_columns(&mut self, id: u32) -> Result<BTreeMap<String, ColumnKind>> {
        Ok(self
            .filter_sources(id)?
            .into_iter()
            .map(|(field, sources)| {
                let kind = sources[0].2;
                let same = sources.iter().all(|s| s.2 == kind);
                let date = sources
                    .iter()
                    .all(|s| matches!(s.2, ColumnKind::Date | ColumnKind::Text));
                (
                    field,
                    if same {
                        kind
                    } else if date {
                        ColumnKind::Date
                    } else {
                        ColumnKind::Other
                    },
                )
            })
            .collect())
    }

    /// Bound the dropdown size even for high-cardinality columns.
    pub fn dashboard_filter_values(&mut self, id: u32, field: &str, search: &str) -> Result<Vec<String>> {
        let Some(sources) = self.filter_sources(id)?.remove(field) else { return Ok(vec![]) };
        let selects = sources.iter().map(|(t, c, _)| {
            format!("SELECT COALESCE(CAST({} AS VARCHAR), '') AS v FROM {}", quote_ident(c), quote_ident(t))
        }).collect::<Vec<_>>().join(" UNION ALL ");
        // The extra row lets the UI distinguish exactly 1,000 hits from a truncated list.
        let sql = format!(
            "SELECT v FROM (SELECT DISTINCT v FROM ({selects}) AS choices) AS hits
             WHERE contains(lower(v), lower($1))
             ORDER BY (v = $1) DESC, (lower(v) = lower($1)) DESC,
                      starts_with(lower(v), lower($1)) DESC, v LIMIT 1001"
        );
        let (_, rows, _) =
            self.data()
                .rows(&sql, &[duckdb::types::Value::Text(search.into())], 1001)?;
        Ok(rows.into_iter().map(|r| r[0].display()).collect())
    }

    fn card_view(&mut self, widget: &Widget, filters: &[DashboardFilter]) -> Result<ItemView> {
        let Widget::Card { title, table, column, aggregate, filter, prefix, suffix, decimals, measure } = widget else {
            unreachable!()
        };
        let prog = measure.as_deref().map(|name| self.card_program(name)).transpose()?;
        let mut outer = Vec::new();
        let mut unapplied_filters = Vec::new();
        let mut mismatched_filters = Vec::new();
        let mut partial_filters = Vec::new();
        let mut applied = Vec::new();
        for filter in filters {
            let Some(field) = filter.active_column() else { continue };
            let (t, c) = parse_model_field(field).unwrap_or_else(|| (table.clone(), field.into()));
            let resolved = self.data().canonical_table(&t)
                .filter(|t| match &prog {
                    Some(prog) => self.can_filter_measure(prog, t),
                    None => table.eq_ignore_ascii_case(t),
                })
                .and_then(|t| self.data().column(&t, &c).ok().map(|col| (t, col)));
            let Some((t, col)) = resolved else {
                unapplied_filters.push(field.to_string());
                continue;
            };
            let condition = match filter {
                DashboardFilter::Values { values, .. } => OuterCondition::Values(values.clone()),
                DashboardFilter::Range { kind, from, to, .. } => {
                    let number_type = match (kind, col.kind) {
                        (RangeKind::Number, ColumnKind::Number) => Some(col.sql_type),
                        (RangeKind::Date, ColumnKind::Date | ColumnKind::Timestamp) => None,
                        (RangeKind::Date, ColumnKind::Text) if col.sql_type != "UUID" => None,
                        _ => {
                            mismatched_filters.push(field.to_string());
                            continue;
                        }
                    };
                    OuterCondition::Range {
                        from: from.clone(),
                        to: to.clone(),
                        number_type,
                    }
                }
            };
            applied.push(field);
            outer.push(OuterFilter { table: t, column: col.name, condition });
        }
        if let Some(prog) = prog {
            if let Some(f) = filter.as_ref().filter(|f| !f.values.is_empty()) {
                let (t, c) = parse_model_field(&f.column).unwrap_or_else(|| (table.clone(), f.column.clone()));
                let t = self.data().canonical_table(&t).ok_or_else(|| bad(format!("데이터 시트가 없습니다: {t}")))?;
                let c = self.data().column(&t, &c).map_err(|_| bad(format!("열이 없습니다: {}", f.column)))?.name;
                outer.push(OuterFilter { table: t, column: c, condition: OuterCondition::Values(f.values.clone()) });
            }
            let cells = self.evaluate_program(&prog, &[], 0, false, &[], &outer)?;
            // Dashboard conditions precede the optional card condition. Count
            // actual survivors after all nested CALCULATE steps, before SQL grouping.
            for (field, uses) in applied.into_iter().zip(cells.outer_uses) {
                if uses == 0 {
                    unapplied_filters.push(field.to_string());
                } else if uses < prog.items.len() {
                    partial_filters.push(field.to_string());
                }
            }
            let (value, text) = match cells.grand.into_iter().next() {
                Some(Scalar::Number(n)) => (Some(n), format!("{prefix}{}{suffix}", format_number(n, *decimals))),
                Some(Scalar::Error(e)) => (None, e),
                _ => (None, "—".to_string()),
            };
            return Ok(ItemView::Card {
                title: title.clone(),
                value,
                text,
                unapplied_filters,
                mismatched_filters,
                partial_filters,
            });
        }
        let info = self.data().table_info(table).map_err(|_| bad(format!("데이터 시트가 없습니다: {table}")))?;
        let find = |name: &str| {
            info.columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(name))
                .ok_or_else(|| bad(format!("열이 없습니다: {name}")))
        };
        let expr = match (aggregate, column.as_deref()) {
            (CardAggregate::Count, None) => "count(*)".to_string(),
            (_, None) => return Err(bad("집계할 열을 고르세요")),
            (agg, Some(name)) => {
                let col = find(name)?;
                let c = quote_ident(&col.name);
                let number = if col.kind == ColumnKind::Number { c.clone() } else { format!("TRY_CAST({c} AS DOUBLE)") };
                match agg {
                    CardAggregate::Count => format!("count({c})"),
                    CardAggregate::CountDistinct => format!("count(DISTINCT {c})"),
                    CardAggregate::Sum => format!("sum({number})"),
                    CardAggregate::Average => format!("avg({number})"),
                    CardAggregate::Min => format!("min({number})"),
                    CardAggregate::Max => format!("max({number})"),
                }
            }
        };
        let mut conditions: Vec<_> = outer.iter().map(|f| f.condition.sql(&quote_ident(&f.column))).collect();
        if let Some(f) = filter.as_ref().filter(|f| !f.values.is_empty()) {
            conditions.push(OuterCondition::Values(f.values.clone()).sql(&quote_ident(&find(&f.column)?.name)));
        }
        let filter_sql = if conditions.is_empty() { String::new() } else { format!(" WHERE {}", conditions.join(" AND ")) };
        let sql = format!("SELECT CAST({expr} AS DOUBLE) FROM {}{filter_sql}", quote_ident(&info.name));
        let (_, rows, _) = self.data().rows(&sql, &[], 1)?;
        let value = match rows.first().and_then(|r| r.first()) {
            Some(Scalar::Number(n)) => Some(*n),
            _ => None,
        };
        let decimals = if matches!(aggregate, CardAggregate::Count | CardAggregate::CountDistinct) { 0 } else { *decimals };
        let text = value.map_or_else(|| "—".to_string(), |v| format!("{prefix}{}{suffix}", format_number(v, decimals)));
        Ok(ItemView::Card {
            title: title.clone(),
            value,
            text,
            unapplied_filters,
            mismatched_filters,
            partial_filters,
        })
    }

    fn chart_view(&self, chart_id: u32) -> ItemView {
        match self.charts.iter().find(|c| c.id == chart_id) {
            Some(chart) => ItemView::Chart { chart_id, title: chart.title.clone() },
            None => ItemView::Missing { message: "차트가 삭제되었습니다".into() },
        }
    }

    fn pivot_view(&mut self, pivot_id: u32) -> Result<ItemView> {
        let def = self.pivots.iter().find(|p| p.id == pivot_id).cloned().ok_or_else(|| bad("피벗 테이블이 삭제되었습니다"))?;
        let (rows, cols) = def.extent;
        let rows = rows.min(200);
        let cols = cols.min(30);
        let mut cells = Vec::with_capacity(rows.max(0) as usize);
        for r in 0..rows {
            let mut line = Vec::with_capacity(cols.max(0) as usize);
            for c in 0..cols {
                let value = self.value(def.sheet, def.row + r, def.col + c).unwrap_or(Scalar::Empty);
                line.push(match value {
                    Scalar::Number(n) => format_number(n, if n.fract() == 0.0 { 0 } else { 2 }),
                    other => other.display(),
                });
            }
            cells.push(line);
        }
        let sheet = self.sheet_names().get(def.sheet as usize).cloned().unwrap_or_default();
        Ok(ItemView::Pivot { title: format!("{sheet} 피벗"), cells })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_dashboard_reorders_the_tabs() {
        let mut wb = Workbook::new().unwrap();
        for name in ["a", "b", "c"] {
            wb.save_dashboard(Dashboard { id: 0, name: name.into(), items: vec![], filters: vec![] }).unwrap();
        }
        let names = |wb: &Workbook| wb.dashboards().into_iter().map(|d| d.name).collect::<Vec<_>>().join("");
        let first = wb.dashboards()[0].id;
        wb.move_dashboard(first, 2).unwrap();
        assert_eq!(names(&wb), "bca");
        wb.move_dashboard(first, 0).unwrap();
        assert_eq!(names(&wb), "abc");
        wb.move_dashboard(first, 99).unwrap();
        assert_eq!(names(&wb), "bca");
        assert!(wb.move_dashboard(9999, 0).is_err());
    }

    #[test]
    fn formats_numbers_with_separators() {
        assert_eq!(format_number(1234567.891, 0), "1,234,568");
        assert_eq!(format_number(1234.5, 2), "1,234.50");
        assert_eq!(format_number(-999.0, 0), "-999");
        assert_eq!(format_number(-0.001, 0), "0");
        assert_eq!(format_number(12.0, 1), "12.0");
    }

    #[test]
    fn undo_filters_in_sheet_edit_order_without_undoing_renames() {
        let mut wb = Workbook::new().unwrap();
        let mut d = wb.save_dashboard(Dashboard { id: 0, name: "d".into(), items: vec![], filters: vec![] }).unwrap();
        wb.set_input(0, 1, 1, "1").unwrap();
        d.filters.push(DashboardFilter::Values { column: "a".into(), values: vec!["x".into()] });
        wb.save_dashboard(d.clone()).unwrap();
        d.name = "renamed".into();
        wb.save_dashboard(d.clone()).unwrap();
        wb.undo().unwrap();
        assert!(wb.dashboards()[0].filters.is_empty());
        assert_eq!(wb.dashboards()[0].name, "renamed");
        assert_eq!(wb.input(0, 1, 1).unwrap(), "1");
        wb.undo().unwrap();
        wb.redo().unwrap();
        wb.redo().unwrap();
        assert_eq!(wb.dashboards(), vec![d.clone()]);
        wb.undo().unwrap();
        wb.delete_dashboard(d.id);
        assert!(!wb.can_redo());
    }

    #[test]
    fn old_dashboards_omit_filters() {
        let old = serde_json::json!({"id": 1, "name": "d", "items": []});
        let d: Dashboard = serde_json::from_value(old.clone()).unwrap();
        assert!(d.filters.is_empty());
        assert_eq!(serde_json::to_value(d).unwrap(), old);
    }

    fn range(
        column: &str,
        kind: RangeKind,
        from: Option<&str>,
        to: Option<&str>,
    ) -> DashboardFilter {
        DashboardFilter::Range {
            column: column.into(),
            kind,
            from: from.map(str::to_owned),
            to: to.map(str::to_owned),
        }
    }

    fn count_dashboard(wb: &mut Workbook) -> Dashboard {
        wb.save_dashboard(Dashboard {
            id: 0,
            name: "d".into(),
            items: vec![DashboardItem {
                span: 1,
                widget: Widget::Card {
                    title: "n".into(),
                    table: "sales".into(),
                    column: None,
                    aggregate: CardAggregate::Count,
                    filter: None,
                    prefix: String::new(),
                    suffix: String::new(),
                    decimals: 0,
                    measure: None,
                },
            }],
            filters: vec![],
        })
        .unwrap()
    }

    #[test]
    fn range_bounds_preserve_exact_numbers_and_round_outward_with_strict_operators() {
        let mut wb = Workbook::new().unwrap();
        wb.data()
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES
            (9007199254740992::BIGINT, 9007199254740992.11::DECIMAL(24,2), -2),
            (9007199254740993::BIGINT, 9007199254740992.12::DECIMAL(24,2), -1)
        ) AS t(id, amount, n)",
            )
            .unwrap();
        let mut d = count_dashboard(&mut wb);
        for (column, from, to) in [
            ("id", "9007199254740993", "9007199254740993"),
            ("id", "9007199254740992.1", "9007199254740993"),
            ("amount", "9007199254740992.12", "9007199254740992.12"),
            ("amount", "9007199254740992.111", "9007199254740992.129"),
            ("n", "-2", "-1.1"),
        ] {
            d.filters = vec![range(column, RangeKind::Number, Some(from), Some(to))];
            wb.save_dashboard(d.clone()).unwrap();
            let views = wb.dashboard_view(d.id).unwrap();
            assert!(
                matches!(
                    views[0],
                    ItemView::Card {
                        value: Some(1.0),
                        ..
                    }
                ),
                "{column}: {views:?}"
            );
        }
    }

    #[test]
    fn iso_dates_ignore_invalid_text_and_numeric_refresh_marks_type_mismatch() {
        let mut wb = Workbook::new().unwrap();
        wb.data()
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES ('2026-01-01'), ('bad')) t(day)",
            )
            .unwrap();
        let mut d = count_dashboard(&mut wb);
        d.filters = vec![range("day", RangeKind::Date, Some("2026-01-01"), None)];
        let id = wb.save_dashboard(d).unwrap().id;
        assert!(matches!(
            wb.dashboard_view(id).unwrap()[0],
            ItemView::Card {
                value: Some(1.0),
                ..
            }
        ));
        wb.data()
            .create_table_from_sql("sales", "SELECT * FROM (VALUES (1), (2)) t(day)")
            .unwrap();
        let views = wb.dashboard_view(id).unwrap();
        let ItemView::Card {
            value,
            mismatched_filters,
            ..
        } = &views[0]
        else {
            panic!("{views:?}")
        };
        assert_eq!(*value, Some(2.0));
        assert_eq!(mismatched_filters, &["day"]);
    }

    #[test]
    fn value_search_prioritizes_exact_then_prefix_and_includes_overflow_row() {
        let mut wb = Workbook::new().unwrap();
        wb.data()
            .create_table_from_sql(
                "sales",
                "SELECT 'a' || i || 'z' AS label FROM range(1000) t(i)
            UNION ALL SELECT 'z' UNION ALL SELECT 'zz'",
            )
            .unwrap();
        let id = count_dashboard(&mut wb).id;
        let hits = wb.dashboard_filter_values(id, "label", "z").unwrap();
        assert_eq!(hits.len(), 1001);
        assert_eq!(&hits[..2], &["z", "zz"]);
        assert_eq!(
            wb.dashboard_filter_values(id, "label", "a").unwrap().len(),
            1000
        );
    }

    #[test]
    fn dashboard_filters_intersect_and_skip_unrelated_fields() {
        let mut wb = Workbook::new().unwrap();
        wb.data().create_table_from_sql("sales", "SELECT * FROM (VALUES
            ('O''Brien, & <x>', 10, TIMESTAMP '2026-02-03 23:59:59', 'A'),
            ('O''Brien, & <x>', 20, TIMESTAMP '2026-02-02 00:00:00', 'A'),
            ('O''Brien, & <x>', 12, TIMESTAMP '2026-02-03 00:00:00', 'B'),
            ('other', 15, TIMESTAMP '2026-02-03 00:00:00', 'A')
        ) AS t(client, amount, sold, team)",
            )
            .unwrap();
        wb.data()
            .create_table_from_sql("other", "SELECT 10 AS amount")
            .unwrap();
        let mut d = wb
            .save_dashboard(Dashboard {
                id: 0,
                name: "d".into(),
                items: vec![DashboardItem {
                    span: 1,
                    widget: Widget::Card {
                        table: "sales".into(),
                        title: "t".into(),
                        column: Some("amount".into()),
                        aggregate: CardAggregate::Sum,
                        prefix: String::new(),
                        suffix: String::new(),
                        decimals: 0,
                        measure: None,
                        filter: Some(CardFilter {
                            column: "team".into(),
                            values: vec!["A".into()],
                        }),
                    },
                }],
                filters: vec![
                    DashboardFilter::Values {
                        column: "client".into(),
                        values: vec!["O'Brien, & <x>".into(), "') OR TRUE --".into()],
                    },
                    range("sales[amount]", RangeKind::Number, Some("10"), Some("20")),
                    range(
                        "sold",
                        RangeKind::Date,
                        Some("2026-02-03"),
                        Some("2026-02-03"),
                    ),
                    DashboardFilter::Values {
                        column: "other[amount]".into(),
                        values: vec!["0".into()],
                    },
                    DashboardFilter::Values {
                        column: "missing".into(),
                        values: vec!["z".into()],
                    },
                ],
            })
            .unwrap();
        let fields = wb.dashboard_filter_columns(d.id).unwrap();
        assert_eq!(fields["sales[amount]"], ColumnKind::Number);
        assert!(!fields.contains_key("other[amount]"));
        assert_eq!(wb.dashboard_filter_values(d.id, "client", "'B").unwrap(), ["O'Brien, & <x>"]);
        let views = wb.dashboard_view(d.id).unwrap();
        let ItemView::Card { value, unapplied_filters, .. } = &views[0] else { panic!("{views:?}") };
        assert_eq!(*value, Some(10.0));
        assert_eq!(unapplied_filters, &["other[amount]", "missing"]);
        d.filters[2] = range("sold", RangeKind::Date, None, Some("2026-02-02"));
        wb.save_dashboard(d.clone()).unwrap();
        assert!(matches!(wb.dashboard_view(d.id).unwrap()[0], ItemView::Card { value: Some(20.0), .. }));
        d.filters[1] = range("amount", RangeKind::Number, Some("21"), None);
        wb.save_dashboard(d.clone()).unwrap();
        assert!(matches!(wb.dashboard_view(d.id).unwrap()[0], ItemView::Card { value: None, .. }));
    }

    #[test]
    fn cards_add_up_a_data_sheet_and_follow_its_changes() {
        let mut wb = Workbook::new().unwrap();
        wb.data()
            .create_table_from_sql("sales", "SELECT * FROM (VALUES ('서울', 100.0), ('부산', 50.5), ('서울', 25.0)) AS t(region, amount)")
            .unwrap();
        let card = |aggregate, column: Option<&str>, filter: Option<CardFilter>| DashboardItem {
            widget: Widget::Card {
                title: "t".into(),
                table: "sales".into(),
                column: column.map(str::to_string),
                aggregate,
                filter,
                prefix: "₩".into(),
                suffix: String::new(),
                decimals: 1,
                measure: None,
            },
            span: 9,
        };
        let saved = wb
            .save_dashboard(Dashboard {
                id: 0,
                name: "매출".into(),
                filters: vec![],
                items: vec![
                    card(CardAggregate::Sum, Some("amount"), None),
                    card(CardAggregate::Count, None, Some(CardFilter { column: "region".into(), values: vec!["서울".into()] })),
                    card(CardAggregate::CountDistinct, Some("region"), None),
                    card(CardAggregate::Sum, Some("missing"), None),
                    DashboardItem { widget: Widget::Chart { chart_id: 999 }, span: 2 },
                ],
            })
            .unwrap();
        assert!(saved.id > 0);
        assert_eq!(saved.items[0].span, 4, "span is clamped to the grid");
        let texts = |wb: &mut Workbook| -> Vec<String> {
            wb.dashboard_view(saved.id)
                .unwrap()
                .into_iter()
                .map(|v| match v {
                    ItemView::Card { text, .. } => text,
                    ItemView::Missing { message } => format!("missing: {message}"),
                    other => format!("{other:?}"),
                })
                .collect()
        };
        let now = texts(&mut wb);
        assert_eq!(&now[..3], &["₩175.5", "₩2", "₩2"]);
        assert!(now[3].starts_with("missing: 열이 없습니다"));
        assert!(now[4].starts_with("missing:"));

        wb.data().create_table_from_sql("sales", "SELECT * FROM (VALUES ('서울', 10.0)) AS t(region, amount)").unwrap();
        assert_eq!(texts(&mut wb)[0], "₩10.0", "a refreshed data sheet shows at once");
    }
}
