//! Dashboards: a page of indicator cards, charts and pivot tables that show
//! the workbook's current numbers.
//!
//! A dashboard holds no data of its own. Cards are aggregate queries over a
//! data sheet, charts and pivots refer to the workbook's own by id, so every
//! refresh of a data sheet or recalculation shows up the next time the
//! dashboard is read.

use serde::{Deserialize, Serialize};

use crate::data::{quote_ident, ColumnKind};
use crate::error::{CellxError, Result};
use crate::workbook::Workbook;
use crate::Scalar;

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Dashboard {
    pub id: u32,
    pub name: String,
    pub items: Vec<DashboardItem>,
}

/// What an item shows right now.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ItemView {
    Card {
        title: String,
        value: Option<f64>,
        text: String,
    },
    /// The frontend draws the chart from `chart_data` like a sheet's chart.
    Chart { chart_id: u32, title: String },
    Pivot {
        title: String,
        cells: Vec<Vec<String>>,
    },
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
    let (int, frac) = text
        .split_once('.')
        .map_or((text.as_str(), ""), |(i, f)| (i, f));
    let mut grouped = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let sign = if value < 0.0 && text.chars().any(|c| c != '0' && c != '.') {
        "-"
    } else {
        ""
    };
    if frac.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{frac}")
    }
}

impl Workbook {
    pub fn dashboards(&self) -> Vec<Dashboard> {
        self.dashboards.clone()
    }

    pub(crate) fn set_dashboards(&mut self, dashboards: Vec<Dashboard>) {
        self.next_object_id = self
            .next_object_id
            .max(dashboards.iter().map(|d| d.id + 1).max().unwrap_or(1));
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
            *existing = dashboard.clone();
        } else {
            return Err(bad("대시보드를 찾을 수 없습니다"));
        }
        Ok(dashboard)
    }

    /// The quality rules kept for a data sheet.
    pub fn quality_rules(&self, table: &str) -> Vec<crate::quality::QualityRule> {
        self.quality_rules
            .get(&table.to_lowercase())
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_quality_rules(&mut self, table: &str, rules: Vec<crate::quality::QualityRule>) {
        if rules.is_empty() {
            self.quality_rules.remove(&table.to_lowercase());
        } else {
            self.quality_rules.insert(table.to_lowercase(), rules);
        }
    }

    pub(crate) fn all_quality_rules(
        &self,
    ) -> std::collections::BTreeMap<String, Vec<crate::quality::QualityRule>> {
        self.quality_rules.clone()
    }

    pub(crate) fn set_all_quality_rules(
        &mut self,
        rules: std::collections::BTreeMap<String, Vec<crate::quality::QualityRule>>,
    ) {
        self.quality_rules = rules;
    }

    pub fn delete_dashboard(&mut self, id: u32) {
        self.dashboards.retain(|d| d.id != id);
    }

    /// What every item of a dashboard shows now. An item that fails shows why
    /// instead of failing the whole dashboard.
    pub fn dashboard_view(&mut self, id: u32) -> Result<Vec<ItemView>> {
        let dashboard = self
            .dashboards
            .iter()
            .find(|d| d.id == id)
            .cloned()
            .ok_or_else(|| bad("대시보드를 찾을 수 없습니다"))?;
        let mut views = Vec::with_capacity(dashboard.items.len());
        for item in &dashboard.items {
            let view = match &item.widget {
                Widget::Card { .. } => self.card_view(&item.widget),
                Widget::Chart { chart_id } => Ok(self.chart_view(*chart_id)),
                Widget::Pivot { pivot_id } => self.pivot_view(*pivot_id),
            };
            views.push(view.unwrap_or_else(|e| ItemView::Missing {
                message: e.to_string(),
            }));
        }
        Ok(views)
    }

    fn card_view(&mut self, widget: &Widget) -> Result<ItemView> {
        let Widget::Card {
            title,
            table,
            column,
            aggregate,
            filter,
            prefix,
            suffix,
            decimals,
            measure,
        } = widget
        else {
            unreachable!()
        };
        if let Some(name) = measure {
            return self.measure_card(
                title,
                table,
                name,
                filter.as_ref(),
                prefix,
                suffix,
                *decimals,
            );
        }
        let info = self
            .data()
            .table_info(table)
            .map_err(|_| bad(format!("데이터 시트가 없습니다: {table}")))?;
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
                let number = if col.kind == ColumnKind::Number {
                    c.clone()
                } else {
                    format!("TRY_CAST({c} AS DOUBLE)")
                };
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
        let filter_sql = match filter {
            Some(f) if !f.values.is_empty() => {
                let col = find(&f.column)?;
                let list = f
                    .values
                    .iter()
                    .map(|v| format!("'{}'", v.replace('\'', "''")))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    " WHERE COALESCE(CAST({} AS VARCHAR), '') IN ({list})",
                    quote_ident(&col.name)
                )
            }
            _ => String::new(),
        };
        let sql = format!(
            "SELECT CAST({expr} AS DOUBLE) FROM {}{filter_sql}",
            quote_ident(&info.name)
        );
        let (_, rows, _) = self.data().rows(&sql, &[], 1)?;
        let value = match rows.first().and_then(|r| r.first()) {
            Some(Scalar::Number(n)) => Some(*n),
            _ => None,
        };
        let decimals = if matches!(
            aggregate,
            CardAggregate::Count | CardAggregate::CountDistinct
        ) {
            0
        } else {
            *decimals
        };
        let text = value.map_or_else(
            || "—".to_string(),
            |v| format!("{prefix}{}{suffix}", format_number(v, decimals)),
        );
        Ok(ItemView::Card {
            title: title.clone(),
            value,
            text,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn measure_card(
        &mut self,
        title: &str,
        table: &str,
        name: &str,
        filter: Option<&CardFilter>,
        prefix: &str,
        suffix: &str,
        decimals: u8,
    ) -> Result<ItemView> {
        let mut outer = Vec::new();
        if let Some(f) = filter.filter(|f| !f.values.is_empty()) {
            let (t, c) = crate::extras::parse_model_field(&f.column)
                .unwrap_or_else(|| (table.to_string(), f.column.clone()));
            let t = self
                .data()
                .canonical_table(&t)
                .ok_or_else(|| bad(format!("데이터 시트가 없습니다: {t}")))?;
            let c = self
                .data()
                .column(&t, &c)
                .map_err(|_| bad(format!("열이 없습니다: {}", f.column)))?
                .name;
            outer.push(crate::measure::OuterFilter {
                table: t,
                column: c,
                values: f.values.clone(),
            });
        }
        let value = self.measure_total(name, &outer)?;
        let (value, text) = match value {
            Scalar::Number(n) => (
                Some(n),
                format!("{prefix}{}{suffix}", format_number(n, decimals)),
            ),
            Scalar::Error(e) => (None, e),
            _ => (None, "—".to_string()),
        };
        Ok(ItemView::Card {
            title: title.to_string(),
            value,
            text,
        })
    }

    fn chart_view(&self, chart_id: u32) -> ItemView {
        match self.charts.iter().find(|c| c.id == chart_id) {
            Some(chart) => ItemView::Chart {
                chart_id,
                title: chart.title.clone(),
            },
            None => ItemView::Missing {
                message: "차트가 삭제되었습니다".into(),
            },
        }
    }

    fn pivot_view(&mut self, pivot_id: u32) -> Result<ItemView> {
        let def = self
            .pivots
            .iter()
            .find(|p| p.id == pivot_id)
            .cloned()
            .ok_or_else(|| bad("피벗 테이블이 삭제되었습니다"))?;
        let (rows, cols) = def.extent;
        let rows = rows.min(200);
        let cols = cols.min(30);
        let mut cells = Vec::with_capacity(rows.max(0) as usize);
        for r in 0..rows {
            let mut line = Vec::with_capacity(cols.max(0) as usize);
            for c in 0..cols {
                let value = self
                    .value(def.sheet, def.row + r, def.col + c)
                    .unwrap_or(Scalar::Empty);
                line.push(match value {
                    Scalar::Number(n) => format_number(n, if n.fract() == 0.0 { 0 } else { 2 }),
                    other => other.display(),
                });
            }
            cells.push(line);
        }
        let sheet = self
            .sheet_names()
            .get(def.sheet as usize)
            .cloned()
            .unwrap_or_default();
        Ok(ItemView::Pivot {
            title: format!("{sheet} 피벗"),
            cells,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_numbers_with_separators() {
        assert_eq!(format_number(1234567.891, 0), "1,234,568");
        assert_eq!(format_number(1234.5, 2), "1,234.50");
        assert_eq!(format_number(-999.0, 0), "-999");
        assert_eq!(format_number(-0.001, 0), "0");
        assert_eq!(format_number(12.0, 1), "12.0");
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
                items: vec![
                    card(CardAggregate::Sum, Some("amount"), None),
                    card(
                        CardAggregate::Count,
                        None,
                        Some(CardFilter {
                            column: "region".into(),
                            values: vec!["서울".into()],
                        }),
                    ),
                    card(CardAggregate::CountDistinct, Some("region"), None),
                    card(CardAggregate::Sum, Some("missing"), None),
                    DashboardItem {
                        widget: Widget::Chart { chart_id: 999 },
                        span: 2,
                    },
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

        wb.data()
            .create_table_from_sql(
                "sales",
                "SELECT * FROM (VALUES ('서울', 10.0)) AS t(region, amount)",
            )
            .unwrap();
        assert_eq!(
            texts(&mut wb)[0],
            "₩10.0",
            "a refreshed data sheet shows at once"
        );
    }
}
