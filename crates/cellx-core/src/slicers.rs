//! 슬라이서: buttons that filter a table by one of its columns, or a pivot
//! table by one of its fields (삽입 → 슬라이서). The filter itself is the
//! table's AutoFilter or the pivot's field filter; a slicer only shows and
//! sets it. Kept in xlsx as Excel 2013 table slicers and Excel 2010 pivot
//! table slicers (pivots of sheet ranges); the project file keeps every pivot
//! slicer (`slicers.json`), also those of data sheet and data model pivots.

use serde::{Deserialize, Serialize};

use crate::datatools::ColumnFilter;
use crate::error::{CellxError, Result};
use crate::extras::Anchor;
use crate::extras::{parse_model_field, PivotSource};
use crate::ooxml::{PivotSlicerXml, SlicerXml, EMU_PER_PX};
use crate::pivotxml::PivotXml;
use crate::value::Scalar;
use crate::workbook::{CellRange, RecalcStats, Workbook};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Slicer {
    pub id: u32,
    /// The sheet it is drawn on.
    pub sheet: u32,
    /// Also the name of its cache in xlsx (`슬라이서_지역`).
    pub name: String,
    pub caption: String,
    /// The table; empty for a pivot slicer.
    pub table: String,
    /// The table's column, or the pivot's field (`표[열]` in a data model pivot).
    pub column: String,
    pub anchor: Anchor,
    /// Buttons side by side.
    pub columns: u32,
    /// The pivot table it filters, instead of a table.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pivot: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub linked_pivots: Vec<u32>,
    /// A 시간 표시 막대 instead of buttons (always of a pivot).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeline: Option<crate::timeline::Timeline>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SlicerItem {
    pub text: String,
    pub selected: bool,
    /// Some row with this value is left by the table's other filters.
    pub available: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SlicerView {
    pub slicer: Slicer,
    pub items: Vec<SlicerItem>,
    /// Some value is filtered out (the 필터 지우기 button is on).
    pub filtered: bool,
    /// What a timeline shows; `None` for a slicer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timeline: Option<crate::timeline::TimelineView>,
}

pub(crate) fn compatible(a: &crate::extras::PivotDef, b: &crate::extras::PivotDef) -> bool {
    if a.source != b.source { return false; }
    match &a.source {
        PivotSource::Range { range } => a.date_groups.is_empty() && b.date_groups.is_empty()
            && (a.sheet == b.sheet || range.contains('!')),
        _ => true,
    }
}

impl Workbook {
    fn slicer_target(&self, s: &Slicer) -> Option<(u32, CellRange, i32, bool)> {
        let t = self.tables_on_all().into_iter().find(|t| t.name.eq_ignore_ascii_case(&s.table))?;
        let i = t.columns.iter().position(|c| c.eq_ignore_ascii_case(&s.column))?;
        let data = CellRange { r0: t.range.r0 + t.header as i32, r1: t.range.r1 - t.totals as i32, ..t.range };
        Some((t.sheet, data, t.range.c0 + i as i32, t.header))
    }

    fn tables_on_all(&self) -> Vec<crate::sheetopts::TableView> {
        (0..self.sheet_names().len() as u32).flat_map(|s| self.tables_on(s)).collect()
    }

    pub fn slicers(&mut self, sheet: u32) -> Vec<SlicerView> {
        let mine: Vec<Slicer> = self.slicers.iter().filter(|s| s.sheet == sheet).cloned().collect();
        mine.iter()
            .map(|s| match s.pivot {
                Some(p) if s.timeline.is_some() => self.timeline_view(s, p),
                Some(p) => self.pivot_slicer_view(s, p),
                None => self.slicer_view(s),
            })
            .collect()
    }

    /// A pivot slicer's buttons: the field's values as of the pivot's last
    /// refresh; the selected ones are its filter on the field.
    fn pivot_slicer_view(&mut self, s: &Slicer, pivot: u32) -> SlicerView {
        let empty = SlicerView { slicer: s.clone(), items: Vec::new(), filtered: false, timeline: None };
        let Some(def) = self.pivots.iter().find(|p| p.id == pivot).cloned() else { return empty };
        let key = format!("{pivot}\u{1}{}\u{1}{}", s.column.to_lowercase(), serde_json::to_string(&(&def.source, &def.filters, &def.periods)).unwrap_or_default());
        let values = match self.pivot_slicer_items.get(&key) {
            Some(v) => v.clone(),
            None => match self.pivot_slicer_values(&def, &s.column) {
                Ok(v) => {
                    self.pivot_slicer_items.insert(key, v.clone());
                    v
                }
                Err(_) => return empty,
            },
        };
        let own = def.filters.iter().find(|f| f.field.eq_ignore_ascii_case(&s.column) && !f.values.is_empty());
        let items: Vec<SlicerItem> = values
            .into_iter()
            .map(|(text, available)| SlicerItem { selected: own.is_none_or(|f| f.values.iter().any(|v| *v == text)), text, available })
            .collect();
        let filtered = items.iter().any(|i| !i.selected);
        SlicerView { slicer: s.clone(), items, filtered, timeline: None }
    }

    /// 삽입 → 슬라이서 on a pivot table: a slicer for one of its source's
    /// fields, next to the pivot.
    pub fn add_pivot_slicer(&mut self, pivot: u32, field: &str, sheet: u32) -> Result<Slicer> {
        let def = self.pivots.iter().find(|p| p.id == pivot).cloned().ok_or_else(|| CellxError::Calc("피벗 테이블이 없습니다".into()))?;
        let fields = self.pivot_fields(&def.source, def.sheet)?;
        let field = match &def.source {
            PivotSource::Model => {
                let (t, c) = parse_model_field(field).ok_or_else(|| CellxError::Calc(format!("필드가 없습니다: {field}")))?;
                fields.into_iter().find(|f| parse_model_field(f).is_some_and(|(ft, fc)| ft.eq_ignore_ascii_case(&t) && fc.eq_ignore_ascii_case(&c)))
            }
            _ => fields.into_iter().find(|f| f.eq_ignore_ascii_case(field)),
        }
        .ok_or_else(|| CellxError::Calc(format!("필드가 없습니다: {field}")))?;
        let caption = match &def.source {
            PivotSource::Model => parse_model_field(&field).map(|(_, c)| c).unwrap_or_else(|| field.clone()),
            _ => field.clone(),
        };
        let name = self.new_slicer_name(&caption);
        let n = self.slicers.iter().filter(|s| s.sheet == sheet).count() as f64;
        let (row, col) = if sheet == def.sheet { (def.row, def.col + def.extent.1.max(1) + 1) } else { (1, 1) };
        let anchor = Anchor { row: row.max(1), col: col.max(1), dx: n * 24.0, dy: n * 24.0, width: 192.0, height: 252.0, no_print: false };
        let slicer = Slicer { id: self.next_object_id, sheet, name, caption, table: String::new(), column: field, anchor, columns: 1, linked_pivots: Vec::new(), pivot: Some(pivot), timeline: None };
        self.next_object_id += 1;
        self.guard_object(sheet, &slicer.anchor)?;
        let start = self.begin();
        self.slicers.push(slicer.clone());
        self.commit(start)?;
        Ok(slicer)
    }

    /// `슬라이서_열`, numbered when taken; also the slicer cache's defined name in xlsx.
    pub(crate) fn new_slicer_name(&self, column: &str) -> String {
        let taken = |n: &str| self.slicers.iter().any(|s| s.name.eq_ignore_ascii_case(n));
        let base = format!("슬라이서_{}", column.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect::<String>());
        std::iter::once(base.clone()).chain((1..).map(|n| format!("{base}{n}"))).find(|n| !taken(n)).unwrap_or(base)
    }

    /// The pivot slicers, which the project file keeps (`slicers.json`).
    pub fn pivot_slicers(&self) -> Vec<Slicer> {
        self.slicers.iter().filter(|s| s.pivot.is_some()).cloned().collect()
    }

    /// The pivot slicers of a project, in place of those read from its xlsx
    /// (whose pivots `pivots.json` replaced).
    pub(crate) fn set_pivot_slicers(&mut self, slicers: Vec<Slicer>) {
        self.slicers.retain(|s| s.pivot.is_none());
        self.next_object_id = self.next_object_id.max(slicers.iter().map(|s| s.id + 1).max().unwrap_or(1));
        // A table slicer read from the xlsx may have the id a saved one had.
        for s in &mut self.slicers {
            if slicers.iter().any(|x| x.id == s.id) {
                s.id = self.next_object_id;
                self.next_object_id += 1;
            }
        }
        self.slicers.extend(slicers);
    }

    fn slicer_view(&self, s: &Slicer) -> SlicerView {
        let Some((ts, data, col, _)) = self.slicer_target(s) else {
            return SlicerView { slicer: s.clone(), items: Vec::new(), filtered: false, timeline: None };
        };
        let filter = self.filters.iter().find(|f| f.sheet == ts);
        let own = filter.and_then(|f| f.columns.iter().find(|c| c.col == col));
        let mut items: Vec<(Scalar, SlicerItem)> = Vec::new();
        let mut cells = crate::color_filter::CellColors::new(self, ts);
        for row in data.r0..=data.r1 {
            let text = self.model().get_formatted_cell_value(ts, row, col).unwrap_or_default().trim().to_string();
            let available = filter.is_none_or(|f| cells.row_passes(row, f, Some(col)));
            match items.iter_mut().find(|(_, i)| i.text.eq_ignore_ascii_case(&text)) {
                Some((_, i)) => i.available |= available,
                None => {
                    let selected = own.and_then(|c| c.values.as_ref()).is_none_or(|v| v.iter().any(|x| x.trim().eq_ignore_ascii_case(&text)));
                    items.push((self.value(ts, row, col).unwrap_or(Scalar::Empty), SlicerItem { text, selected, available }));
                }
            }
        }
        items.sort_by(|a, b| crate::datatools::compare_values(&a.0, &b.0, false));
        let filtered = items.iter().any(|(_, i)| !i.selected);
        SlicerView { slicer: s.clone(), items: items.into_iter().map(|(_, i)| i).collect(), filtered, timeline: None }
    }

    /// 삽입 → 슬라이서: a slicer for a table's column, next to the table.
    pub fn add_slicer(&mut self, table: &str, column: &str, sheet: u32) -> Result<Slicer> {
        let t = self.tables_on_all().into_iter().find(|t| t.name.eq_ignore_ascii_case(table)).ok_or_else(|| CellxError::Calc(format!("표가 없습니다: {table}")))?;
        let column = t.columns.iter().find(|c| c.eq_ignore_ascii_case(column)).cloned().ok_or_else(|| CellxError::Calc(format!("열이 없습니다: {column}")))?;
        let name = self.new_slicer_name(&column);
        let n = self.slicers.iter().filter(|s| s.sheet == sheet).count() as f64;
        let anchor = Anchor { row: t.range.r0, col: t.range.c1 + 2, dx: n * 24.0, dy: n * 24.0, width: 192.0, height: 252.0, no_print: false };
        let slicer = Slicer { id: self.next_object_id, sheet, name, caption: column.clone(), table: t.name.clone(), column, anchor, columns: 1, linked_pivots: Vec::new(), pivot: None, timeline: None };
        self.next_object_id += 1;
        self.guard_object(sheet, &slicer.anchor)?;
        let start = self.begin();
        // The table's filter is what the slicer sets.
        if !self.filters.iter().any(|f| f.sheet == t.sheet) {
            let data_end = t.range.r1 - t.totals as i32;
            self.filters.push(crate::datatools::AutoFilter { sheet: t.sheet, range: CellRange { r1: data_end, ..t.range }, columns: Vec::new(), sort: None });
        }
        self.slicers.push(slicer.clone());
        self.commit(start)?;
        Ok(slicer)
    }

    /// Moves, resizes or renames a slicer, or changes its button columns.
    pub fn update_slicer(&mut self, mut slicer: Slicer) -> Result<()> {
        slicer.linked_pivots.sort_unstable();
        slicer.linked_pivots.dedup();
        let current = self.slicers.iter().find(|s| s.id == slicer.id);
        if let Some(s) = current {
            self.guard_object(s.sheet, &s.anchor)?;
        }
        let primary = current.and_then(|s| s.pivot);
        let timeline = current.is_some_and(|s| s.timeline.is_some());
        if !slicer.linked_pivots.is_empty() {
            let Some(base) = self.pivots.iter().find(|p| Some(p.id) == primary) else {
                return Err(CellxError::Calc("피벗 테이블이 없습니다".into()));
            };
            if slicer.linked_pivots.iter().any(|id| *id == base.id || !self.pivots.iter().any(|p| p.id == *id && if timeline { p.source == base.source } else { compatible(base, p) })) {
                return Err(CellxError::Calc("동일한 원본의 피벗 테이블만 연결할 수 있습니다".into()));
            }
        }
        let start = self.begin();
        if let Some(s) = self.slicers.iter_mut().find(|s| s.id == slicer.id) {
            *s = Slicer {
                sheet: s.sheet,
                table: s.table.clone(),
                column: s.column.clone(),
                name: s.name.clone(),
                pivot: s.pivot,
                timeline: s.timeline.map(|old| slicer.timeline.unwrap_or(old)),
                columns: slicer.columns.clamp(1, 20),
                anchor: Anchor { width: slicer.anchor.width.max(40.0), height: slicer.anchor.height.max(40.0), row: slicer.anchor.row.max(1), col: slicer.anchor.col.max(1), ..slicer.anchor },
                ..slicer
            };
        }
        self.commit(start)?;
        Ok(())
    }

    /// Sheet protection keeps the objects of a sheet as they are.
    pub(crate) fn guard_object(&self, sheet: u32, anchor: &Anchor) -> Result<()> {
        let at = CellRange { r0: anchor.row, c0: anchor.col, r1: anchor.row, c1: anchor.col };
        self.guard(sheet, at, crate::sheetopts::Guard::Objects)
    }

    pub fn delete_slicer(&mut self, id: u32) -> Result<()> {
        if let Some(s) = self.slicers.iter().find(|s| s.id == id) {
            self.guard_object(s.sheet, &s.anchor)?;
        }
        let start = self.begin();
        self.slicers.retain(|s| s.id != id);
        self.commit(start)?;
        Ok(())
    }

    /// Clicking buttons: the values to show, or `None` for 필터 지우기.
    pub fn slicer_select(&mut self, id: u32, values: Option<Vec<String>>) -> Result<RecalcStats> {
        let s = self.slicers.iter().find(|s| s.id == id && s.timeline.is_none()).cloned().ok_or_else(|| CellxError::Calc("슬라이서가 없습니다".into()))?;
        if let Some(p) = s.pivot {
            let mut ids = vec![p];
            ids.extend(s.linked_pivots);
            ids.sort_unstable();
            ids.dedup();
            return self.set_pivot_filters(&ids, &s.column, values);
        }
        let (ts, _, col, _) = self.slicer_target(&s).ok_or_else(|| CellxError::Calc(format!("슬라이서의 표나 열이 없습니다: {}[{}]", s.table, s.column)))?;
        self.set_filter_column(ts, ColumnFilter { col, values, conditions: Vec::new(), and: true, color: None })
    }

    /// The slicers as xlsx parts: table slicers, and the slicers of the pivots
    /// written as Excel pivot tables (`pivots`); the others live only in the
    /// project file.
    pub(crate) fn slicer_parts(&self, pivots: &[PivotXml]) -> Vec<(u32, SlicerXml)> {
        self.slicers
            .iter()
            .filter(|s| s.timeline.is_none())
            .filter_map(|s| {
                if let Some(id) = s.pivot {
                    let px = pivots.iter().find(|p| p.id == id)?;
                    let def = self.pivots.iter().find(|p| p.id == id)?;
                    let i = px.fields.iter().position(|f| f.eq_ignore_ascii_case(&s.column))?;
                    let shared = px.items.get(i)?.as_ref()?;
                    let own = def.filters.iter().find(|f| f.field.eq_ignore_ascii_case(&s.column) && !f.values.is_empty());
                    let items = shared.iter().map(|t| own.is_none_or(|f| f.values.iter().any(|v| v == t))).collect();
                    let tab = self.model().workbook.worksheets.get(px.sheet as usize)?.sheet_id;
                    let mut tables = vec![(tab, px.name.clone())];
                    for id in &s.linked_pivots {
                        if let Some(other) = pivots.iter().find(|p| p.id == *id && p.cache_id == px.cache_id) {
                            tables.push((self.model().workbook.worksheets.get(other.sheet as usize)?.sheet_id, other.name.clone()));
                        }
                    }
                    let (from, to) = self.to_marker(s.sheet, &s.anchor);
                    return Some((
                        s.sheet,
                        SlicerXml {
                            no_print: s.anchor.no_print,
                            name: s.caption.clone(),
                            cache: s.name.clone(),
                            caption: s.caption.clone(),
                            column: px.fields[i].clone(),
                            table: String::new(),
                            column_id: 0,
                            columns: s.columns,
                            from,
                            to,
                            cx: (s.anchor.width * EMU_PER_PX) as i64,
                            cy: (s.anchor.height * EMU_PER_PX) as i64,
                            pivot: Some(PivotSlicerXml { tables, cache_id: px.cache_id, items }),
                        },
                    ));
                }
                let t = self.model().workbook.tables.values().find(|t| t.name.eq_ignore_ascii_case(&s.table))?;
                let column_id = t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(&s.column))?.id;
                let (from, to) = self.to_marker(s.sheet, &s.anchor);
                Some((
                    s.sheet,
                    SlicerXml {
                        no_print: s.anchor.no_print,
                        name: s.caption.clone(),
                        cache: s.name.clone(),
                        caption: s.caption.clone(),
                        column: s.column.clone(),
                        table: t.name.clone(),
                        column_id,
                        columns: s.columns,
                        from,
                        to,
                        cx: (s.anchor.width * EMU_PER_PX) as i64,
                        cy: (s.anchor.height * EMU_PER_PX) as i64,
                        pivot: None,
                    },
                ))
            })
            .collect()
    }

    /// The slicers of an xlsx file; `pivots` gives (sheet, name, id) of the
    /// pivot tables read from it. A slicer connected to several pivot tables
    /// retains all compatible report connections.
    pub(crate) fn import_slicers(&mut self, xlsx: &[u8], pivots: &[(u32, String, u32)]) {
        for (sheet, x) in crate::ooxml::read_slicers(xlsx) {
            let sheet = sheet as u32;
            let pivot = if x.pivot_tables.is_empty() {
                None
            } else {
                let found = x.pivot_tables.iter().find_map(|(ps, pn)| pivots.iter().find(|(s, n, _)| s == ps && n == pn).map(|p| p.2));
                match found {
                    Some(id) => Some(id),
                    None => continue,
                }
            };
            let mut linked_pivots = Vec::new();
            if let Some(base) = self.pivots.iter().find(|p| Some(p.id) == pivot) {
                for (ps, pn) in &x.pivot_tables {
                    if let Some((_, _, id)) = pivots.iter().find(|(s,n,_)| s == ps && n == pn) {
                        if *id != base.id && self.pivots.iter().any(|p| p.id == *id && compatible(base,p)) {
                            linked_pivots.push(*id);
                        }
                    }
                }
            }
            let dx = x.from.col_off as f64 / EMU_PER_PX;
            let dy = x.from.row_off as f64 / EMU_PER_PX;
            let (width, height) = if x.cx > 0 && x.cy > 0 {
                (x.cx as f64 / EMU_PER_PX, x.cy as f64 / EMU_PER_PX)
            } else {
                (
                    ((x.from.col + 1)..=x.to.col).map(|c| self.col_px(sheet, c)).sum::<f64>() - dx + x.to.col_off as f64 / EMU_PER_PX,
                    ((x.from.row + 1)..=x.to.row).map(|r| self.row_px(sheet, r)).sum::<f64>() - dy + x.to.row_off as f64 / EMU_PER_PX,
                )
            };
            let id = self.next_object_id;
            self.next_object_id += 1;
            self.slicers.push(Slicer {
                id,
                sheet,
                name: x.cache,
                caption: if x.caption.is_empty() { x.column.clone() } else { x.caption },
                table: x.table,
                column: x.column,
                anchor: Anchor { row: x.from.row + 1, col: x.from.col + 1, dx, dy, width: width.max(40.0), height: height.max(40.0), no_print: x.no_print },
                columns: x.columns.max(1),
                linked_pivots,
                pivot,
                timeline: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slicer_filters_the_table_and_round_trips() {
        let mut wb = Workbook::new().unwrap();
        let rows = [["지역", "금액"], ["서울", "100"], ["부산", "50"], ["서울", "70"], ["대구", "30"]];
        let mut cells = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            for (j, v) in r.iter().enumerate() {
                cells.push((i as i32 + 1, j as i32 + 1, v.to_string()));
            }
        }
        wb.set_inputs(0, &cells).unwrap();
        wb.create_table(0, CellRange { r0: 1, c0: 1, r1: 5, c1: 2 }, true, "TableStyleMedium2").unwrap();
        let s = wb.add_slicer("표1", "지역", 0).unwrap();
        assert_eq!(s.name, "슬라이서_지역");
        let v = &wb.slicers(0)[0];
        assert_eq!(v.items.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), vec!["대구", "부산", "서울"]);
        assert!(!v.filtered);
        wb.slicer_select(s.id, Some(vec!["서울".into()])).unwrap();
        assert!(wb.model().workbook.worksheet(0).unwrap().rows.iter().any(|r| r.r == 3 && r.hidden));
        let v = &wb.slicers(0)[0];
        assert!(v.filtered && v.items[2].selected && !v.items[0].selected);
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("slicer.xlsx");
        wb.save_xlsx(&path).unwrap();
        let mut back = Workbook::open_xlsx(&path).unwrap();
        let v = &back.slicers(0)[0];
        assert_eq!((v.slicer.table.as_str(), v.slicer.column.as_str(), v.slicer.name.as_str()), ("표1", "지역", "슬라이서_지역"));
        assert!(v.filtered);
        back.slicer_select(v.slicer.id, None).unwrap();
        assert!(!back.slicers(0)[0].filtered);
    }

    fn texts(v: &SlicerView) -> Vec<(&str, bool, bool)> {
        v.items.iter().map(|i| (i.text.as_str(), i.selected, i.available)).collect()
    }

    /// The grand total of a pivot: its last cell.
    fn total(wb: &Workbook, id: u32) -> Scalar {
        let p = wb.pivots().into_iter().find(|p| p.id == id).unwrap();
        wb.value(p.sheet, p.row + p.extent.0 - 1, p.col + p.extent.1 - 1).unwrap()
    }

    fn part(path: &std::path::Path, prefix: &str) -> Vec<String> {
        use std::io::Read;
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let names: Vec<String> = zip.file_names().filter_map(|n| n.ok()).filter(|n| n.starts_with(prefix)).map(|n| n.to_string()).collect();
        names
            .iter()
            .map(|n| {
                let mut s = String::new();
                zip.by_name(n).unwrap().read_to_string(&mut s).unwrap();
                s
            })
            .collect()
    }

    #[test]
    fn pivot_slicers_filter_range_pivots_and_round_trip_as_excel_2010_slicers() {
        use crate::extras::{Aggregate, PivotDef, PivotSource, PivotValue};
        let mut wb = Workbook::new().unwrap();
        let rows = [["지역", "상품", "금액"], ["서울", "A", "100"], ["부산", "A", "50"], ["서울", "B", "30"], ["서울", "A", "20"]];
        let mut cells = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            for (j, v) in r.iter().enumerate() {
                cells.push((i as i32 + 1, j as i32 + 1, v.to_string()));
            }
        }
        wb.set_inputs(0, &cells).unwrap();
        let def = PivotDef {
            id: 0,
            source: PivotSource::Range { range: "A1:C5".into() },
            rows: vec!["지역".into()],
            columns: None,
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
        let p = wb.save_pivot(def, false).unwrap();
        assert!(wb.add_pivot_slicer(p.id, "없는 열", 0).is_err());
        // A field off the pivot's axes, and a row field.
        let goods = wb.add_pivot_slicer(p.id, "상품", 0).unwrap();
        let region = wb.add_pivot_slicer(p.id, "지역", 0).unwrap();
        assert_eq!((goods.pivot, goods.table.as_str(), goods.name.as_str()), (Some(p.id), "", "슬라이서_상품"));
        assert_eq!(region.anchor.col, 6 + 2 + 1);
        assert_eq!(texts(&wb.slicers(0)[0]), vec![("A", true, true), ("B", true, true)]);
        assert_eq!(total(&wb, p.id), Scalar::Number(200.0));

        wb.slicer_select(goods.id, Some(vec!["B".into()])).unwrap();
        assert_eq!(total(&wb, p.id), Scalar::Number(30.0));
        let views = wb.slicers(0);
        assert!(views[0].filtered && texts(&views[0]) == vec![("A", false, true), ("B", true, true)]);
        // 부산 has no B: greyed in the other slicer, which filters nothing.
        assert!(!views[1].filtered);
        assert_eq!(texts(&views[1]), vec![("부산", true, false), ("서울", true, true)]);
        assert_eq!(wb.pivots()[0].filters.len(), 1);
        // Undo takes the filter back.
        wb.undo().unwrap();
        assert_eq!(total(&wb, p.id), Scalar::Number(200.0));
        assert!(!wb.slicers(0)[0].filtered);
        wb.redo().unwrap();
        assert_eq!(total(&wb, p.id), Scalar::Number(30.0));

        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("pivot-slicer.xlsx");
        wb.save_xlsx(&path).unwrap();
        let caches = part(&path, "xl/slicerCaches/");
        assert_eq!(caches.len(), 2);
        let goods_cache = caches.iter().find(|c| c.contains(r#"sourceName="상품""#)).unwrap();
        assert!(goods_cache.contains(r#"<pivotTables><pivotTable tabId="1" name="피벗 테이블1"/></pivotTables>"#), "{goods_cache}");
        assert!(goods_cache.contains(r#"<tabular pivotCacheId="1"><items count="2"><i x="0"/><i x="1" s="1"/></items></tabular>"#), "{goods_cache}");
        assert!(part(&path, "xl/pivotCache/")[0].contains(r#"<x14:pivotCacheDefinition pivotCacheId="1"/>"#));
        // The slicer's field is no page field: its filter is in its items.
        let table = &part(&path, "xl/pivotTables/")[0];
        assert!(!table.contains("pageField"), "{table}");
        assert!(table.contains(r#"<pivotField multipleItemSelectionAllowed="1" showAll="0"><items count="3"><item x="0" h="1"/><item x="1"/>"#), "{table}");
        let book = &part(&path, "xl/workbook.xml")[0];
        assert!(book.contains("{BBE1A952-AA13-448e-AADC-164F8A28A991}") && !book.contains("{46BE6895-7355-4a93-B00E-2C351335B9C9}"));
        assert!(part(&path, "xl/worksheets/sheet1.xml")[0].contains("{A8765BA9-456A-4dab-B4F3-ACF838C121DE}"));
        assert!(part(&path, "xl/drawings/drawing")[0].contains(r#"Requires="a14""#));

        let mut back = Workbook::open_xlsx(&path).unwrap();
        let pivot = back.pivots()[0].id;
        let views = back.slicers(0);
        assert_eq!(views.len(), 2);
        let g = views.iter().find(|v| v.slicer.column == "상품").unwrap();
        assert_eq!((g.slicer.pivot, g.slicer.name.as_str()), (Some(pivot), "슬라이서_상품"));
        assert_eq!(texts(g), vec![("A", false, true), ("B", true, true)]);
        let id = g.slicer.id;
        back.slicer_select(id, None).unwrap();
        assert_eq!(total(&back, pivot), Scalar::Number(200.0));
        assert!(back.pivots()[0].filters.is_empty());
        // A second pivot over the same range shares a cache and one undo action.
        let mut second = wb.pivots()[0].clone();
        second.id = 0;
        second.col = 12;
        second.extent = (0, 0);
        second.filters.clear();
        let second = wb.save_pivot(second, false).unwrap();
        let mut linked = goods.clone();
        linked.linked_pivots = vec![second.id];
        wb.update_slicer(linked).unwrap();
        wb.slicer_select(goods.id, Some(vec!["B".into()])).unwrap();
        assert_eq!(total(&wb, second.id), Scalar::Number(30.0));
        wb.undo().unwrap();
        assert_eq!(total(&wb, second.id), Scalar::Number(200.0));
        wb.redo().unwrap();
        wb.save_xlsx(&path).unwrap();
        let mut restored = Workbook::open_xlsx(&path).unwrap();
        let shared = restored.slicers(0).into_iter().find(|v| v.slicer.column == "상품").unwrap().slicer;
        assert_eq!(shared.linked_pivots.len(), 1);
        restored.slicer_select(shared.id, None).unwrap();
        assert_eq!(total(&restored, shared.linked_pivots[0]), Scalar::Number(200.0));

        // Deleting the pivot deletes its slicers.
        back.delete_pivot(pivot).unwrap();
        assert!(back.slicers(0).is_empty());
    }

    #[test]
    fn slicers_of_data_sheet_and_data_model_pivots_are_kept_in_the_project() {
        use crate::extras::{Aggregate, PivotSource};
        let mut wb = crate::objects::tests::model_book();
        let mut table = crate::objects::tests::model_pivot(&["pid"], None, &[("amount", Aggregate::Sum)], 1);
        table.source = PivotSource::Table { name: "sales".into() };
        let table = wb.save_pivot(table, false).unwrap();
        let model = crate::objects::tests::model_pivot(&["customers[region]"], None, &[("sales[amount]", Aggregate::Sum)], 8);
        let model = wb.save_pivot(model, false).unwrap();
        let by_pid = wb.add_pivot_slicer(table.id, "pid", 0).unwrap();
        let by_category = wb.add_pivot_slicer(model.id, "products[category]", 0).unwrap();
        assert_eq!((by_category.caption.as_str(), by_category.column.as_str()), ("category", "products[category]"));
        assert_eq!(total(&wb, table.id), Scalar::Number(19.0));
        wb.slicer_select(by_pid.id, Some(vec!["p2".into()])).unwrap();
        assert_eq!(total(&wb, table.id), Scalar::Number(11.0));
        wb.slicer_select(by_category.id, Some(vec!["A".into()])).unwrap();
        assert_eq!(total(&wb, model.id), Scalar::Number(8.0));
        let views = wb.slicers(0);
        assert_eq!(texts(&views[1]), vec![("A", true, true), ("B", false, true)]);

        // Not in the xlsx (no Excel pivot tables), but in the project.
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("slicers.cellx");
        crate::project::save_project(&mut wb, &path).unwrap();
        let mut back = crate::project::open_project(&path).unwrap();
        let views = back.slicers(0);
        assert_eq!(views.len(), 2);
        assert_eq!((views[0].slicer.pivot, views[1].slicer.pivot), (Some(table.id), Some(model.id)));
        assert_eq!(texts(&views[0]), vec![("p1", false, true), ("p2", true, true)]);
        back.slicer_select(views[0].slicer.id, None).unwrap();
        assert_eq!(total(&back, table.id), Scalar::Number(19.0));
        // Ids stay unique after opening.
        let s = back.add_pivot_slicer(model.id, "customers[region]", 0).unwrap();
        assert!(back.pivots().iter().all(|p| p.id != s.id) && views.iter().all(|v| v.slicer.id != s.id));
    }
}
