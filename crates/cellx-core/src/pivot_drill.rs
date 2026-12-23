//! 피벗 접기·펼치기 and 원본 행 보기: which groups of a pivot's rows are
//! collapsed, what a cell of a pivot stands for, and the source rows behind a
//! value cell.

use std::collections::HashSet;

use ironcalc_base::PivotLayout;
use serde::{Deserialize, Serialize};

use crate::data::{quote_ident, ColumnKind};
use crate::error::{CellxError, Result};
use crate::extras::{parse_model_field, parse_range, PivotDef, PivotSource};
use crate::objects::{date_group_sql, header_names_pub, key_text, value_input, PIVOT_TABLE};
use crate::value::Scalar;
use crate::workbook::{CellRange, RecalcStats, Workbook};

/// The label of an item without a value.
const BLANK: &str = "(비어 있음)";
/// The sheet row of a source row, beside its fields.
const ROW_COLUMN: &str = "_cellx_row";
/// The most rows and cells 원본 행 보기 writes on a sheet.
const MAX_ROWS: u64 = 100_000;
const MAX_CELLS: u64 = 1_000_000;

/// The collapsed items of a row field: their groups show one row with the
/// group's own values (`sd="0"` in xlsx). The last row field has no group.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PivotCollapse {
    pub field: String,
    /// Items as their labels in the pivot.
    pub items: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind")]
pub enum PivotCollapseChange {
    Item { field: String, item: String, collapsed: bool },
    /// Every item of a field.
    Field { field: String, collapsed: bool },
    /// Every item of every field.
    All { collapsed: bool },
}

/// What a cell of a pivot table is.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PivotCell {
    pub pivot: u32,
    /// "value" (원본 행 보기), "label" (a row item) or "other".
    pub kind: &'static str,
    /// A label's row field and item.
    pub field: Option<String>,
    pub item: Option<String>,
    /// The label has a group that can be collapsed.
    pub expandable: bool,
    pub collapsed: bool,
    /// The pivot has two or more row fields.
    pub groups: bool,
}

/// A +/− button of a group, on the first row of it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct PivotToggle {
    pub pivot: u32,
    pub row: i32,
    pub col: i32,
    pub field: String,
    pub item: String,
    pub collapsed: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind")]
pub enum PivotDrill {
    /// The rows are on a new sheet.
    Sheet { sheet: u32, rows: u64 },
    /// They are in a new data sheet.
    Table { name: String, rows: u64 },
    /// Too many for a sheet. A data sheet or data model source can give them
    /// as a data sheet instead.
    TooLarge { rows: u64, limit: u64, data_sheet: bool },
}

impl PivotDef {
    /// Whether an item of a row field with a group is collapsed.
    pub fn is_collapsed(&self, depth: usize, item: &str) -> bool {
        depth + 1 < self.rows.len()
            && self.collapsed.iter().any(|c| c.field.eq_ignore_ascii_case(&self.rows[depth]) && c.items.iter().any(|x| x == item))
    }

    pub fn has_collapsed(&self) -> bool {
        (0..self.rows.len().saturating_sub(1))
            .any(|d| self.collapsed.iter().any(|c| c.field.eq_ignore_ascii_case(&self.rows[d]) && !c.items.is_empty()))
    }

    /// The collapsed items of each row field with a group, for many look-ups.
    pub(crate) fn collapsed_sets(&self) -> Vec<HashSet<&str>> {
        self.rows
            .iter()
            .take(self.rows.len().saturating_sub(1))
            .map(|f| {
                self.collapsed.iter().filter(|c| c.field.eq_ignore_ascii_case(f)).flat_map(|c| c.items.iter().map(String::as_str)).collect()
            })
            .collect()
    }

    /// Leaves out fields that are not on the rows and settings without items.
    pub(crate) fn tidy_collapsed(&mut self) {
        let rows = &self.rows;
        let mut out: Vec<PivotCollapse> = Vec::new();
        for c in self.collapsed.drain(..) {
            if !rows.iter().any(|r| r.eq_ignore_ascii_case(&c.field)) {
                continue;
            }
            match out.iter_mut().find(|o| o.field.eq_ignore_ascii_case(&c.field)) {
                Some(o) => o.items.extend(c.items),
                None => out.push(c),
            }
        }
        for c in &mut out {
            let mut seen = HashSet::new();
            c.items.retain(|x| seen.insert(x.clone()));
        }
        out.retain(|c| !c.items.is_empty());
        self.collapsed = out;
    }
}

/// The layout line of the rows at an offset from the pivot's first cell.
fn line_at(lines: &[ironcalc_base::PivotLine], offset: i32) -> Option<&ironcalc_base::PivotLine> {
    lines.iter().find(|l| l.offset == offset)
}

fn unique_name(taken: impl Fn(&str) -> bool) -> String {
    let mut name = "원본행".to_string();
    let mut n = 2;
    while taken(&name) {
        name = format!("원본행{n}");
        n += 1;
    }
    name
}

/// The source of a drill: what follows FROM, the conditions of the cell, the
/// selected columns (expression, heading, kind) and the order.
struct DrillQuery {
    from: String,
    conditions: Vec<String>,
    columns: Vec<(String, String, ColumnKind)>,
    order: String,
}

impl DrillQuery {
    fn filtered(&self) -> String {
        let w = if self.conditions.is_empty() { String::new() } else { format!(" WHERE {}", self.conditions.join(" AND ")) };
        format!("{}{w}", self.from)
    }
}

impl Workbook {
    fn pivot_def(&self, id: u32) -> Result<PivotDef> {
        self.pivots().into_iter().find(|p| p.id == id).ok_or_else(|| CellxError::Calc("피벗 테이블이 없습니다".into()))
    }

    /// What the cell is, or `None` outside pivot tables.
    pub fn pivot_cell(&self, sheet: u32, row: i32, col: i32) -> Option<PivotCell> {
        let def = self.pivot_at(sheet, row, col)?;
        let mut out = PivotCell { pivot: def.id, kind: "other", field: None, item: None, expandable: false, collapsed: false, groups: def.rows.len() > 1 };
        let Some(layout) = def.lookup.as_deref() else { return Some(out) };
        let (r, c) = (row - def.row, col - def.col);
        let Some(line) = line_at(&layout.rows, r) else { return Some(out) };
        if line_at(&layout.columns, c).is_some() {
            out.kind = "value";
        } else if def.excel_items.is_none() && c >= 0 && (c as usize) < def.rows.len() {
            let k = c as usize;
            if let Some((_, item)) = line.items.get(k) {
                out.kind = "label";
                out.field = Some(def.rows[k].clone());
                out.item = Some(item.clone());
                out.expandable = k + 1 < def.rows.len();
                out.collapsed = def.is_collapsed(k, item);
            }
        }
        Some(out)
    }

    /// The +/− buttons of the pivot tables of a sheet (at most 5,000).
    pub fn pivot_toggles(&self, sheet: u32) -> Vec<PivotToggle> {
        let mut out = Vec::new();
        for def in self.pivots().iter().filter(|p| p.sheet == sheet && p.excel_items.is_none() && p.rows.len() > 1) {
            let Some(layout): Option<&PivotLayout> = def.lookup.as_deref() else { continue };
            let sets = def.collapsed_sets();
            let mut before: &[(String, String)] = &[];
            for line in &layout.rows {
                for k in 0..line.items.len().min(def.rows.len() - 1) {
                    if before.len() > k && before[..=k] == line.items[..=k] {
                        continue;
                    }
                    let item = &line.items[k].1;
                    out.push(PivotToggle {
                        pivot: def.id,
                        row: def.row + line.offset,
                        col: def.col + k as i32,
                        field: def.rows[k].clone(),
                        item: item.clone(),
                        collapsed: sets[k].contains(item.as_str()),
                    });
                    if out.len() >= 5000 {
                        return out;
                    }
                }
                before = &line.items;
            }
        }
        out
    }

    /// Collapses or expands groups and writes the pivot again, as one action.
    pub fn set_pivot_collapsed(&mut self, id: u32, change: PivotCollapseChange) -> Result<RecalcStats> {
        let mut def = self.pivot_def(id)?;
        let outer = def.rows.len().saturating_sub(1);
        let row_field = |name: &str| {
            def.rows.iter().position(|f| f.eq_ignore_ascii_case(name)).ok_or_else(|| CellxError::Calc(format!("피벗의 행 필드가 아닙니다: {name}")))
        };
        match change {
            PivotCollapseChange::All { collapsed: false } => def.collapsed.clear(),
            PivotCollapseChange::All { collapsed: true } => {
                let fields: Vec<String> = def.rows[..outer].to_vec();
                def.collapsed.clear();
                for field in fields {
                    let items = self.pivot_row_items(&def, &field)?;
                    def.collapsed.push(PivotCollapse { field, items });
                }
            }
            PivotCollapseChange::Field { field, collapsed } => {
                let k = row_field(&field)?;
                let field = def.rows[k].clone();
                def.collapsed.retain(|c| !c.field.eq_ignore_ascii_case(&field));
                if collapsed && k < outer {
                    let items = self.pivot_row_items(&def, &field)?;
                    def.collapsed.push(PivotCollapse { field, items });
                }
            }
            PivotCollapseChange::Item { field, item, collapsed } => {
                let k = row_field(&field)?;
                let field = def.rows[k].clone();
                for c in def.collapsed.iter_mut().filter(|c| c.field.eq_ignore_ascii_case(&field)) {
                    c.items.retain(|x| *x != item);
                }
                if collapsed && k < outer {
                    def.collapsed.push(PivotCollapse { field, items: vec![item] });
                }
            }
        }
        def.tidy_collapsed();
        self.change_pivot_filters(&[id], |_, _| true, |d| *d = def.clone())
    }

    /// Every item a row field can show, whatever the filters leave out.
    fn pivot_row_items(&mut self, def: &PivotDef, field: &str) -> Result<Vec<String>> {
        let mut all = def.clone();
        all.filters.clear();
        all.periods.clear();
        let f = quote_ident(field);
        let mut items: Vec<String> = Vec::new();
        let sources = match &all.source {
            PivotSource::Model => {
                all.columns = None;
                all.values.retain(|v| v.measure.is_none());
                items.push(BLANK.into());
                self.model_pivot_sources(&all)?.into_iter().map(|(s, _)| s).collect()
            }
            PivotSource::Table { name } => vec![self.pivot_source(&all, &quote_ident(name))?],
            PivotSource::Range { range } => {
                self.load_range_table(range, all.sheet)?;
                vec![self.pivot_source(&all, &quote_ident(PIVOT_TABLE))?]
            }
        };
        let result = (|| -> Result<()> {
            for source in &sources {
                let (_, rows, _) = self.data().rows(&format!("SELECT DISTINCT {f} FROM {source}"), &[], 1_000_000)?;
                items.extend(rows.iter().map(|r| key_text(&r[0])));
            }
            Ok(())
        })();
        if matches!(all.source, PivotSource::Range { .. }) {
            let _ = self.data().execute_internal(&format!("DROP TABLE IF EXISTS {}", quote_ident(PIVOT_TABLE)));
        }
        result?;
        let mut seen = HashSet::new();
        items.retain(|x| seen.insert(x.clone()));
        Ok(items)
    }

    /// The condition that `expr` of the rows `from` gives is the item with
    /// this label. The values are compared as the pivot labels them.
    fn item_condition(&mut self, expr: &str, from: &str, item: &str) -> Result<String> {
        let sql = format!("SELECT DISTINCT {expr}, CAST({expr} AS VARCHAR) FROM {from}");
        let (_, rows, _) = self.data().rows(&sql, &[], 5_000_000)?;
        let mut texts = Vec::new();
        let mut null = false;
        for r in &rows {
            if key_text(&r[0]) != item {
                continue;
            }
            match &r[1] {
                Scalar::Empty => null = true,
                v => texts.push(format!("'{}'", key_text(v).replace('\'', "''"))),
            }
        }
        let mut any = Vec::new();
        if !texts.is_empty() {
            any.push(format!("CAST({expr} AS VARCHAR) IN ({})", texts.join(", ")));
        }
        if null {
            any.push(format!("{expr} IS NULL"));
        }
        Ok(if any.is_empty() { "FALSE".into() } else { format!("({})", any.join(" OR ")) })
    }

    /// The source rows of a value cell (also of a subtotal or a total): a new
    /// sheet with the headings and the rows, as Excel's 원본 데이터 표시. With
    /// `as_table` a data sheet or data model pivot gives a new data sheet.
    pub fn drill_pivot(&mut self, sheet: u32, row: i32, col: i32, as_table: bool) -> Result<PivotDrill> {
        let def = self.pivot_at(sheet, row, col).ok_or_else(|| CellxError::Calc("피벗 테이블이 없습니다".into()))?;
        if def.excel_items.is_some() {
            return Err(CellxError::Calc("Excel 파일에서 읽은 피벗은 새로 고친 뒤에 원본 행을 볼 수 있습니다".into()));
        }
        let not_value = || CellxError::Calc("원본 행을 보려면 피벗의 값 셀을 선택하세요".into());
        let layout = def.lookup.clone().ok_or_else(not_value)?;
        let line = line_at(&layout.rows, row - def.row).ok_or_else(not_value)?;
        let column = line_at(&layout.columns, col - def.col).ok_or_else(not_value)?;
        // The items of the cell's row and column, by field.
        let mut items: Vec<(String, String)> = def.rows.iter().zip(&line.items).map(|(f, (_, x))| (f.clone(), x.clone())).collect();
        if let (Some(f), Some((_, x))) = (&def.columns, column.items.first()) {
            items.push((f.clone(), x.clone()));
        }
        let value = column.data.unwrap_or(0);
        let range = matches!(def.source, PivotSource::Range { .. });
        let query = self.drill_query(&def, value, &items);
        let out = query.and_then(|q| self.write_drill(&def, q, as_table && !range));
        if range {
            let _ = self.data().execute_internal(&format!("DROP TABLE IF EXISTS {}", quote_ident(PIVOT_TABLE)));
        }
        out
    }

    fn drill_query(&mut self, def: &PivotDef, value: usize, items: &[(String, String)]) -> Result<DrillQuery> {
        // Filters and periods as the pivot applies them, on the values as they are.
        let mut plain = def.clone();
        plain.date_groups.clear();
        let grouped = |f: &str, raw: String| match def.date_groups.iter().find(|g| g.field == *f) {
            Some(g) => date_group_sql(&raw, g.group),
            None => raw,
        };
        match &def.source {
            PivotSource::Table { name } => {
                let from = self.pivot_source(&plain, &quote_ident(name))?;
                let mut conditions = Vec::new();
                for (f, item) in items {
                    conditions.push(self.item_condition(&grouped(f, quote_ident(f)), &from, item)?);
                }
                let info = self.data().table_info(name)?;
                let columns = info.columns.iter().map(|c| (quote_ident(&c.name), c.name.clone(), c.kind)).collect();
                Ok(DrillQuery { from, conditions, columns, order: "_rid".into() })
            }
            PivotSource::Range { range } => {
                let (sn, r0, c0, _, c1) = parse_range(range).ok_or_else(|| CellxError::Calc(format!("범위가 올바르지 않습니다: {range}")))?;
                let src = self.sheet_index(sn.as_deref(), def.sheet)?;
                let c1 = c1.min(self.dimensions(src)?.1.max(c0));
                let names = header_names_pub(self, src, r0, c0, c1);
                self.load_range_table_numbered(range, def.sheet, Some(ROW_COLUMN))?;
                let from = self.pivot_source(&plain, &quote_ident(PIVOT_TABLE))?;
                let mut conditions = Vec::new();
                for (f, item) in items {
                    conditions.push(self.item_condition(&grouped(f, quote_ident(f)), &from, item)?);
                }
                // The cells themselves are copied; the query gives their rows.
                let columns = names.into_iter().map(|n| (String::new(), n, ColumnKind::Other)).collect();
                Ok(DrillQuery { from, conditions, columns, order: ROW_COLUMN.into() })
            }
            PivotSource::Model => self.drill_model(def, value, items),
        }
    }

    /// The rows of the table of the value's column (or of a plain measure),
    /// with the fields the pivot reads from related tables.
    fn drill_model(&mut self, def: &PivotDef, value: usize, items: &[(String, String)]) -> Result<DrillQuery> {
        let base = match def.values.get(value) {
            Some(v) => match &v.measure {
                Some(m) => {
                    let mut prog = crate::measure::Program::default();
                    self.compile_measure(m, &mut prog)?;
                    prog.single_table().ok_or_else(|| {
                        CellxError::Calc("CALCULATE 조건이 있거나 여러 표를 쓰는 측정값은 원본 행을 볼 수 없습니다".into())
                    })?
                }
                None => self.model_column(&v.field)?.0,
            },
            None => {
                // Without values the pivot counts the rows of the first table
                // that reaches every field.
                let mut candidates: Vec<String> = def.rows.iter().chain(def.columns.iter()).filter_map(|f| parse_model_field(f)).map(|x| x.0).collect();
                candidates.extend(self.data_model().relationships.iter().map(|r| r.from_table.clone()));
                let dims: Vec<String> = def.rows.iter().chain(def.columns.iter()).filter_map(|f| parse_model_field(f)).map(|x| x.0).collect();
                let dims: Vec<&str> = dims.iter().map(String::as_str).collect();
                candidates
                    .into_iter()
                    .find(|c| self.model_join(c, &dims).is_ok())
                    .ok_or_else(|| CellxError::Calc("피벗에 넣을 필드가 없습니다".into()))?
            }
        };
        let mut fields: Vec<&String> = def.rows.iter().chain(def.columns.iter()).collect();
        fields.extend(def.filters.iter().filter(|f| !f.values.is_empty()).map(|f| &f.field));
        fields.extend(def.periods.iter().map(|p| &p.field));
        let mut resolved = Vec::new();
        for f in &fields {
            resolved.push(((*f).clone(), self.model_column(f)?));
        }
        let tables: Vec<&str> = resolved.iter().map(|(_, (t, _))| t.as_str()).collect();
        let plan = self.model_join(&base, &tables)?;
        let col = |f: &str| {
            let (_, (t, c)) = resolved.iter().find(|(n, _)| n == f).expect("resolved");
            plan.column_sql(t, c).expect("joined table")
        };
        let from = plan.from_sql();
        let mut conditions = Vec::new();
        for filter in def.filters.iter().filter(|f| !f.values.is_empty()) {
            let list = filter.values.iter().map(|v| format!("'{}'", v.replace('\'', "''"))).collect::<Vec<_>>().join(", ");
            conditions.push(format!("COALESCE(CAST({} AS VARCHAR), '') IN ({list})", col(&filter.field)));
        }
        for period in &def.periods {
            conditions.push(self.period_condition(&col(&period.field), &from, period)?);
        }
        for (f, item) in items {
            let raw = col(f);
            let expr = match def.date_groups.iter().find(|g| g.field == *f) {
                Some(g) => date_group_sql(&raw, g.group),
                None => raw,
            };
            conditions.push(self.item_condition(&expr, &from, item)?);
        }
        let info = self.data().table_info(&base)?;
        let base_name = info.name.clone();
        let mut columns: Vec<(String, String, ColumnKind)> = info
            .columns
            .iter()
            .map(|c| (plan.column_sql(&base_name, &c.name).expect("base table"), c.name.clone(), c.kind))
            .collect();
        for (_, (t, c)) in &resolved {
            if t.eq_ignore_ascii_case(&base) {
                continue;
            }
            let expr = plan.column_sql(t, c).expect("joined table");
            if columns.iter().any(|x| x.0 == expr) {
                continue;
            }
            let kind = self.data().column(t, c)?.kind;
            let heading = if columns.iter().any(|x| x.1.eq_ignore_ascii_case(c)) { format!("{t}_{c}") } else { c.clone() };
            columns.push((expr, heading, kind));
        }
        let order = plan.column_sql(&base_name, "_rid").expect("base table");
        Ok(DrillQuery { from, conditions, columns, order })
    }

    fn write_drill(&mut self, def: &PivotDef, q: DrillQuery, as_table: bool) -> Result<PivotDrill> {
        let source = q.filtered();
        let (_, count, _) = self.data().rows(&format!("SELECT count(*) FROM {source}"), &[], 1)?;
        let total = match count.first().and_then(|r| r.first()) {
            Some(Scalar::Number(n)) => *n as u64,
            _ => 0,
        };
        if total == 0 {
            return Err(CellxError::Calc("이 셀에 해당하는 원본 행이 없습니다".into()));
        }
        let selected = || q.columns.iter().map(|c| format!("{} AS {}", c.0, quote_ident(&c.1))).collect::<Vec<_>>().join(", ");
        if as_table {
            let taken: Vec<String> = self.tables()?.into_iter().map(|t| t.name).collect();
            let name = unique_name(|n| taken.iter().any(|t| t.eq_ignore_ascii_case(n)));
            let sql = format!("SELECT {} FROM {source} ORDER BY {}", selected(), q.order);
            self.data().create_table_from_sql(&name, &sql)?;
            self.reclassify_bridges()?;
            self.recalc()?;
            return Ok(PivotDrill::Table { name, rows: total });
        }
        let width = q.columns.len() as u64;
        let limit = MAX_ROWS.min(MAX_CELLS / width.max(1));
        if total > limit {
            return Ok(PivotDrill::TooLarge { rows: total, limit, data_sheet: !matches!(def.source, PivotSource::Range { .. }) });
        }
        // The values and number formats of the output, column by column.
        let mut formats: Vec<Option<String>> = Vec::new();
        let rows: Vec<Vec<Scalar>> = match &def.source {
            PivotSource::Range { range } => {
                let (sn, _, c0, _, _) = parse_range(range).ok_or_else(|| CellxError::Calc(format!("범위가 올바르지 않습니다: {range}")))?;
                let src = self.sheet_index(sn.as_deref(), def.sheet)?;
                let (_, numbers, _) = self.data().rows(&format!("SELECT {ROW_COLUMN} FROM {source} ORDER BY {}", q.order), &[], limit as usize)?;
                let numbers: Vec<i32> = numbers.iter().filter_map(|r| if let Scalar::Number(n) = r[0] { Some(n as i32) } else { None }).collect();
                for j in 0..width as i32 {
                    let fmt = numbers.first().and_then(|r| self.model().get_style_for_cell(src, *r, c0 + j).ok()).map(|s| s.num_fmt);
                    formats.push(fmt.filter(|f| !f.eq_ignore_ascii_case("general")));
                }
                numbers.iter().map(|r| (0..width as i32).map(|j| self.value(src, *r, c0 + j).unwrap_or(Scalar::Empty)).collect()).collect()
            }
            _ => {
                formats = q
                    .columns
                    .iter()
                    .map(|c| match c.2 {
                        ColumnKind::Date => Some("yyyy-mm-dd".to_string()),
                        ColumnKind::Timestamp => Some("yyyy-mm-dd hh:mm:ss".to_string()),
                        _ => None,
                    })
                    .collect();
                self.data().rows(&format!("SELECT {} FROM {source} ORDER BY {}", selected(), q.order), &[], limit as usize)?.1
            }
        };
        let start = self.begin();
        self.book_guard()?;
        self.um.new_sheet()?;
        let target = self.sheet_names().len() as u32 - 1;
        let mut written = || -> Result<()> {
            for (j, c) in q.columns.iter().enumerate() {
                self.write_input(target, 1, j as i32 + 1, &value_input(&Scalar::Text(c.1.clone())), true)?;
            }
            for (i, r) in rows.iter().enumerate() {
                for (j, v) in r.iter().enumerate() {
                    if !matches!(v, Scalar::Empty) {
                        self.write_input(target, i as i32 + 2, j as i32 + 1, &value_input(v), true)?;
                    }
                }
            }
            let header = CellRange { r0: 1, c0: 1, r1: 1, c1: width as i32 };
            self.um.update_range_style(&header.area(target), "font.b", "true")?;
            for (j, fmt) in formats.iter().enumerate() {
                if let Some(fmt) = fmt {
                    let column = CellRange { r0: 2, c0: j as i32 + 1, r1: rows.len() as i32 + 1, c1: j as i32 + 1 };
                    self.um.update_range_style(&column.area(target), "num_fmt", fmt)?;
                }
            }
            Ok(())
        };
        let result = written();
        let stats = self.commit(start);
        result?;
        stats?;
        Ok(PivotDrill::Sheet { sheet: target, rows: total })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calcfield::PivotCalcField;
    use crate::extras::{Aggregate, DateGroup, PivotDateGroup, PivotFilter, PivotSort, PivotSubtotal, PivotValue, ShowAs};
    use crate::objects::tests::{model_book, model_pivot};
    use crate::timeline::PivotPeriod;

    // 월 holds days of 2024 and 2025 as serial numbers.
    const DATA: [[&str; 5]; 8] = [
        ["지역", "상품", "일자", "금액", "수량"],
        ["서울", "A", "45296", "1000", "1"],
        ["서울", "A", "45337", "20", "1"],
        ["서울", "B", "45660", "60", "4"],
        ["부산", "A", "45296", "30", "3"],
        ["부산", "B", "45700", "50", "1"],
        ["부산", "B", "45337", "30", "0"],
        ["", "B", "45337", "7", "2"],
    ];

    fn book() -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let cells: Vec<_> = DATA.iter().enumerate()
            .flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (i as i32 + 1, j as i32 + 1, v.to_string())))
            .collect();
        wb.set_inputs(0, &cells).unwrap();
        wb
    }

    fn value(field: &str) -> PivotValue {
        PivotValue { field: field.into(), agg: Aggregate::Sum, measure: None, show_as: None }
    }

    fn pivot(rows: &[&str], columns: Option<&str>) -> PivotDef {
        let source = PivotSource::Range { range: "Sheet1!A1:E8".into() };
        PivotDef { source, values: vec![value("금액")], ..model_pivot(rows, columns, &[], 10) }
    }

    fn shown(wb: &Workbook, p: &PivotDef) -> Vec<String> {
        (0..p.extent.0)
            .map(|r| (0..p.extent.1).map(|c| wb.model().get_formatted_cell_value(p.sheet, p.row + r, p.col + c).unwrap()).collect::<Vec<_>>().join("|"))
            .collect()
    }

    fn number(wb: &Workbook, sheet: u32, r: i32, c: i32) -> f64 {
        match wb.value(sheet, r, c).unwrap() {
            Scalar::Number(n) => n,
            _ => 0.0,
        }
    }

    /// Drills every value cell of the first value's columns and compares the
    /// sum of the rows' `column` with the cell. Returns how many it checked.
    fn check_sums(wb: &mut Workbook, p: &PivotDef, column: &str) -> usize {
        let mut checked = 0;
        for r in p.row..p.row + p.extent.0 {
            for c in p.col..p.col + p.extent.1 {
                if wb.pivot_cell(p.sheet, r, c).is_none_or(|x| x.kind != "value") {
                    continue;
                }
                if matches!(wb.value(p.sheet, r, c).unwrap(), Scalar::Empty) {
                    continue;
                }
                let cell = number(wb, p.sheet, r, c);
                let PivotDrill::Sheet { sheet, rows } = wb.drill_pivot(p.sheet, r, c, false).unwrap() else { panic!("sheet") };
                let at = (1..20).find(|j| wb.value(sheet, 1, *j).unwrap() == Scalar::Text(column.into())).expect("heading");
                let sum: f64 = (2..=rows as i32 + 1).map(|i| number(wb, sheet, i, at)).sum();
                assert_eq!(sum, cell, "cell {r},{c} of {:?}", shown(wb, p));
                assert_eq!(wb.value(sheet, rows as i32 + 2, at).unwrap(), Scalar::Empty);
                wb.undo().unwrap();
                checked += 1;
            }
        }
        checked
    }

    fn save(wb: &mut Workbook, def: PivotDef) -> PivotDef {
        wb.save_pivot(def, false).unwrap()
    }

    fn item(field: &str, item: &str, collapsed: bool) -> PivotCollapseChange {
        PivotCollapseChange::Item { field: field.into(), item: item.into(), collapsed }
    }

    fn now(wb: &Workbook) -> PivotDef {
        wb.pivots().pop().unwrap()
    }

    #[test]
    fn groups_collapse_and_expand_with_their_own_totals() {
        let mut wb = book();
        let p = save(&mut wb, pivot(&["지역", "상품"], None));
        let open = shown(&wb, &p);
        wb.set_pivot_collapsed(p.id, item("지역", "서울", true)).unwrap();
        let p = now(&wb);
        assert_eq!(shown(&wb, &p)[1..], ["부산|A|30", "부산|B|80", "서울||1,080", "(비어 있음)|B|7", "총합계||1,197"]);
        let buttons: Vec<_> = wb.pivot_toggles(0).into_iter().map(|t| (t.row - p.row, t.col - p.col, t.item, t.collapsed)).collect();
        assert_eq!(buttons, [(1, 0, "부산".to_string(), false), (3, 0, "서울".to_string(), true), (4, 0, "(비어 있음)".to_string(), false)]);
        let cell = wb.pivot_cell(0, p.row + 3, p.col).unwrap();
        assert_eq!((cell.kind, cell.expandable, cell.collapsed), ("label", true, true));
        // GETPIVOTDATA finds the group, not what it hides.
        wb.set_inputs(0, &[(30, 1, r#"=GETPIVOTDATA("금액",J1,"지역","서울")"#.into()), (31, 1, r#"=GETPIVOTDATA("금액",J1,"지역","서울","상품","A")"#.into())]).unwrap();
        assert_eq!(wb.value(0, 30, 1).unwrap(), Scalar::Number(1080.0));
        assert_eq!(wb.value(0, 31, 1).unwrap(), Scalar::Error("#REF!".into()));
        // Kept on refresh and in the definition; undone as one action.
        wb.refresh_pivots().unwrap();
        assert_eq!(shown(&wb, &now(&wb)).len(), 6);
        let back: PivotDef = serde_json::from_str(&serde_json::to_string(&now(&wb)).unwrap()).unwrap();
        assert_eq!(back.collapsed, now(&wb).collapsed);
        wb.set_pivot_collapsed(p.id, PivotCollapseChange::All { collapsed: true }).unwrap();
        assert_eq!(shown(&wb, &now(&wb))[1..], ["부산||110", "서울||1,080", "(비어 있음)||7", "총합계||1,197"]);
        wb.set_pivot_collapsed(p.id, PivotCollapseChange::Field { field: "지역".into(), collapsed: false }).unwrap();
        assert_eq!(shown(&wb, &now(&wb)), open);
        wb.undo().unwrap();
        assert_eq!(shown(&wb, &now(&wb)).len(), 5);
        assert!(now(&wb).has_collapsed());
    }

    #[test]
    fn collapsed_groups_work_with_subtotals_sorting_top_and_values() {
        let mut wb = book();
        let collapsed = vec![PivotCollapse { field: "지역".into(), items: vec!["서울".into()] }];
        for top in [false, true] {
            let mut def = pivot(&["지역", "상품", "일자"], None);
            def.subtotals = vec![PivotSubtotal { field: "지역".into(), top }, PivotSubtotal { field: "상품".into(), top }];
            def.collapsed = collapsed.clone();
            def.sort = Some(PivotSort { value: 0, descending: true });
            let p = save(&mut wb, def);
            let text = shown(&wb, &p);
            assert_eq!(text[1], "서울|||1,080", "{text:?}");
            assert!(!text.iter().any(|l| l.starts_with("서울 요약")), "{text:?}");
            assert!(check_sums(&mut wb, &p, "금액") > 5);
            wb.delete_pivot(p.id).unwrap();
        }
        let mut def = pivot(&["지역", "상품"], Some("수량"));
        def.collapsed = collapsed.clone();
        def.top = Some(2);
        def.sort = Some(PivotSort { value: 0, descending: true });
        let p = save(&mut wb, def);
        assert!(check_sums(&mut wb, &p, "금액") > 5);
        // A percentage of the parent and a calculated field.
        let mut def = pivot(&["지역", "상품"], None);
        def.id = p.id;
        def.collapsed = collapsed.clone();
        def.calculated = vec![PivotCalcField { name: "단가".into(), formula: "금액/수량".into() }];
        def.values = vec![PivotValue { show_as: Some(ShowAs::PercentOfParentRow), ..value("금액") }, value("단가")];
        let p = save(&mut wb, def);
        let text = shown(&wb, &p);
        assert_eq!(text[3], "서울||90.23%|180.00", "{text:?}");
        // The percentage's cell gives the rows behind it.
        let PivotDrill::Sheet { rows, .. } = wb.drill_pivot(0, p.row + 3, p.col + 2, false).unwrap() else { panic!() };
        assert_eq!(rows, 3);
    }

    #[test]
    fn drilled_rows_add_up_with_filters_date_groups_and_periods() {
        let mut wb = book();
        for group in [DateGroup::Year, DateGroup::Quarter, DateGroup::Month, DateGroup::YearMonth] {
            let mut def = pivot(&["지역", "일자"], Some("상품"));
            def.date_groups = vec![PivotDateGroup { field: "일자".into(), group }];
            // A numeric column's values are filtered as the engine writes them.
            let quantities = wb.pivot_field_values(&def, "수량").unwrap().into_iter().filter(|v| v != "4.0").collect();
            def.filters = vec![PivotFilter { field: "수량".into(), values: quantities }];
            def.periods = vec![PivotPeriod { field: "일자".into(), from: "2024-01-01".into(), to: "2025-02-15".into() }];
            def.subtotals = vec![PivotSubtotal { field: "지역".into(), top: false }];
            let p = save(&mut wb, def);
            assert!(check_sums(&mut wb, &p, "금액") > 5);
            wb.delete_pivot(p.id).unwrap();
        }
        // Numbers as items, and no row fields.
        let p = save(&mut wb, pivot(&["금액"], None));
        assert_eq!(check_sums(&mut wb, &p, "금액"), 7);
        let p = save(&mut wb, PivotDef { id: p.id, ..pivot(&[], None) });
        assert_eq!(check_sums(&mut wb, &p, "금액"), 1);
        // Headings, number formats and one undoable sheet.
        let sheets = wb.sheet_names().len();
        let PivotDrill::Sheet { sheet, rows } = wb.drill_pivot(0, p.row + 1, p.col, false).unwrap() else { panic!() };
        assert_eq!((rows, wb.sheet_names().len()), (7, sheets + 1));
        assert_eq!(wb.value(sheet, 1, 1).unwrap(), Scalar::Text("지역".into()));
        assert_eq!(wb.value(sheet, 2, 4).unwrap(), Scalar::Number(1000.0));
        wb.undo().unwrap();
        assert_eq!(wb.sheet_names().len(), sheets);
        assert!(wb.drill_pivot(0, p.row, p.col, false).is_err());
    }

    #[test]
    fn data_sheets_and_the_data_model_drill_their_rows() {
        let mut wb = model_book();
        let mut table = model_pivot(&["pid", "day"], Some("cid"), &[("amount", Aggregate::Sum)], 1);
        table.source = PivotSource::Table { name: "sales".into() };
        table.date_groups = vec![PivotDateGroup { field: "day".into(), group: DateGroup::Quarter }];
        table.periods = vec![PivotPeriod { field: "day".into(), from: "2026-01-01".into(), to: "2026-04-30".into() }];
        let p = save(&mut wb, table);
        assert!(check_sums(&mut wb, &p, "amount") > 5);
        let PivotDrill::Table { name, rows } = wb.drill_pivot(0, p.row + p.extent.0 - 1, p.col + p.extent.1 - 1, true).unwrap() else { panic!() };
        assert_eq!((name.as_str(), rows), ("원본행", 4));
        wb.delete_pivot(p.id).unwrap();

        let mut model = model_pivot(&["customers[region]", "products[category]"], None, &[("sales[amount]", Aggregate::Sum)], 1);
        model.filters = vec![PivotFilter { field: "products[category]".into(), values: vec!["A".into(), "B".into()] }];
        model.collapsed = vec![PivotCollapse { field: "customers[region]".into(), items: vec!["서울".into()] }];
        let p = save(&mut wb, model);
        assert!(check_sums(&mut wb, &p, "amount") >= 5);
        wb.save_measure(None, crate::model::Measure { name: "합".into(), table: "sales".into(), expression: "SUM(sales[amount])".into(), decimals: None }).unwrap();
        let mut measured = p.clone();
        measured.values = vec![PivotValue { field: String::new(), agg: Aggregate::Sum, measure: Some("합".into()), show_as: None }];
        let p = save(&mut wb, measured);
        assert!(check_sums(&mut wb, &p, "amount") >= 5);
        wb.set_pivot_collapsed(p.id, PivotCollapseChange::All { collapsed: true }).unwrap();
        assert_eq!(now(&wb).extent.0, 5);
    }

    #[test]
    fn collapsed_items_are_written_and_read_back() {
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("collapsed.xlsx");
        let mut wb = book();
        // Amounts shown with a thousands separator: the item's label has none.
        wb.set_style(0, CellRange { r0: 2, c0: 4, r1: 8, c1: 4 }, "num_fmt", "#,##0").unwrap();
        let mut def = pivot(&["금액", "상품"], None);
        def.collapsed = vec![PivotCollapse { field: "금액".into(), items: vec!["1000".into(), "30".into()] }];
        let p = save(&mut wb, def);
        let text = shown(&wb, &p);
        wb.save_xlsx(&path).unwrap();
        let mut z = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut z.by_name("xl/pivotTables/pivotTable1.xml").unwrap(), &mut xml).unwrap();
        assert_eq!(xml.matches(r#"sd="0""#).count(), 2, "{xml}");
        let mut back = Workbook::open_xlsx(&path).unwrap();
        let mut items = back.pivots()[0].collapsed[0].items.clone();
        items.sort();
        assert_eq!(items, ["1000", "30"]);
        back.refresh_pivots().unwrap();
        assert_eq!(shown(&back, &back.pivots()[0]), text);
        assert_eq!(crate::project::format_version_for(&wb), 4);
    }
}
