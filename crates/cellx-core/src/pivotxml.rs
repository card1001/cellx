//! Pivot tables in xlsx: CellX's pivots of sheet ranges are written as real
//! Excel pivot tables (a cache that Excel refreshes when it opens the file),
//! and the pivot tables of xlsx files become CellX pivots again.

use crate::timeline::PivotPeriod;
use crate::calcfield::PivotCalcField;
use crate::extras::{parse_range, Aggregate, DateGroup, PivotDateGroup, PivotDef, PivotFilter, PivotSort, PivotSource, PivotSubtotal, PivotValue, ShowAs};
use crate::ooxml::esc;
use crate::pivot_subtotals::subtotal_item;
use crate::refs::column_name;
use crate::value::Scalar;
use ironcalc_base::{PivotDateGroup as LookupDateGroup, PivotGroupBy, PivotLayout, PivotLine, PivotRange, PivotTableLookup};
use std::collections::HashMap;
use std::sync::Arc;
use crate::workbook::Workbook;

/// The label of an item without a value (`key_text`).
const BLANK: &str = "(비어 있음)";

/// One pivot table with its cache, ready to write.
pub struct PivotXml {
    /// The sheet the table is on.
    pub sheet: u32,
    pub cache: String,
    pub table: String,
    /// The CellX pivot it is written from.
    pub id: u32,
    /// The table's name (`피벗 테이블1`), which slicer caches refer to.
    pub name: String,
    /// The cache's `cacheId` and `x14:pivotCacheDefinition pivotCacheId`.
    pub cache_id: u32,
    /// Field names, and the shared items of the fields listed as values (not
    /// as date groups), which a slicer's items point into.
    pub fields: Vec<String>,
    pub items: Vec<Option<Vec<String>>>,
}

fn subtotal(a: Aggregate) -> &'static str {
    match a {
        Aggregate::Sum => "sum",
        Aggregate::Count | Aggregate::CountDistinct => "count",
        Aggregate::Average => "average",
        Aggregate::Max => "max",
        Aggregate::Min => "min",
    }
}

fn aggregate(s: &str) -> Aggregate {
    match s {
        "count" | "countNums" => Aggregate::Count,
        "average" => Aggregate::Average,
        "max" => Aggregate::Max,
        "min" => Aggregate::Min,
        _ => Aggregate::Sum,
    }
}

/// The civil date (year, month, day) of an Excel serial number (1900 system,
/// with its 29 February 1900).
pub(crate) fn serial_date(serial: f64) -> (i64, u32, u32) {
    let serial = serial.floor() as i64;
    // Days since 1970-01-01: serial 25569 is 1970-01-01; before 1 March 1900
    // Excel counts the day that never was.
    let z = serial - 25569 + if serial < 61 { 1 } else { 0 } + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

fn in_period(serial: f64, (from, to): (i64, i64)) -> bool {
    (from..=to).contains(&(serial.floor() as i64))
}

/// A 1900-system serial number as an xlsx date and time.
fn date_time(serial: f64) -> String {
    let seconds = (serial.fract() * 86_400.0).round().min(86_399.0) as u32;
    let (y, m, d) = serial_date(serial);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

/// The period that a date field's hidden items stand for: the shown dates are
/// next to each other and blank is hidden.
fn hidden_as_period(field: &str, dates: &[String], hidden: &[usize], shown: &[usize]) -> Option<PivotPeriod> {
    let day = |x: &usize| dates.get(*x).filter(|d| !d.is_empty()).and_then(|d| d.get(..10));
    let from = shown.iter().filter_map(day).min()?;
    let to = shown.iter().filter_map(day).max()?;
    let fits = shown.iter().all(|x| day(x).is_some()) && !hidden.iter().filter_map(day).any(|d| d >= from && d <= to);
    fits.then(|| PivotPeriod { field: field.to_string(), from: from.to_string(), to: to.to_string() })
}

fn iso((y, m, d): (i64, u32, u32)) -> String {
    format!("{y:04}-{m:02}-{d:02}T00:00:00")
}

/// Excel's name for a date grouping in `rangePr groupBy`.
fn group_by(g: DateGroup) -> &'static str {
    match g {
        DateGroup::Year => "years",
        DateGroup::Quarter => "quarters",
        DateGroup::Month | DateGroup::YearMonth => "months",
    }
}

/// The items of a date grouping: Excel's "<start" and ">end" items around
/// the years present, the four quarters or the twelve months.
fn group_items(by: &str, years: (i64, i64), start: &str, end: &str) -> Vec<String> {
    let mut items = vec![format!("<{start}")];
    match by {
        "years" => items.extend((years.0..=years.1).map(|y| y.to_string())),
        "quarters" => items.extend((1..=4).map(|q| format!("{q}사분기"))),
        _ => items.extend((1..=12).map(|m| format!("{m}월"))),
    }
    items.push(format!(">{end}"));
    items
}

fn a1(r0: i32, c0: i32, r1: i32, c1: i32) -> String {
    format!("{}{}:{}{}", column_name(c0), r0, column_name(c1), r1)
}

impl Workbook {
    /// For each date field with a period filter (in any pivot table of the
    /// cache), its items: serial numbers in order, `None` for blank last.
    /// `None` when a period of this pivot table cannot be said with items: the
    /// field is grouped or also filtered by values, holds something besides
    /// dates, or no row is in the period.
    fn pivot_date_items(
        &self,
        def: &PivotDef,
        members: &[&PivotDef],
        (src, r0, c0, r1): (u32, i32, i32, i32),
        index: impl Fn(&str) -> Option<usize>,
    ) -> Option<HashMap<usize, Vec<Option<f64>>>> {
        let shift = if self.date1904() { 1462.0 } else { 0.0 };
        let mut out: HashMap<usize, Vec<Option<f64>>> = HashMap::new();
        for p in members.iter().flat_map(|m| m.periods.iter()) {
            let i = index(&p.field)?;
            if members.iter().any(|m| m.date_groups.iter().any(|g| index(&g.field) == Some(i)) || m.filters.iter().any(|f| index(&f.field) == Some(i))) {
                return None;
            }
            if out.contains_key(&i) {
                continue;
            }
            let mut dates = Vec::new();
            let mut blank = false;
            for row in (r0 + 1)..=r1 {
                match self.value(src, row, c0 + i as i32).ok()? {
                    Scalar::Number(n) if n >= 1.0 => dates.push(n + shift),
                    Scalar::Empty => blank = true,
                    _ => return None,
                }
            }
            dates.sort_by(|a, b| a.total_cmp(b));
            dates.dedup_by_key(|d| date_time(*d));
            if dates.is_empty() {
                return None;
            }
            let mut items: Vec<Option<f64>> = dates.into_iter().map(Some).collect();
            if blank {
                items.push(None);
            }
            out.insert(i, items);
        }
        for p in &def.periods {
            let days = crate::timeline::period_days(p).ok()?;
            if !out.get(&index(&p.field)?)?.iter().flatten().any(|d| in_period(*d, days)) {
                return None;
            }
        }
        Some(out)
    }

    /// The pivots of sheet ranges as xlsx parts; `cache_id` numbers the caches.
    pub(crate) fn pivot_parts(&self) -> Vec<PivotXml> {
        let names = self.sheet_names();
        let mut out: Vec<PivotXml> = Vec::new();
        let mut cache_count = 0u32;
        for def in &self.pivots {
            let k = out.len();
            let PivotSource::Range { range } = &def.source else { continue };
            let Some((sn, r0, c0, r1, c1)) = parse_range(range) else { continue };
            let Some(src) = (match sn {
                Some(n) => names.iter().position(|x| x.eq_ignore_ascii_case(&n)).map(|i| i as u32),
                None => Some(def.sheet),
            }) else {
                continue;
            };
            let (last_row, last_col) = self.dimensions(src).unwrap_or((r1, c1));
            let (r1, c1) = (r1.min(last_row.max(r0 + 1)), c1.min(last_col.max(c0)));
            let fields = crate::objects::header_names_pub(self, src, r0, c0, c1);
            let index = |name: &str| fields.iter().position(|f| f.eq_ignore_ascii_case(name));
            let axis: Vec<usize> = def.rows.iter().chain(def.columns.iter()).filter_map(|f| index(f)).collect();
            // Fields with a filter: their items are listed too, the values left
            // out of the filter hidden (h="1"); off the axes they are page fields.
            let filter_of = |i: usize| def.filters.iter().find(|f| index(&f.field) == Some(i));
            // Fields with a slicer list their items too; off the axes they are
            // no page fields (Excel keeps a slicer's filter in the items alone).
            let slicer_fields: Vec<usize> = self.slicers.iter().filter(|s| s.timeline.is_none() && (s.pivot == Some(def.id) || s.linked_pivots.contains(&def.id))).filter_map(|s| index(&s.column)).collect();
            let period_of = |i: usize| def.periods.iter().find(|p| index(&p.field) == Some(i));
            let listed: Vec<usize> = (0..fields.len()).filter(|i| axis.contains(i) || filter_of(*i).is_some() || period_of(*i).is_some() || slicer_fields.contains(i)).collect();
            let page_fields: Vec<usize> = listed.iter().copied().filter(|i| !axis.contains(i) && !slicer_fields.contains(i)).collect();
            // A connected group must use the same cache and field-item ordering.
            let peers: Vec<_> = self.pivots.iter().filter(|p| crate::slicers::compatible(def, p)).collect();
            let shared = self.slicers.iter().any(|s| s.timeline.is_none() && !s.linked_pivots.is_empty() && peers.iter().any(|p| s.pivot == Some(p.id)));
            // Calculated fields are cache fields, so a shared cache has those of
            // every table on it.
            let members: Vec<&PivotDef> = if shared { peers.clone() } else { vec![def] };
            let Some(calculated) = shared_calculated(&members, def.id, &fields) else { continue };
            let mut cache_list = listed.clone();
            if shared {
                for p in &peers {
                    cache_list.extend(p.rows.iter().chain(p.columns.iter()).filter_map(|f| index(f)));
                    cache_list.extend(p.filters.iter().filter_map(|f| index(&f.field)));
                    cache_list.extend(self.slicers.iter().filter(|s| s.timeline.is_none() && s.pivot == Some(p.id)).filter_map(|s| index(&s.column)));
                }
            }
            // Period filters (timelines) are kept as the dates they leave
            // selected. A pivot table that cannot say that stays plain cells.
            let Some(dated) = self.pivot_date_items(def, &members, (src, r0, c0, r1), index) else { continue };
            let mut plain: Vec<bool> = vec![false; fields.len()];
            // Cache fields: shared items for the fields on an axis (their values, in order).
            let mut items: Vec<Vec<String>> = vec![Vec::new(); fields.len()];
            let mut cache_fields = String::new();
            // Their labels in the pivot, for the collapsed ones.
            let mut keys: Vec<Vec<String>> = vec![Vec::new(); fields.len()];
            // Date groups of axis fields: Excel groups the field itself (by
            // years, quarters or months); quarters and months within a year add
            // a years field to the cache, before the field on the axis.
            let group_of = |i: usize| def.date_groups.iter().find(|g| index(&g.field) == Some(i)).map(|g| g.group);
            let mut year_fields: Vec<(usize, usize)> = Vec::new(); // (base field, added field)
            let mut extra_fields = String::new();
            let mut extra_items: Vec<Vec<String>> = Vec::new();
            for (i, name) in fields.iter().enumerate() {
                let col = c0 + i as i32;
                // Quarters and months within years need the years field
                // before them on the rows; a column field keeps its dates.
                let group = group_of(i).filter(|g| {
                    axis.contains(&i) && (!matches!(g, DateGroup::Quarter | DateGroup::YearMonth) || def.rows.iter().any(|f| index(f) == Some(i)))
                });
                let dates: Vec<f64> = match group {
                    Some(_) => {
                        let mut d: Vec<f64> = ((r0 + 1)..=r1)
                            .filter_map(|row| match self.value(src, row, col) {
                                Ok(Scalar::Number(n)) if n >= 1.0 => Some(n.floor()),
                                _ => None,
                            })
                            .collect();
                        d.sort_by(|a, b| a.total_cmp(b));
                        d.dedup();
                        d
                    }
                    None => Vec::new(),
                };
                if let (Some(g), Some(first), Some(last)) = (group, dates.first(), dates.last()) {
                    let (start, end) = (serial_date(*first), serial_date(*last + 1.0));
                    let (start_iso, end_iso) = (iso(start), iso(end));
                    let label = |d: (i64, u32, u32)| format!("{:04}-{:02}-{:02}", d.0, d.1, d.2);
                    let years = (start.0, serial_date(*last).0);
                    let by = group_by(g);
                    let shared: String = dates.iter().map(|d| format!(r#"<d v="{}"/>"#, iso(serial_date(*d)))).collect();
                    let two_level = matches!(g, DateGroup::Quarter | DateGroup::YearMonth);
                    let par = if two_level {
                        let added = fields.len() + year_fields.len();
                        year_fields.push((i, added));
                        let y_items = group_items("years", years, &label(start), &label(end));
                        let gi: String = y_items.iter().map(|t| format!(r#"<s v="{}"/>"#, esc(t))).collect();
                        extra_fields.push_str(&format!(
                            r#"<cacheField name="{}" numFmtId="0" databaseField="0"><fieldGroup base="{i}"><rangePr groupBy="years" startDate="{start_iso}" endDate="{end_iso}"/><groupItems count="{}">{gi}</groupItems></fieldGroup></cacheField>"#,
                            esc(&format!("{name} 연")),
                            y_items.len()
                        ));
                        extra_items.push(y_items);
                        format!(r#" par="{added}""#)
                    } else {
                        String::new()
                    };
                    items[i] = group_items(by, years, &label(start), &label(end));
                    let gi: String = items[i].iter().map(|t| format!(r#"<s v="{}"/>"#, esc(t))).collect();
                    cache_fields.push_str(&format!(
                        r#"<cacheField name="{}" numFmtId="14"><sharedItems containsSemiMixedTypes="0" containsNonDate="0" containsDate="1" containsString="0" minDate="{start_iso}" maxDate="{}" count="{}">{shared}</sharedItems><fieldGroup{par} base="{i}"><rangePr groupBy="{by}" startDate="{start_iso}" endDate="{end_iso}"/><groupItems count="{}">{gi}</groupItems></fieldGroup></cacheField>"#,
                        esc(name),
                        iso(serial_date(*last)),
                        dates.len(),
                        items[i].len()
                    ));
                    continue;
                }
                if let Some(dates) = dated.get(&i) {
                    plain[i] = true;
                    items[i] = dates.iter().map(|d| d.map_or(String::new(), date_time)).collect();
                    let shared: String = dates.iter().map(|d| d.map_or("<m/>".to_string(), |v| format!(r#"<d v="{}"/>"#, date_time(v)))).collect();
                    let filled: Vec<f64> = dates.iter().flatten().copied().collect();
                    let range = format!(r#"minDate="{}" maxDate="{}""#, date_time(filled[0]), date_time(filled[filled.len() - 1]));
                    let blank = if filled.len() < dates.len() { r#"containsBlank="1""# } else { r#"containsSemiMixedTypes="0""# };
                    cache_fields.push_str(&format!(
                        r#"<cacheField name="{}" numFmtId="14"><sharedItems {blank} containsNonDate="0" containsDate="1" containsString="0" {range} count="{}">{shared}</sharedItems></cacheField>"#,
                        esc(name),
                        dates.len()
                    ));
                    continue;
                }
                if cache_list.contains(&i) {
                    plain[i] = true;
                    let mut vals: Vec<(Scalar, String)> = Vec::new();
                    for row in (r0 + 1)..=r1 {
                        let text = self.model().get_formatted_cell_value(src, row, col).unwrap_or_default();
                        if !vals.iter().any(|(_, t)| *t == text) {
                            vals.push((self.value(src, row, col).unwrap_or(Scalar::Empty), text));
                        }
                    }
                    vals.sort_by(|a, b| crate::datatools::compare_values(&a.0, &b.0, false));
                    keys[i] = vals.iter().map(|(v, _)| crate::objects::key_text(v)).collect();
                    items[i] = vals.iter().map(|(_, t)| t.clone()).collect();
                    let shared: String = items[i].iter().map(|t| if t.is_empty() { "<m/>".to_string() } else { format!(r#"<s v="{}"/>"#, esc(t)) }).collect();
                    cache_fields.push_str(&format!(r#"<cacheField name="{}" numFmtId="0"><sharedItems containsBlank="{}" count="{}">{shared}</sharedItems></cacheField>"#, esc(name), items[i].iter().any(|t| t.is_empty()) as u8, items[i].len()));
                } else {
                    cache_fields.push_str(&format!(r#"<cacheField name="{}" numFmtId="0"><sharedItems/></cacheField>"#, esc(name)));
                }
            }
            // Calculated fields come last. Excel gives their formula in the
            // cache and sums them like any field.
            for f in &calculated {
                extra_fields.push_str(&format!(r#"<cacheField name="{}" numFmtId="0" formula="{}" databaseField="0"/>"#, esc(&f.name), esc(&f.formula)));
            }
            let field_count = fields.len() + year_fields.len() + calculated.len();
            let value_index = |v: &PivotValue| match def.calculated_of(v) {
                Some(k) => calculated.iter().position(|f| f.name.to_lowercase() == def.calculated[k].name.to_lowercase()).map(|k| fields.len() + year_fields.len() + k),
                None => index(&v.field),
            };
            let previous = out.iter().find(|x| shared && peers.iter().any(|p| p.id == x.id));
            let cache_id = previous.map(|x| x.cache_id).unwrap_or_else(|| {
                cache_count += 1;
                CACHE_ID_BASE + cache_count - 1
            });
            // Slicer caches name the cache by this id (Excel 2010).
            let slicer_ext = if !shared && slicer_fields.is_empty() {
                String::new()
            } else {
                format!(
                    r#"<extLst><ext uri="{{725AE2AE-9491-48be-B2B4-4EB974FC3084}}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:pivotCacheDefinition pivotCacheId="{cache_id}"/></ext></extLst>"#
                )
            };
            let cache = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><pivotCacheDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" refreshOnLoad="1" saveData="0" refreshedBy="CellX" createdVersion="6" refreshedVersion="6" minRefreshableVersion="3" recordCount="{}"><cacheSource type="worksheet"><worksheetSource ref="{}" sheet="{}"/></cacheSource><cacheFields count="{}">{cache_fields}{extra_fields}</cacheFields>{slicer_ext}</pivotCacheDefinition>"#,
                (r1 - r0).max(0),
                a1(r0, c0, r1, c1),
                esc(names.get(src as usize).map(String::as_str).unwrap_or("")),
                field_count
            );
            // The table: its fields, axes and values.
            let col_field = def.columns.as_deref().and_then(index);
            // With subtotals the axis fields have the form that looks like
            // CellX's output: tabular, or outline when they are above.
            let subtotaled = def.has_subtotals();
            let form = |top: bool| match (subtotaled, top) {
                (false, _) => "",
                (true, false) => r#" compact="0" outline="0""#,
                (true, true) => r#" compact="0""#,
            };
            let pivot_fields: String = (0..fields.len())
                .map(|i| {
                    let data = def.values.iter().any(|v| value_index(v) == Some(i));
                    let data = if data { r#" dataField="1""# } else { "" };
                    let axis_attr = if def.rows.iter().any(|f| index(f) == Some(i)) {
                        Some("axisRow")
                    } else if col_field == Some(i) {
                        Some("axisCol")
                    } else if page_fields.contains(&i) {
                        Some("axisPage")
                    } else {
                        None
                    };
                    match axis_attr.or_else(|| slicer_fields.contains(&i).then_some("")) {
                        Some(a) => {
                            let a = if a.is_empty() { String::new() } else { format!(r#" axis="{a}""#) };
                            let filter = filter_of(i);
                            let period = period_of(i).and_then(|p| crate::timeline::period_days(p).ok());
                            let its: String = items[i]
                                .iter()
                                .enumerate()
                                .map(|(x, text)| {
                                    // A filter lists dates, not their groups: grouped items stay shown.
                                    let hidden = match (period, dated.get(&i)) {
                                        (Some(days), Some(dates)) => !dates[x].is_some_and(|d| in_period(d, days)),
                                        _ => group_of(i).is_none() && filter.is_some_and(|f| !f.values.is_empty() && !f.values.iter().any(|v| v == text)),
                                    };
                                    // Collapsed: Excel's "hide details". Quarters and
                                    // months within a year are not one item each, so
                                    // those are not written.
                                    let label = match group_of(i) {
                                        _ if !axis.contains(&i) => None,
                                        None => keys[i].get(x).or(Some(text)).cloned(),
                                        Some(DateGroup::Year) => Some(text.clone()),
                                        Some(DateGroup::Month) if (1..=12).contains(&x) => Some(format!("{x:02}")),
                                        Some(_) => None,
                                    };
                                    let depth = def.rows.iter().position(|f| index(f) == Some(i));
                                    let sd = match (depth, label) {
                                        (Some(d), Some(label)) if def.is_collapsed(d, &label) => r#" sd="0""#,
                                        _ => "",
                                    };
                                    let h = if hidden { r#" h="1""# } else { "" };
                                    format!(r#"<item x="{x}"{h}{sd}/>"#)
                                })
                                .collect();
                            let multiple = if filter.is_some() || period.is_some() { r#" multipleItemSelectionAllowed="1""# } else { "" };
                            // Rows sorted by a value: the first row field, ordered by that data field.
                            // With subtotals CellX sorts the groups of every field.
                            let depth = def.rows.iter().position(|f| index(f) == Some(i));
                            let sorted = def.sort.filter(|_| depth == Some(0) || (subtotaled && depth.is_some()));
                            let sort_type = match sorted {
                                Some(s) if s.descending => r#" sortType="descending""#,
                                Some(_) => r#" sortType="ascending""#,
                                None => "",
                            };
                            let scope = match sorted {
                                Some(s) => format!(
                                    r#"<autoSortScope><pivotArea dataOnly="0" outline="0" fieldPosition="0"><references count="1"><reference field="4294967294" count="1" selected="0"><x v="{}"/></reference></references></pivotArea></autoSortScope>"#,
                                    s.value
                                ),
                                None => String::new(),
                            };
                            // Excel shows subtotals unless told not to; the
                            // default item is there only with them.
                            let outer = depth.filter(|d| d + 1 < def.rows.len());
                            let at = outer.map(|d| def.subtotal_at(d));
                            let own_form = if depth.is_some() || col_field == Some(i) { form(at == Some(Some(true))) } else { "" };
                            let (shown, default, count) = match at {
                                None => ("", r#"<item t="default"/>"#, 1),
                                Some(None) => (r#" defaultSubtotal="0""#, "", 0),
                                Some(Some(true)) => (r#" defaultSubtotal="1" subtotalTop="1""#, r#"<item t="default"/>"#, 1),
                                Some(Some(false)) => (r#" defaultSubtotal="1" subtotalTop="0""#, r#"<item t="default"/>"#, 1),
                            };
                            format!(r#"<pivotField{a}{data}{multiple}{own_form}{shown} showAll="0"{sort_type}><items count="{}">{its}{default}</items>{scope}</pivotField>"#, items[i].len() + count)
                        }
                        None => format!(r#"<pivotField{data} showAll="0"/>"#),
                    }
                })
                .chain(extra_items.iter().map(|its| {
                    let x: String = (0..its.len()).map(|x| format!(r#"<item x="{x}"/>"#)).collect();
                    format!(r#"<pivotField axis="axisRow"{} showAll="0" defaultSubtotal="0"><items count="{}">{x}</items></pivotField>"#, form(false), its.len())
                }))
                .chain((field_count - calculated.len()..field_count).map(|i| {
                    let data = if def.values.iter().any(|v| value_index(v) == Some(i)) { r#" dataField="1""# } else { "" };
                    format!(r#"<pivotField{data} dragToRow="0" dragToCol="0" dragToPage="0" showAll="0" defaultSubtotal="0"/>"#)
                }))
                .collect();
            // A field grouped within years has its years field just before it.
            let row_indices: Vec<usize> = def
                .rows
                .iter()
                .filter_map(|f| index(f))
                .flat_map(|i| year_fields.iter().filter(move |(base, _)| *base == i).map(|(_, added)| *added).chain(std::iter::once(i)))
                .collect();
            let row_fields: String = row_indices.iter().map(|i| format!(r#"<field x="{i}"/>"#)).collect();
            let mut cols: Vec<i32> = col_field.map(|i| i as i32).into_iter().collect();
            if def.values.len() > 1 {
                cols.push(-2);
            }
            let col_fields: String = cols.iter().map(|i| format!(r#"<field x="{i}"/>"#)).collect();
            let data_fields: String = def
                .values
                .iter()
                .zip(def.value_labels())
                .filter_map(|(v, label)| {
                    let i = value_index(v)?;
                    // 값 표시 형식; percentages with Excel's built-in 0.00% (10).
                    let percent = r#" numFmtId="10""#;
                    let (show, base, format) = match &v.show_as {
                        None => ("", 0, ""),
                        Some(ShowAs::PercentOfParentRow | ShowAs::PercentOfParentColumn) => ("", 0, percent),
                        Some(ShowAs::PercentOfTotal) => (r#" showDataAs="percentOfTotal""#, 0, r#" numFmtId="10""#),
                        Some(ShowAs::PercentOfColumn) => (r#" showDataAs="percentOfCol""#, 0, r#" numFmtId="10""#),
                        Some(ShowAs::PercentOfRow) => (r#" showDataAs="percentOfRow""#, 0, r#" numFmtId="10""#),
                        Some(ShowAs::RunningTotal { field }) => match index(field) {
                            Some(base) => (r#" showDataAs="runTotal""#, base, ""),
                            None => ("", 0, ""),
                        },
                    };
                    // Excel 2010's kinds are in an extension of the data field
                    // ([MS-XLSX] 2.2.4.5).
                    let parent = match &v.show_as {
                        Some(ShowAs::PercentOfParentRow) => Some("percentOfParentRow"),
                        Some(ShowAs::PercentOfParentColumn) => Some("percentOfParentCol"),
                        _ => None,
                    };
                    let end = match parent {
                        Some(kind) => format!(
                            r#"><extLst><ext uri="{{E15A36E0-9728-4e99-A89B-3F7291B0FE68}}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:dataField pivotShowAs="{kind}"/></ext></extLst></dataField>"#
                        ),
                        None => "/>".to_string(),
                    };
                    Some(format!(
                        r#"<dataField name="{}" fld="{i}" subtotal="{}"{show} baseField="{base}" baseItem="0"{format}{end}"#,
                        esc(&label),
                        subtotal(v.agg)
                    ))
                })
                .collect();
            let (rows, colsn) = (def.extent.0.max(1), def.extent.1.max(1));
            let location = a1(def.row, def.col, def.row + rows - 1, def.col + colsn - 1);
            let header_rows = if col_field.is_some() { 2 } else { 1 };
            let page_count = if page_fields.is_empty() { String::new() } else { format!(r#" rowPageCount="{}" colPageCount="1""#, page_fields.len()) };
            let page_xml = if page_fields.is_empty() {
                String::new()
            } else {
                let p: String = page_fields.iter().map(|i| format!(r#"<pageField fld="{i}" hier="-1"/>"#)).collect();
                format!(r#"<pageFields count="{}">{p}</pageFields>"#, page_fields.len())
            };
            // Keep the first N rows: Excel's top-10 filter on the first row
            // field, by the sorted value (largest first when descending).
            let top_xml = match (def.top, def.sort, def.rows.first().and_then(|f| index(f))) {
                (Some(n), Some(s), Some(f)) => format!(
                    r#"<filters count="1"><filter fld="{f}" type="count" evalOrder="-1" id="1" iMeasureFld="{}"><autoFilter ref="A1"><filterColumn colId="0"><top10{} val="{n}" filterVal="{n}"/></filterColumn></autoFilter></filter></filters>"#,
                    s.value,
                    if s.descending { "" } else { r#" top="0""# }
                ),
                _ => String::new(),
            };
            let (row_items, col_items) = self.pivot_items_xml(def, &items, index).unwrap_or_default();
            let table_form = if subtotaled { r#" compact="0" compactData="0""# } else { "" };
            let table = format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><pivotTableDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" name="피벗 테이블{}" cacheId="{}" applyNumberFormats="0" applyBorderFormats="0" applyFontFormats="0" applyPatternFormats="0" applyAlignmentFormats="0" applyWidthHeightFormats="1" dataCaption="값" updatedVersion="6" minRefreshableVersion="3" useAutoFormatting="1" itemPrintTitles="1" createdVersion="6" indent="0" outline="1" outlineData="1"{table_form} multipleFieldFilters="0"><location ref="{location}" firstHeaderRow="1" firstDataRow="{header_rows}" firstDataCol="{}"{page_count}/><pivotFields count="{}">{pivot_fields}</pivotFields>{}{row_items}{}{col_items}{page_xml}{}<pivotTableStyleInfo name="PivotStyleLight16" showRowHeaders="1" showColHeaders="1" showRowStripes="0" showColStripes="0" showLastColumn="1"/>{top_xml}</pivotTableDefinition>"#,
                k + 1,
                cache_id,
                row_indices.len().max(1),
                field_count,
                if row_fields.is_empty() { String::new() } else { format!(r#"<rowFields count="{}">{row_fields}</rowFields>"#, row_indices.len()) },
                if col_fields.is_empty() { String::new() } else { format!(r#"<colFields count="{}">{col_fields}</colFields>"#, cols.len()) },
                if data_fields.is_empty() { String::new() } else { format!(r#"<dataFields count="{}">{data_fields}</dataFields>"#, def.values.len()) },
            );
            let items = items.into_iter().zip(plain).map(|(it, p)| p.then_some(it)).collect();
            out.push(PivotXml { sheet: def.sheet, cache, table, id: def.id, name: format!("피벗 테이블{}", k + 1), cache_id, fields, items });
        }
        out
    }

    /// The `rowItems` and `colItems` of a pivot with subtotals: what each line
    /// of its cells stands for. `None` when CellX's lines are not the ones Excel
    /// would have (several values under a column field, date groups), or an
    /// item is not found among its field's: Excel lays the table out by itself
    /// when it opens the file. `items` are the texts of each field's items.
    fn pivot_items_xml(&self, def: &PivotDef, items: &[Vec<String>], index: impl Fn(&str) -> Option<usize>) -> Option<(String, String)> {
        let nv = def.values.len();
        if !def.has_subtotals() || nv == 0 || (nv > 1 && def.columns.is_some()) || !def.date_groups.is_empty() {
            return None;
        }
        let layout = match &def.excel_items {
            None => def.lookup.clone()?,
            // Cells read from a file and not refreshed: only if they are laid
            // out as CellX does.
            Some(read) => {
                let own = cellx_layout(def, |r, c| layout_text(&self.value(def.sheet, def.row + r, def.col + c).unwrap_or(Scalar::Empty)))?;
                if own.rows != read.rows || own.columns != read.columns {
                    return None;
                }
                Arc::new(own)
            }
        };
        let places = |field: &str| -> Option<HashMap<&str, usize>> { Some(items.get(index(field)?)?.iter().enumerate().map(|(k, t)| (t.as_str(), k)).collect()) };
        let rows: Vec<HashMap<&str, usize>> = def.rows.iter().map(|f| places(f)).collect::<Option<_>>()?;
        let find = |of: &HashMap<&str, usize>, text: &str| of.get(text).or_else(|| of.get("").filter(|_| text == BLANK)).copied();
        let x = |v: usize| if v == 0 { "<x/>".to_string() } else { format!(r#"<x v="{v}"/>"#) };
        const GRAND: &str = r#"<i t="grand"><x/></i>"#;
        let mut row_xml = String::new();
        let mut before: Vec<usize> = Vec::new();
        for line in &layout.rows {
            if line.items.is_empty() {
                row_xml.push_str(GRAND);
                continue;
            }
            let now: Vec<usize> = line.items.iter().zip(&rows).map(|((_, text), of)| find(of, text)).collect::<Option<_>>()?;
            // A subtotal above its group is the group's own line in outline form.
            let collapsed = def.is_collapsed(now.len() - 1, &line.items[now.len() - 1].1);
            let below = !collapsed && now.len() < rows.len() && def.subtotal_at(now.len() - 1) == Some(false);
            // `r`: how many items are the previous line's.
            let same = now.iter().zip(&before).take_while(|(a, b)| a == b).count().min(now.len() - 1);
            let kind = if below { r#" t="default""# } else { "" };
            let repeat = if same > 0 { format!(r#" r="{same}""#) } else { String::new() };
            let xs: String = now[same..].iter().map(|v| x(*v)).collect();
            row_xml.push_str(&format!("<i{kind}{repeat}>{xs}</i>"));
            before = now;
        }
        let col_xml: String = match &def.columns {
            Some(f) => {
                let of = places(f)?;
                let cols = layout.columns.iter().map(|line| match line.items.first() {
                    Some((_, text)) => Some(format!("<i>{}</i>", x(find(&of, text)?))),
                    None => Some(GRAND.to_string()),
                });
                cols.collect::<Option<_>>()?
            }
            None if nv == 1 => "<i/>".into(),
            None => (0..nv).map(|k| if k == 0 { "<i><x/></i>".to_string() } else { format!(r#"<i i="{k}">{}</i>"#, x(k)) }).collect(),
        };
        Some((
            format!(r#"<rowItems count="{}">{row_xml}</rowItems>"#, layout.rows.len()),
            format!(r#"<colItems count="{}">{col_xml}</colItems>"#, layout.columns.len()),
        ))
    }

    /// Whether a pivot is left out of xlsx files (its cells stay) because Excel
    /// might not read its calculated fields.
    pub(crate) fn has_unwritable_calculated_fields(&self) -> bool {
        self.pivots.iter().any(|p| !p.calculated.is_empty()) && {
            let written = self.pivot_parts();
            self.pivots.iter().any(|p| !p.calculated.is_empty() && !written.iter().any(|x| x.id == p.id))
        }
    }

    /// Pivot tables of an xlsx file over sheet ranges become CellX pivots.
    /// Gives (sheet, table name, pivot id) of each, for their slicers.
    pub(crate) fn import_pivot_tables(&mut self, xlsx: &[u8]) -> Vec<(u32, String, u32)> {
        let mut names = Vec::new();
        for (mut def, name) in pivot_defs_from_xlsx(xlsx, &self.sheet_names()) {
            def.id = self.next_object_id;
            self.next_object_id += 1;
            self.collapsed_labels(&mut def);
            def.lookup = self.pivot_layout(&def).map(Arc::new);
            names.push((def.sheet, name, def.id));
            self.pivots.push(def);
        }
        names
    }

    /// The collapsed items of a file CellX wrote are the cells' formatted
    /// texts ("1,000"); the pivot labels them by value ("1000").
    fn collapsed_labels(&self, def: &mut PivotDef) {
        let PivotSource::Range { range } = &def.source else { return };
        let Some((sn, r0, c0, r1, c1)) = parse_range(range) else { return };
        let names = self.sheet_names();
        let src = sn.and_then(|n| names.iter().position(|x| x.eq_ignore_ascii_case(&n))).map_or(def.sheet, |i| i as u32);
        let fields = crate::objects::header_names_pub(self, src, r0, c0, c1);
        for c in &mut def.collapsed {
            let Some(i) = fields.iter().position(|f| f.eq_ignore_ascii_case(&c.field)) else { continue };
            if def.date_groups.iter().any(|g| g.field == c.field) {
                continue;
            }
            let col = c0 + i as i32;
            let mut labels: HashMap<String, String> = HashMap::new();
            for row in (r0 + 1)..=r1.min(self.dimensions(src).map_or(r1, |d| d.0)) {
                let value = self.value(src, row, col).unwrap_or(Scalar::Empty);
                if !matches!(value, Scalar::Empty) {
                    let text = self.model().get_formatted_cell_value(src, row, col).unwrap_or_default();
                    labels.insert(text, crate::objects::key_text(&value));
                }
            }
            for item in &mut c.items {
                if let Some(label) = labels.get(item) {
                    *item = label.clone();
                }
            }
        }
    }

    /// What GETPIVOTDATA reads in a pivot table: the items Excel recorded for
    /// its cells, or else the cells as CellX lays them out (a table CellX
    /// wrote to the file, which has no items).
    pub(crate) fn pivot_layout(&self, def: &PivotDef) -> Option<PivotLayout> {
        if let Some(items) = &def.excel_items {
            return Some(items.clone());
        }
        cellx_layout(def, |r, c| {
            layout_text(&self.value(def.sheet, def.row + r, def.col + c).unwrap_or(Scalar::Empty))
        })
    }

    /// Tells the engine where the pivot tables are and what their rows and
    /// columns stand for, for GETPIVOTDATA.
    pub(crate) fn sync_pivot_lookups(&mut self) {
        let tables: Vec<PivotTableLookup> = self.pivots.iter().filter_map(table_lookup).collect();
        let now = &self.model().pivot_tables;
        if now.len() != tables.len() || now.iter().zip(&tables).any(|(a, b)| !a.same(b)) {
            self.model_mut().pivot_tables = Arc::new(tables);
        }
    }
}

/// The calculated fields of a cache with these source fields that `members`
/// share, for the table `id` on it. `None` when that table cannot be written
/// as an Excel pivot table: a formula Excel might not read, or a calculated
/// field that an earlier table defines differently.
fn shared_calculated(members: &[&PivotDef], id: u32, fields: &[String]) -> Option<Vec<PivotCalcField>> {
    let mut all: Vec<PivotCalcField> = Vec::new();
    let mut found = false;
    for def in members {
        let Some(own) = crate::calcfield::for_xlsx(&def.calculated, fields) else { continue };
        // The names CellX gives the years fields of date groups.
        if own.iter().any(|f| def.date_groups.iter().any(|g| f.name.eq_ignore_ascii_case(&format!("{} 연", g.field)))) {
            continue;
        }
        let same = |f: &PivotCalcField| all.iter().find(|a| a.name.to_lowercase() == f.name.to_lowercase());
        if own.iter().any(|f| same(f).is_some_and(|a| a.formula != f.formula)) {
            continue;
        }
        let new: Vec<PivotCalcField> = own.into_iter().filter(|f| same(f).is_none()).collect();
        all.extend(new);
        found |= def.id == id;
    }
    found.then_some(all)
}

fn table_lookup(def: &PivotDef) -> Option<PivotTableLookup> {
    let (height, width) = def.extent;
    if height <= 0 || width <= 0 {
        return None;
    }
    Some(PivotTableLookup { sheet: def.sheet, row: def.row, column: def.col, height, width, layout: def.lookup.clone()? })
}

/// Where the pivot tables of an xlsx file are, for a model read on its own
/// (`load_xlsx`). Only the tables with Excel's items: the cells of a table
/// CellX wrote are not read here.
pub(crate) fn pivot_lookups_from_xlsx(xlsx: &[u8], sheet_names: &[String]) -> Vec<PivotTableLookup> {
    pivot_defs_from_xlsx(xlsx, sheet_names)
        .into_iter()
        .filter_map(|(mut def, _)| {
            def.lookup = def.excel_items.clone().map(Arc::new);
            table_lookup(&def)
        })
        .collect()
}

/// The pivot tables of an xlsx file over sheet ranges, as CellX pivots (ids
/// not yet given), with their names.
fn pivot_defs_from_xlsx(xlsx: &[u8], names: &[String]) -> Vec<(PivotDef, String)> {
    let mut out = Vec::new();
    {
        for (sheet, table, cache) in crate::ooxml::read_pivot_tables(xlsx) {
            let Ok(t) = roxmltree::Document::parse(&table) else { continue };
            let Ok(c) = roxmltree::Document::parse(&cache) else { continue };
            let Some(ws) = c.descendants().find(|n| n.has_tag_name("worksheetSource")) else { continue };
            let Some(reference) = ws.attribute("ref") else { continue };
            let src_sheet = ws.attribute("sheet").map(str::to_string).or_else(|| names.get(sheet as usize).cloned()).unwrap_or_default();
            let fields: Vec<String> = c.descendants().filter(|n| n.has_tag_name("cacheField")).map(|n| n.attribute("name").unwrap_or("").to_string()).collect();
            let field = |n: roxmltree::Node| n.attribute("x").and_then(|x| x.parse::<i64>().ok()).filter(|x| *x >= 0).and_then(|x| fields.get(x as usize).cloned());
            // Cache fields Excel adds for grouping (years above months) are not source columns.
            let cache_nodes: Vec<roxmltree::Node> = c.descendants().filter(|n| n.has_tag_name("cacheField")).collect();
            let added: Vec<String> = cache_nodes.iter().filter(|n| n.attribute("databaseField") == Some("0")).map(|n| n.attribute("name").unwrap_or("").to_string()).collect();
            // Those with a formula are calculated fields. The formula is read
            // when the pivot is computed again, so any of Excel's opens here.
            let calculated: Vec<PivotCalcField> = cache_nodes
                .iter()
                .filter(|n| n.attribute("databaseField") == Some("0"))
                .filter_map(|n| Some(PivotCalcField { name: n.attribute("name")?.to_string(), formula: n.attribute("formula")?.to_string() }))
                .collect();
            let rows: Vec<String> = t
                .descendants()
                .filter(|n| n.has_tag_name("rowFields"))
                .flat_map(|r| r.children().filter(|n| n.has_tag_name("field")).filter_map(field).collect::<Vec<_>>())
                .filter(|name| !added.contains(name))
                .collect();
            let field_nodes = pivot_field_nodes(&t);
            // Excel shows subtotals unless a field says not to. A file CellX
            // wrote before it had them says nothing, so there they have to be
            // asked for.
            let ours = c.root_element().attribute("refreshedBy") == Some("CellX");
            let subtotals: Vec<PivotSubtotal> = rows
                .iter()
                .take(rows.len().saturating_sub(1))
                .filter_map(|name| {
                    let node = field_nodes.get(fields.iter().position(|f| f == name)?)?;
                    let on = |a: &str| node.attribute(a).map(|v| v == "1" || v == "true");
                    if !on("defaultSubtotal").unwrap_or(!ours) {
                        return None;
                    }
                    // Tabular form has them below whatever subtotalTop says.
                    let top = on("subtotalTop").unwrap_or(true) && on("outline").unwrap_or(true);
                    Some(PivotSubtotal { field: name.clone(), top })
                })
                .collect();
            let group_by_of = |n: &roxmltree::Node| {
                n.children()
                    .find(|g| g.has_tag_name("fieldGroup"))
                    .and_then(|g| g.children().find(|r| r.has_tag_name("rangePr")))
                    .and_then(|r| r.attribute("groupBy"))
                    .map(str::to_string)
            };
            let date_groups: Vec<PivotDateGroup> = cache_nodes
                .iter()
                .filter(|n| n.attribute("databaseField") != Some("0"))
                .filter_map(|n| {
                    let by = group_by_of(n)?;
                    let within_years = n
                        .children()
                        .find(|g| g.has_tag_name("fieldGroup"))
                        .and_then(|g| g.attribute("par")?.parse::<usize>().ok())
                        .and_then(|p| cache_nodes.get(p))
                        .and_then(group_by_of)
                        .is_some_and(|b| b == "years");
                    let group = match (by.as_str(), within_years) {
                        ("years", _) => DateGroup::Year,
                        ("quarters", _) => DateGroup::Quarter,
                        ("months", true) => DateGroup::YearMonth,
                        ("months", false) => DateGroup::Month,
                        _ => return None,
                    };
                    Some(PivotDateGroup { field: n.attribute("name")?.to_string(), group })
                })
                .collect();
            let columns = t.descendants().filter(|n| n.has_tag_name("colFields")).flat_map(|r| r.children().filter(|n| n.has_tag_name("field")).filter_map(field).collect::<Vec<_>>()).next();
            let values: Vec<PivotValue> = t
                .descendants()
                .filter(|n| n.has_tag_name("dataField"))
                .filter_map(|d| {
                    let f = d.attribute("fld")?.parse::<usize>().ok()?;
                    // Excel always sums a calculated field.
                    let agg = match cache_nodes.get(f)?.attribute("formula") {
                        Some(_) => Aggregate::Sum,
                        None => aggregate(d.attribute("subtotal").unwrap_or("sum")),
                    };
                    // Excel 2010's kinds: `x14:dataField` in the field's extension.
                    let extended = d.descendants().find_map(|n| n.attribute("pivotShowAs"));
                    let show_as = match extended.or_else(|| d.attribute("showDataAs")) {
                        Some("percentOfParentRow") => Some(ShowAs::PercentOfParentRow),
                        Some("percentOfParentCol") => Some(ShowAs::PercentOfParentColumn),
                        Some("percentOfTotal") => Some(ShowAs::PercentOfTotal),
                        Some("percentOfCol") => Some(ShowAs::PercentOfColumn),
                        Some("percentOfRow") => Some(ShowAs::PercentOfRow),
                        // A base that Excel added for grouping (years above
                        // months) is no field of the CellX pivot.
                        Some("runTotal") => d
                            .attribute("baseField")
                            .and_then(|x| x.parse::<usize>().ok())
                            .and_then(|x| fields.get(x))
                            .filter(|f| !added.contains(f))
                            .map(|f| ShowAs::RunningTotal { field: f.clone() }),
                        _ => None,
                    };
                    Some(PivotValue { field: fields.get(f)?.clone(), agg, measure: None, show_as })
                })
                .collect();
            // Items of each cache field, as text, for the filters.
            let shared: Vec<Vec<String>> = c
                .descendants()
                .filter(|n| n.has_tag_name("cacheField"))
                .map(|f| {
                    f.children()
                        .find(|n| n.has_tag_name("sharedItems"))
                        .map(|si| si.children().filter(|n| n.is_element()).map(|n| n.attribute("v").unwrap_or("").to_string()).collect())
                        .unwrap_or_default()
                })
                .collect();
            // Cache fields that list dates (not grouped ones).
            let date_fields: Vec<bool> = c
                .descendants()
                .filter(|n| n.has_tag_name("cacheField"))
                .map(|f| {
                    !f.children().any(|n| n.has_tag_name("fieldGroup"))
                        && f.children().any(|n| n.has_tag_name("sharedItems") && n.attribute("containsDate") == Some("1") && n.children().any(|d| d.has_tag_name("d")))
                })
                .collect();
            let mut filters = Vec::new();
            let mut periods = Vec::new();
            let mut sort = None;
            for (i, pf) in field_nodes.iter().enumerate() {
                let Some(name) = fields.get(i) else { continue };
                let items: Vec<roxmltree::Node> = pf.descendants().filter(|n| n.has_tag_name("item") && n.attribute("t").is_none()).collect();
                let period = if date_fields.get(i) == Some(&true) && items.iter().any(|n| n.attribute("h") == Some("1")) {
                    let index = |hidden: bool| -> Vec<usize> {
                        items.iter().filter(|n| (n.attribute("h") == Some("1")) == hidden).filter_map(|n| n.attribute("x")?.parse().ok()).collect()
                    };
                    shared.get(i).and_then(|dates| hidden_as_period(name, dates, &index(true), &index(false)))
                } else {
                    None
                };
                if let Some(period) = period {
                    periods.push(period);
                } else if items.iter().any(|n| n.attribute("h") == Some("1")) {
                    let values = items
                        .iter()
                        .filter(|n| n.attribute("h") != Some("1"))
                        .filter_map(|n| n.attribute("x")?.parse::<usize>().ok())
                        .filter_map(|x| shared.get(i)?.get(x).cloned())
                        .collect();
                    filters.push(PivotFilter { field: name.clone(), values });
                }
                if let Some(order) = pf.attribute("sortType").filter(|o| *o != "manual") {
                    let value = pf
                        .descendants()
                        .find(|n| n.has_tag_name("reference") && n.attribute("field") == Some("4294967294"))
                        .and_then(|r| r.children().find(|n| n.has_tag_name("x")))
                        .and_then(|x| x.attribute("v")?.parse::<usize>().ok());
                    if let Some(value) = value {
                        sort = Some(PivotSort { value, descending: order == "descending" });
                    }
                }
            }
            let top = t
                .descendants()
                .find(|n| n.has_tag_name("top10"))
                .and_then(|n| n.attribute("val")?.parse::<f64>().ok())
                .map(|v| v as u32);
            let Some(loc) = t.descendants().find(|n| n.has_tag_name("location")).and_then(|l| l.attribute("ref")) else { continue };
            let Some((_, lr0, lc0, lr1, lc1)) = parse_range(loc) else { continue };
            if values.is_empty() && rows.is_empty() {
                continue;
            }
            let name = t.root_element().attribute("name").unwrap_or("").to_string();
            // `sd="0"`: the item's details are hidden (collapsed).
            let collapsed: Vec<crate::pivot_drill::PivotCollapse> = rows
                .iter()
                .take(rows.len().saturating_sub(1))
                .filter_map(|name| {
                    let i = fields.iter().position(|f| f == name)?;
                    let cache_field = cache_nodes.get(i)?;
                    let by = group_by_of(cache_field);
                    let items: Vec<String> = field_nodes
                        .get(i)?
                        .descendants()
                        .filter(|n| n.has_tag_name("item") && n.attribute("t").is_none() && n.attribute("sd") == Some("0"))
                        .filter_map(|n| n.attribute("x")?.parse::<usize>().ok())
                        .filter_map(|x| match by.as_deref() {
                            // A grouped field's items index its group items.
                            Some(by) => {
                                let group = cache_field.descendants().find(|n| n.has_tag_name("groupItems"))?;
                                let text = group.children().filter(|n| n.is_element()).nth(x)?.attribute("v")?;
                                match by {
                                    "years" => Some(text.to_string()),
                                    "months" if (1..=12).contains(&x) => Some(format!("{x:02}")),
                                    _ => None,
                                }
                            }
                            None => {
                                let item = cache_field.children().find(|n| n.has_tag_name("sharedItems"))?.children().filter(|n| n.is_element()).nth(x)?;
                                Some(if item.has_tag_name("m") { BLANK.to_string() } else { cache_item(&item) })
                            }
                        })
                        .collect();
                    (!items.is_empty()).then(|| crate::pivot_drill::PivotCollapse { field: name.clone(), items })
                })
                .collect();
            out.push((PivotDef {
                id: 0,
                source: PivotSource::Range { range: format!("{}!{reference}", crate::workbook::quote_sheet(&src_sheet)) },
                rows,
                columns,
                values,
                calculated,
                sheet,
                row: lr0,
                col: lc0,
                extent: (lr1 - lr0 + 1, lc1 - lc0 + 1),
                filters,
                date_groups,
                periods,
                sort,
                top,
                subtotals: subtotals,
                collapsed,
                excel_items: excel_items(&t, &c),
                lookup: None,
            }, name));
        }
    }
    out
}

/// The table's fields, in the cache's order (without the `x14:pivotField` that
/// may be in a field's extension).
fn pivot_field_nodes<'a, 'i>(t: &'a roxmltree::Document<'i>) -> Vec<roxmltree::Node<'a, 'i>> {
    let list = t.descendants().find(|n| n.has_tag_name("pivotFields"));
    list.map(|l| l.children().filter(|n| n.has_tag_name("pivotField")).collect()).unwrap_or_default()
}

/// A cell's text for `cellx_layout`: a blank cell has none, unlike the label of
/// an item without a value.
pub(crate) fn layout_text(s: &Scalar) -> String {
    if matches!(s, Scalar::Empty) { String::new() } else { crate::objects::key_text(s) }
}

/// Excel's caption of a value: "Sum of Score".
fn excel_caption(v: &PivotValue, field: &str) -> String {
    let agg = match v.agg {
        Aggregate::Sum => "Sum",
        Aggregate::Count => "Count",
        Aggregate::Average => "Average",
        Aggregate::Max => "Max",
        Aggregate::Min => "Min",
        Aggregate::CountDistinct => "Distinct Count",
    };
    format!("{agg} of {field}")
}

/// What each row and column of a pivot table's cells stands for, as CellX
/// lays them out (`write_pivot`): a caption row when there is a column field,
/// a heading row, a line per item (row fields side by side), subtotals above
/// or below their groups, and a grand total row; value columns per column item, then the totals. `cell`
/// gives the text of a cell from the table's first one. `None` when the cells
/// are not laid out that way.
pub(crate) fn cellx_layout(def: &PivotDef, cell: impl Fn(i32, i32) -> String) -> Option<PivotLayout> {
    let (h, w) = def.extent;
    let nr = def.rows.len() as i32;
    let nv = def.values.len().max(1) as i32;
    let header_rows = if def.columns.is_some() { 2 } else { 1 };
    if h <= header_rows || w <= 0 {
        return None;
    }
    let labels: Vec<String> = if def.values.is_empty() {
        vec!["개수".into()]
    } else {
        def.value_labels()
    };
    let data_fields: Vec<Vec<String>> = if def.values.is_empty() {
        vec![vec!["개수".into(), "Count".into()]]
    } else {
        def.values
            .iter()
            .zip(&labels)
            .map(|(v, l)| {
                let f = def.field_label(&v.field);
                // The number a repeated value has at the end of its heading.
                let number = l.strip_prefix(&def.value_label(v)).unwrap_or("");
                vec![l.clone(), f.clone(), format!("{}{number}", excel_caption(v, &f))]
            })
            .collect()
    };
    // The heading row names the row fields.
    let row_fields: Vec<String> = def.rows.iter().map(|f| def.field_label(f)).collect();
    let column_field = def.columns.as_ref().map(|f| def.field_label(f));
    for (k, f) in row_fields.iter().enumerate() {
        if cell(header_rows - 1, k as i32) != *f {
            return None;
        }
    }
    let line = |offset: i32, items: Vec<(String, String)>, data: Option<usize>| PivotLine { offset, items, data };
    let mut rows: Vec<PivotLine> = (header_rows..h - 1)
        .map(|i| {
            let mut labels: Vec<String> = (0..nr).map(|k| cell(i, k)).collect();
            if let Some(d) = def.subtotal_depth(&labels) {
                labels.truncate(d + 1);
                labels[d] = subtotal_item(&labels[d]).to_string();
            } else if let Some(d) = (0..labels.len()).find(|&d| def.is_collapsed(d, &labels[d])) {
                labels.truncate(d + 1);
            }
            line(i, row_fields.iter().cloned().zip(labels).collect(), None)
        })
        .collect();
    rows.push(line(h - 1, Vec::new(), None));
    let mut columns = Vec::new();
    match &column_field {
        None => {
            if w != nr + nv {
                return None;
            }
            columns.extend((0..nv).map(|j| line(nr + j, Vec::new(), Some(j as usize))));
        }
        Some(field) => {
            let label_cols = nr.max(1);
            if (w - label_cols) % nv != 0 || (w - label_cols) / nv < 1 {
                return None;
            }
            let keys = (w - label_cols) / nv - 1;
            let suffix = format!(" - {}", labels[0]);
            for k in 0..keys {
                let c = label_cols + k * nv;
                let head = cell(1, c);
                let item = if nv > 1 { head.strip_suffix(&suffix)?.to_string() } else { head };
                columns.extend((0..nv).map(|j| line(c + j, vec![(field.clone(), item.clone())], Some(j as usize))));
            }
            columns.extend((0..nv).map(|j| line(label_cols + keys * nv + j, Vec::new(), Some(j as usize))));
        }
    }
    // CellX's group labels: "2024", "2024-Q1", "03", "2024-03".
    let date_groups = def
        .date_groups
        .iter()
        .map(|g| LookupDateGroup {
            field: def.field_label(&g.field),
            by: match g.group {
                DateGroup::Year => PivotGroupBy::Years,
                DateGroup::Quarter => PivotGroupBy::YearQuarters,
                DateGroup::Month => PivotGroupBy::Months,
                DateGroup::YearMonth => PivotGroupBy::YearMonths,
            },
            items: Vec::new(),
            range: None,
        })
        .collect();
    Some(PivotLayout {
        data_fields,
        row_fields,
        column_fields: column_field.into_iter().collect(),
        rows,
        columns,
        date_groups,
    })
}

/// Excel's text for a cache item: a date as its serial number, so that
/// GETPIVOTDATA finds it by a date value.
fn cache_item(n: &roxmltree::Node) -> String {
    let v = n.attribute("v").unwrap_or("");
    match n.tag_name().name() {
        "m" => "(blank)".into(),
        "d" => date_serial(v).map(|d| format!("{d}")).unwrap_or_else(|| v.to_string()),
        "b" => if v == "1" || v.eq_ignore_ascii_case("true") { "TRUE" } else { "FALSE" }.into(),
        _ => v.to_string(),
    }
}

/// `2020-01-05T06:00:00` as an Excel serial number (1900 date system).
fn date_serial(v: &str) -> Option<f64> {
    let (date, time) = v.split_once('T').unwrap_or((v, "00:00:00"));
    let mut d = date.split('-').map(|x| x.parse::<i64>());
    let (y, m, day) = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?);
    // Days from 1970-01-01 (Howard Hinnant's days_from_civil).
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    let mut serial = (days + 25569) as f64;
    if serial < 61.0 {
        serial -= 1.0; // Excel's 1900-02-29
    }
    let mut t = time.split(':').map(|x| x.parse::<f64>().unwrap_or(0.0));
    let secs = t.next().unwrap_or(0.0) * 3600.0 + t.next().unwrap_or(0.0) * 60.0 + t.next().unwrap_or(0.0);
    Some(serial + secs / 86400.0)
}

/// What each row and column of an Excel pivot table's cells stands for, from
/// its `rowItems` and `colItems` (compact, outline and tabular forms alike:
/// the items say which lines are subtotals and which value a line holds).
/// `None` when the table has no items (a table CellX wrote).
fn excel_items(t: &roxmltree::Document, c: &roxmltree::Document) -> Option<PivotLayout> {
    if !t.descendants().any(|n| n.has_tag_name("rowItems") || n.has_tag_name("colItems")) {
        return None;
    }
    let cache_fields: Vec<roxmltree::Node> = c.descendants().filter(|n| n.has_tag_name("cacheField")).collect();
    let names: Vec<String> = cache_fields.iter().map(|n| n.attribute("name").unwrap_or("").to_string()).collect();
    // Items of each cache field (a grouped field's are its group items).
    let shared: Vec<Vec<String>> = cache_fields
        .iter()
        .map(|f| {
            let list = f
                .descendants()
                .find(|n| n.has_tag_name("groupItems"))
                .or_else(|| f.children().find(|n| n.has_tag_name("sharedItems")));
            list.map(|l| l.children().filter(|n| n.is_element()).map(|n| cache_item(&n)).collect()).unwrap_or_default()
        })
        .collect();
    // Items of each pivot field: indexes into the cache field's items.
    let pivot_items: Vec<Vec<Option<usize>>> = pivot_field_nodes(t)
        .iter()
        .map(|pf| {
            pf.descendants()
                .filter(|n| n.has_tag_name("item"))
                .map(|n| n.attribute("x").and_then(|x| x.parse().ok()))
                .collect()
        })
        .collect();
    // Fields grouped by dates, times or numbers in steps (`rangePr`), with
    // their group items in order.
    let date_groups: Vec<LookupDateGroup> = cache_fields
        .iter()
        .zip(&shared)
        .filter_map(|(f, items)| {
            let range = f
                .children()
                .find(|n| n.has_tag_name("fieldGroup"))?
                .children()
                .find(|n| n.has_tag_name("rangePr"))?;
            // `groupBy` is "range" when it is left out.
            let by = match range.attribute("groupBy").unwrap_or("range") {
                "years" => PivotGroupBy::Years,
                "quarters" => PivotGroupBy::Quarters,
                "months" => PivotGroupBy::Months,
                "days" => PivotGroupBy::Days,
                "hours" => PivotGroupBy::Hours,
                "minutes" => PivotGroupBy::Minutes,
                "seconds" => PivotGroupBy::Seconds,
                "range" => PivotGroupBy::Range,
                _ => return None,
            };
            let number = |num: &str, date: &str| {
                range.attribute(num).and_then(|v| v.parse::<f64>().ok()).or_else(|| range.attribute(date).and_then(date_serial))
            };
            let steps = match (number("startNum", "startDate"), number("endNum", "endDate")) {
                (Some(start), Some(end)) => Some(PivotRange {
                    start: if by == PivotGroupBy::Days { start.floor() } else { start },
                    end,
                    interval: range.attribute("groupInterval").and_then(|v| v.parse().ok()).unwrap_or(1.0),
                }),
                _ => None,
            };
            if by == PivotGroupBy::Range && steps.is_none() {
                return None;
            }
            Some(LookupDateGroup { field: f.attribute("name")?.to_string(), by, items: items.clone(), range: steps })
        })
        .collect();
    let item_text = |field: usize, v: usize| -> Option<String> {
        let x = (*pivot_items.get(field)?.get(v)?)?;
        shared.get(field)?.get(x).cloned()
    };
    let data_fields: Vec<Vec<String>> = t
        .descendants()
        // Not the `x14:dataField` inside one.
        .filter(|n| n.has_tag_name("dataField") && n.attribute("fld").is_some())
        .map(|d| {
            let mut v = Vec::new();
            v.extend(d.attribute("name").map(str::to_string));
            v.extend(d.attribute("fld").and_then(|f| f.parse::<usize>().ok()).and_then(|f| names.get(f)).cloned());
            v
        })
        .collect();
    let axis_fields = |tag: &str| -> Vec<i64> {
        t.descendants()
            .find(|n| n.has_tag_name(tag))
            .map(|r| r.children().filter(|n| n.has_tag_name("field")).filter_map(|n| n.attribute("x")?.parse().ok()).collect())
            .unwrap_or_default()
    };
    let location = t.descendants().find(|n| n.has_tag_name("location"))?;
    let first = |a: &str| location.attribute(a).and_then(|v| v.parse::<i32>().ok()).unwrap_or(0);
    let lines = |fields: &[i64], tag: &str, start: i32| -> Option<Vec<PivotLine>> {
        let has_data = fields.contains(&-2);
        let Some(node) = t.descendants().find(|n| n.has_tag_name(tag)) else {
            // No items on this axis: one line for everything, unless it has fields.
            return fields.is_empty().then(|| vec![PivotLine { offset: start, items: Vec::new(), data: None }]);
        };
        let mut out = Vec::new();
        let mut current: Vec<usize> = Vec::new();
        for (k, i) in node.children().filter(|n| n.has_tag_name("i")).enumerate() {
            let kind = i.attribute("t").unwrap_or("data");
            // `r`: how many of the previous line's items this one repeats.
            let repeat: usize = i.attribute("r").and_then(|r| r.parse().ok()).unwrap_or(0);
            let xs = i.children().filter(|n| n.has_tag_name("x")).map(|x| x.attribute("v").and_then(|v| v.parse().ok()).unwrap_or(0));
            current.truncate(repeat);
            current.extend(xs);
            let mut data = if has_data { Some(i.attribute("i").and_then(|v| v.parse().ok()).unwrap_or(0)) } else { None };
            let mut items = Vec::new();
            match kind {
                "blank" => continue,
                "grand" => {}
                _ => {
                    for (pos, v) in current.iter().enumerate() {
                        let f = *fields.get(pos)?;
                        if f == -2 {
                            data = Some(*v);
                        } else if f >= 0 {
                            items.push((names.get(f as usize)?.clone(), item_text(f as usize, *v)?));
                        }
                    }
                }
            }
            out.push(PivotLine { offset: start + k as i32, items, data });
        }
        Some(out)
    };
    let row_fields = axis_fields("rowFields");
    let col_fields = axis_fields("colFields");
    let field_names = |f: &[i64]| f.iter().filter(|x| **x >= 0).filter_map(|x| names.get(*x as usize).cloned()).collect::<Vec<_>>();
    Some(PivotLayout {
        data_fields,
        row_fields: field_names(&row_fields),
        column_fields: field_names(&col_fields),
        rows: lines(&row_fields, "rowItems", first("firstDataRow"))?,
        columns: lines(&col_fields, "colItems", first("firstDataCol"))?,
        date_groups,
    })
}

/// Pivot caches are numbered from here (Excel's own start at 0 or 1).
pub(crate) const CACHE_ID_BASE: u32 = 1;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extras::PivotDef;

    fn line(offset: i32, items: &[(&str, &str)], data: Option<usize>) -> PivotLine {
        PivotLine { offset, items: items.iter().map(|(f, i)| (f.to_string(), i.to_string())).collect(), data }
    }

    #[test]
    fn excel_row_and_column_items_become_the_getpivotdata_layout() {
        // Apache POI 54436.xlsx: Category on rows, Sum of Score.
        let table = r#"<pivotTableDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" name="PivotTable2" cacheId="30" dataCaption="Values"><location ref="A8:B11" firstHeaderRow="1" firstDataRow="1" firstDataCol="1"/><pivotFields count="3"><pivotField axis="axisRow" showAll="0"><items count="3"><item x="0"/><item x="1"/><item t="default"/></items></pivotField><pivotField showAll="0"/><pivotField dataField="1" showAll="0"/></pivotFields><rowFields count="1"><field x="0"/></rowFields><rowItems count="3"><i><x/></i><i><x v="1"/></i><i t="grand"><x/></i></rowItems><colItems count="1"><i/></colItems><dataFields count="1"><dataField name="Sum of Score" fld="2" baseField="0" baseItem="0"/></dataFields></pivotTableDefinition>"#;
        let cache = r#"<pivotCacheDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cacheSource type="worksheet"><worksheetSource ref="A1:C6" sheet="Sheet1"/></cacheSource><cacheFields count="3"><cacheField name="Category" numFmtId="0"><sharedItems count="2"><s v="Category 1"/><s v="Category 2"/></sharedItems></cacheField><cacheField name="Question" numFmtId="0"><sharedItems/></cacheField><cacheField name="Score" numFmtId="0"><sharedItems containsNumber="1" minValue="1" maxValue="5"/></cacheField></cacheFields></pivotCacheDefinition>"#;
        let t = roxmltree::Document::parse(table).unwrap();
        let c = roxmltree::Document::parse(cache).unwrap();
        let l = excel_items(&t, &c).unwrap();
        assert_eq!(l.data_fields, vec![vec!["Sum of Score".to_string(), "Score".to_string()]]);
        assert_eq!(l.row_fields, vec!["Category".to_string()]);
        assert_eq!(l.rows, vec![line(1, &[("Category", "Category 1")], None), line(2, &[("Category", "Category 2")], None), line(3, &[], None)]);
        assert_eq!(l.columns, vec![line(1, &[], None)]);

        // Two row fields in compact form (group lines hold the subtotals), the
        // values on columns, a date item.
        let table = r#"<pivotTableDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><location ref="A3:C9" firstHeaderRow="1" firstDataRow="1" firstDataCol="1"/><pivotFields count="4"><pivotField axis="axisRow"><items count="3"><item x="1"/><item x="0"/><item t="default"/></items></pivotField><pivotField axis="axisRow"><items count="3"><item x="0"/><item x="1"/><item t="default"/></items></pivotField><pivotField dataField="1"/><pivotField dataField="1"/></pivotFields><rowFields count="2"><field x="0"/><field x="1"/></rowFields><rowItems count="6"><i><x/></i><i r="1"><x/></i><i r="1"><x v="1"/></i><i><x v="1"/></i><i r="1"><x/></i><i t="grand"><x/></i></rowItems><colFields count="1"><field x="-2"/></colFields><colItems count="2"><i><x/></i><i i="1"><x v="1"/></i></colItems><dataFields count="2"><dataField name="Sum of Sales" fld="2"/><dataField name="Count of Orders" fld="3" subtotal="count"/></dataFields></pivotTableDefinition>"#;
        let cache = r#"<pivotCacheDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cacheFields count="4"><cacheField name="Region"><sharedItems><s v="West"/><s v="East"/></sharedItems></cacheField><cacheField name="Day"><sharedItems containsDate="1"><d v="2026-01-15T00:00:00"/><d v="1900-01-01T00:00:00"/></sharedItems></cacheField><cacheField name="Sales"><sharedItems/></cacheField><cacheField name="Orders"><sharedItems/></cacheField></cacheFields></pivotCacheDefinition>"#;
        let t = roxmltree::Document::parse(table).unwrap();
        let c = roxmltree::Document::parse(cache).unwrap();
        let l = excel_items(&t, &c).unwrap();
        assert_eq!(l.column_fields, Vec::<String>::new());
        assert_eq!(
            l.rows,
            vec![
                line(1, &[("Region", "East")], None),
                line(2, &[("Region", "East"), ("Day", "46037")], None),
                line(3, &[("Region", "East"), ("Day", "1")], None),
                line(4, &[("Region", "West")], None),
                line(5, &[("Region", "West"), ("Day", "46037")], None),
                line(6, &[], None),
            ]
        );
        assert_eq!(l.columns, vec![line(1, &[], Some(0)), line(2, &[], Some(1))]);
        // CellX's own pivot XML has no items: its output is read as CellX's layout.
        let bare = r#"<pivotTableDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><location ref="A1:B4" firstHeaderRow="1" firstDataRow="1" firstDataCol="1"/><rowFields count="1"><field x="0"/></rowFields></pivotTableDefinition>"#;
        assert!(excel_items(&roxmltree::Document::parse(bare).unwrap(), &c).is_none());
    }

    #[test]
    fn excel_date_groups_are_part_of_the_getpivotdata_layout() {
        // Date grouped by years (a field Excel adds) and months, both on rows.
        let table = r#"<pivotTableDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><location ref="A3:B7" firstHeaderRow="1" firstDataRow="1" firstDataCol="1"/><pivotFields count="3"><pivotField axis="axisRow"><items count="4"><item x="0"/><item x="1"/><item x="2"/><item t="default"/></items></pivotField><pivotField dataField="1"/><pivotField axis="axisRow"><items count="3"><item x="0"/><item x="1"/><item t="default"/></items></pivotField></pivotFields><rowFields count="2"><field x="2"/><field x="0"/></rowFields><rowItems count="4"><i><x v="1"/></i><i r="1"><x v="1"/></i><i r="1"><x v="2"/></i><i t="grand"><x/></i></rowItems><colItems count="1"><i/></colItems><dataFields count="1"><dataField name="Sum of Sales" fld="1"/></dataFields></pivotTableDefinition>"#;
        let cache = r#"<pivotCacheDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cacheFields count="3"><cacheField name="Date" numFmtId="14"><sharedItems containsDate="1"/><fieldGroup par="2" base="0"><rangePr groupBy="months" startDate="2024-01-05T00:00:00" endDate="2024-02-09T00:00:00"/><groupItems count="14"><s v="&lt;1/5/2024"/><s v="Jan"/><s v="Feb"/><s v="Mar"/><s v="Apr"/><s v="May"/><s v="Jun"/><s v="Jul"/><s v="Aug"/><s v="Sep"/><s v="Oct"/><s v="Nov"/><s v="Dec"/><s v="&gt;2/9/2024"/></groupItems></fieldGroup></cacheField><cacheField name="Sales"><sharedItems/></cacheField><cacheField name="Years" numFmtId="0" databaseField="0"><fieldGroup base="0"><rangePr groupBy="years" startDate="2024-01-05T00:00:00" endDate="2024-02-09T00:00:00"/><groupItems count="3"><s v="&lt;1/5/2024"/><s v="2024"/><s v="&gt;2/9/2024"/></groupItems></fieldGroup></cacheField></cacheFields></pivotCacheDefinition>"#;
        let t = roxmltree::Document::parse(table).unwrap();
        let c = roxmltree::Document::parse(cache).unwrap();
        let l = excel_items(&t, &c).unwrap();
        assert_eq!(l.rows[1], line(2, &[("Years", "2024"), ("Date", "Jan")], None));
        let by: Vec<(&str, PivotGroupBy, usize)> = l.date_groups.iter().map(|g| (g.field.as_str(), g.by, g.items.len())).collect();
        assert_eq!(by, vec![("Date", PivotGroupBy::Months, 14), ("Years", PivotGroupBy::Years, 3)]);
    }

    #[test]
    fn excel_number_steps_and_hours_are_part_of_the_getpivotdata_layout() {
        // Price grouped from 10 to 29 in steps of 10 (no `groupBy`: a range),
        // Time grouped by hours.
        let table = r#"<pivotTableDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><location ref="A3:B6" firstHeaderRow="1" firstDataRow="1" firstDataCol="1"/><pivotFields count="3"><pivotField axis="axisRow"><items count="3"><item x="1"/><item x="2"/><item t="default"/></items></pivotField><pivotField dataField="1"/><pivotField/></pivotFields><rowFields count="1"><field x="0"/></rowFields><rowItems count="3"><i><x/></i><i><x v="1"/></i><i t="grand"><x/></i></rowItems><colItems count="1"><i/></colItems><dataFields count="1"><dataField name="Sum of Sales" fld="1"/></dataFields></pivotTableDefinition>"#;
        let cache = r#"<pivotCacheDefinition xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><cacheFields count="3"><cacheField name="Price" numFmtId="0"><sharedItems containsNumber="1"/><fieldGroup base="0"><rangePr autoStart="0" autoEnd="0" startNum="10" endNum="29" groupInterval="10"/><groupItems count="4"><s v="&lt;10"/><s v="10-19"/><s v="20-29"/><s v="&gt;29"/></groupItems></fieldGroup></cacheField><cacheField name="Sales"><sharedItems/></cacheField><cacheField name="Time" numFmtId="21"><sharedItems containsDate="1"/><fieldGroup base="2"><rangePr groupBy="hours" startDate="1899-12-30T08:00:00" endDate="1899-12-30T17:00:00"/><groupItems count="26"><s v="&lt;8:00"/><s v="12 AM"/><s v="1 AM"/><s v="2 AM"/><s v="3 AM"/><s v="4 AM"/><s v="5 AM"/><s v="6 AM"/><s v="7 AM"/><s v="8 AM"/><s v="9 AM"/><s v="10 AM"/><s v="11 AM"/><s v="12 PM"/><s v="1 PM"/><s v="2 PM"/><s v="3 PM"/><s v="4 PM"/><s v="5 PM"/><s v="6 PM"/><s v="7 PM"/><s v="8 PM"/><s v="9 PM"/><s v="10 PM"/><s v="11 PM"/><s v="&gt;17:00"/></groupItems></fieldGroup></cacheField></cacheFields></pivotCacheDefinition>"#;
        let t = roxmltree::Document::parse(table).unwrap();
        let c = roxmltree::Document::parse(cache).unwrap();
        let l = excel_items(&t, &c).unwrap();
        assert_eq!(l.rows[0], line(1, &[("Price", "10-19")], None));
        let price = &l.date_groups[0];
        assert_eq!((price.field.as_str(), price.by), ("Price", PivotGroupBy::Range));
        assert_eq!(price.range, Some(PivotRange { start: 10.0, end: 29.0, interval: 10.0 }));
        let time = &l.date_groups[1];
        assert_eq!((time.field.as_str(), time.by, time.items.len()), ("Time", PivotGroupBy::Hours, 26));
    }

    #[test]
    fn range_pivots_are_written_as_excel_pivot_tables_and_read_back() {
        let mut wb = Workbook::new().unwrap();
        let rows = [["지역", "상품", "금액"], ["서울", "A", "100"], ["부산", "A", "50"], ["서울", "B", "30"]];
        let mut cells = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            for (j, v) in r.iter().enumerate() {
                cells.push((i as i32 + 1, j as i32 + 1, v.to_string()));
            }
        }
        wb.set_inputs(0, &cells).unwrap();
        let def = PivotDef {
            id: 0,
            source: PivotSource::Range { range: "Sheet1!A1:C4".into() },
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
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("pivot.xlsx");
        wb.save_xlsx(&path).unwrap();
        // The parts Excel needs are there.
        let mut z = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut read = |n: &str| {
            let mut s = String::new();
            std::io::Read::read_to_string(&mut z.by_name(n).unwrap(), &mut s).unwrap();
            s
        };
        let cache = read("xl/pivotCache/pivotCacheDefinition1.xml");
        assert!(cache.contains(r#"<worksheetSource ref="A1:C4" sheet="Sheet1"/>"#));
        assert!(cache.contains(r#"<s v="부산"/><s v="서울"/>"#));
        let table = read("xl/pivotTables/pivotTable1.xml");
        assert!(table.contains(r#"<rowFields count="1"><field x="0"/></rowFields>"#));
        assert!(table.contains(r#"<colFields count="1"><field x="1"/></colFields>"#));
        assert!(table.contains(r#"subtotal="sum""#));
        let wbx = read("xl/workbook.xml");
        assert!(wbx.contains(r#"<pivotCache cacheId="1" r:id="#));
        roxmltree::Document::parse(&wbx).unwrap();
        // Opening it again gives a live pivot.
        let back = Workbook::open_xlsx(&path).unwrap();
        let p = &back.pivots()[0];
        assert_eq!((p.rows.clone(), p.columns.clone(), p.values[0].field.as_str(), p.row, p.col), (vec!["지역".to_string()], Some("상품".to_string()), "금액", 1, 6));
        assert!(matches!(&p.source, PivotSource::Range { range } if range == "Sheet1!A1:C4"));
    }

    #[test]
    fn show_values_as_is_written_and_read_back() {
        let mut wb = Workbook::new().unwrap();
        let rows = [["지역", "상품", "금액"], ["서울", "A", "100"], ["부산", "A", "50"], ["서울", "B", "50"]];
        let cells: Vec<_> = rows.iter().enumerate()
            .flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (i as i32 + 1, j as i32 + 1, v.to_string())))
            .collect();
        wb.set_inputs(0, &cells).unwrap();
        let value = |show_as| PivotValue { field: "금액".into(), agg: Aggregate::Sum, measure: None, show_as };
        let values = vec![
            value(None),
            value(Some(ShowAs::PercentOfTotal)),
            value(Some(ShowAs::PercentOfColumn)),
            value(Some(ShowAs::PercentOfRow)),
            value(Some(ShowAs::RunningTotal { field: "상품".into() })),
        ];
        let def = PivotDef {
            id: 0,
            source: PivotSource::Range { range: "Sheet1!A1:C4".into() },
            rows: vec!["지역".into()],
            columns: Some("상품".into()),
            values: values.clone(),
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
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("show-as.xlsx");
        wb.save_xlsx(&path).unwrap();
        let mut z = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut table = String::new();
        std::io::Read::read_to_string(&mut z.by_name("xl/pivotTables/pivotTable1.xml").unwrap(), &mut table).unwrap();
        roxmltree::Document::parse(&table).unwrap();
        // Data field names differ (Excel refuses a table that repeats one).
        for part in [
            r#"<dataField name="합계 : 금액" fld="2" subtotal="sum" baseField="0" baseItem="0"/>"#,
            r#"<dataField name="합계 : 금액2" fld="2" subtotal="sum" showDataAs="percentOfTotal" baseField="0" baseItem="0" numFmtId="10"/>"#,
            r#"<dataField name="합계 : 금액3" fld="2" subtotal="sum" showDataAs="percentOfCol" baseField="0" baseItem="0" numFmtId="10"/>"#,
            r#"<dataField name="합계 : 금액4" fld="2" subtotal="sum" showDataAs="percentOfRow" baseField="0" baseItem="0" numFmtId="10"/>"#,
            r#"<dataField name="합계 : 금액5" fld="2" subtotal="sum" showDataAs="runTotal" baseField="1" baseItem="0"/>"#,
        ] {
            assert!(table.contains(part), "{part}\n{table}");
        }
        let mut back = Workbook::open_xlsx(&path).unwrap();
        assert_eq!(back.pivots()[0].values, values);
        // Refreshing gives the same cells again.
        let text = |wb: &Workbook| -> Vec<String> {
            (0..def.extent.0)
                .flat_map(|r| (0..def.extent.1).map(move |c| (r, c)))
                .map(|(r, c)| wb.model().get_formatted_cell_value(0, 1 + r, 6 + c).unwrap())
                .collect()
        };
        back.refresh_pivots().unwrap();
        assert_eq!(text(&wb), text(&back));
    }

    fn calc(name: &str, formula: &str) -> PivotCalcField {
        PivotCalcField { name: name.into(), formula: formula.into() }
    }

    /// 날짜, 매출 and '단위 비용' with a pivot by 날짜 at F1.
    fn calculated_book(calculated: Vec<PivotCalcField>, values: &[(&str, Option<ShowAs>)], group: Option<DateGroup>) -> (Workbook, PivotDef) {
        let mut wb = Workbook::new().unwrap();
        let rows = [["날짜", "매출", "단위 비용"], ["45000", "100", "60"], ["45100", "50", "50"], ["45400", "0", "10"]];
        let cells: Vec<_> = rows.iter().enumerate()
            .flat_map(|(i, r)| r.iter().enumerate().map(move |(j, v)| (i as i32 + 1, j as i32 + 1, v.to_string())))
            .collect();
        wb.set_inputs(0, &cells).unwrap();
        let def = PivotDef {
            id: 0,
            source: PivotSource::Range { range: "Sheet1!A1:C4".into() },
            rows: vec!["날짜".into()],
            columns: None,
            values: values.iter().map(|(f, s)| PivotValue { field: f.to_string(), agg: Aggregate::Sum, measure: None, show_as: s.clone() }).collect(),
            calculated,
            sheet: 0,
            row: 1,
            col: 6,
            extent: (0, 0),
            filters: Vec::new(),
            date_groups: group.map(|group| PivotDateGroup { field: "날짜".into(), group }).into_iter().collect(),
            periods: Vec::new(),
            sort: None,
            top: None,
            subtotals: Vec::new(),
            collapsed: Vec::new(),
            excel_items: None,
            lookup: None,
        };
        let def = wb.save_pivot(def, false).unwrap();
        (wb, def)
    }

    fn cell_texts(wb: &Workbook, def: &PivotDef) -> Vec<String> {
        (0..def.extent.0)
            .flat_map(|r| (0..def.extent.1).map(move |c| (r, c)))
            .map(|(r, c)| wb.model().get_formatted_cell_value(0, def.row + r, def.col + c).unwrap())
            .collect()
    }

    #[test]
    fn calculated_fields_are_written_and_read_back() {
        let fields = vec![calc("이익", "매출 - '단위 비용'"), calc("이익 률", "IF(매출 > 0, 이익 / 매출, 1 / 매출)"), calc("안 씀", "매출 * 2")];
        let values = [("매출", None), ("이익", None), ("이익", Some(ShowAs::PercentOfTotal)), ("이익 률", None)];
        // Months within years add a cache field before the calculated ones.
        for (group, first) in [(None, 3), (Some(DateGroup::YearMonth), 4)] {
            let (wb, def) = calculated_book(fields.clone(), &values, group);
            assert!(!wb.has_project_metadata());
            let part = wb.pivot_parts().remove(0);
            let cache = roxmltree::Document::parse(&part.cache).unwrap();
            let table = roxmltree::Document::parse(&part.table).unwrap();
            let cache_fields: Vec<_> = cache.descendants().filter(|n| n.has_tag_name("cacheField")).collect();
            let pivot_fields: Vec<_> = table.descendants().filter(|n| n.has_tag_name("pivotField")).collect();
            assert_eq!((cache_fields.len(), pivot_fields.len()), (first + 3, first + 3));
            let count = |d: &roxmltree::Document, tag: &str| d.descendants().find(|n| n.has_tag_name(tag)).unwrap().attribute("count").unwrap().to_string();
            assert_eq!(count(&cache, "cacheFields"), (first + 3).to_string());
            assert_eq!(count(&table, "pivotFields"), (first + 3).to_string());
            for (k, f) in fields.iter().enumerate() {
                let n = cache_fields[first + k];
                assert_eq!((n.attribute("name"), n.attribute("formula"), n.attribute("databaseField")), (Some(f.name.as_str()), Some(f.formula.as_str()), Some("0")));
                assert_eq!(pivot_fields[first + k].attribute("dataField"), (k < 2).then_some("1"));
            }
            let data: Vec<_> = table.descendants().filter(|n| n.has_tag_name("dataField")).map(|n| n.attribute("fld").unwrap().to_string()).collect();
            assert_eq!(data, [1, first, first, first + 1].map(|i| i.to_string()));

            let path = crate::project::new_work_dir().unwrap().join("calculated.xlsx");
            wb.save_xlsx(&path).unwrap();
            let mut back = Workbook::open_xlsx(&path).unwrap();
            let p = back.pivots()[0].clone();
            assert_eq!((&p.calculated, &p.values, &p.rows), (&def.calculated, &def.values, &def.rows));
            back.refresh_pivots().unwrap();
            assert_eq!(cell_texts(&wb, &def), cell_texts(&back, &def));
        }
    }

    #[test]
    fn calculated_fields_cellx_cannot_read_do_not_break_the_file() {
        let (mut wb, def) = calculated_book(vec![calc("이익", "매출 - '단위 비용'")], &[("매출", None), ("이익", None)], None);
        let shown = cell_texts(&wb, &def);
        // As if Excel had written a function CellX has not got.
        let odd = calc("이익", "VALUE(TEXT(매출,\"0\"))-'단위 비용'");
        wb.pivots[0].calculated = vec![odd.clone()];
        let path = crate::project::new_work_dir().unwrap().join("odd.xlsx");
        wb.save_xlsx(&path).unwrap();
        let mut back = Workbook::open_xlsx(&path).unwrap();
        assert_eq!(back.pivots()[0].calculated, [odd.clone()]);
        assert_eq!(cell_texts(&back, &def), shown);
        // Refreshing says why it cannot, and leaves the cells.
        assert!(back.refresh_pivots().unwrap_err().to_string().contains("VALUE"));
        assert_eq!(cell_texts(&back, &def), shown);
        // The formula goes back to the file as it was; the pivot can still change.
        assert!(back.pivot_parts()[0].cache.contains(&format!(r#"formula="{}""#, esc(&odd.formula))));
        let mut other = back.pivots()[0].clone();
        other.values.truncate(1);
        back.save_pivot(other, false).unwrap();
        assert_eq!(back.pivots()[0].calculated, [odd]);

        // A formula over a field that is gone is not written for Excel.
        wb.pivots[0].calculated = vec![calc("이익", "매출 - 없음")];
        assert!(wb.pivot_parts().is_empty());
        assert!(wb.has_project_metadata());
        let path = crate::project::new_work_dir().unwrap().join("gone.xlsx");
        wb.save_xlsx(&path).unwrap();
        assert_eq!(cell_texts(&Workbook::open_xlsx(&path).unwrap(), &def), shown);
    }

    #[test]
    fn pivots_on_one_cache_share_their_calculated_fields() {
        let (mut wb, def) = calculated_book(vec![calc("이익", "매출 - '단위 비용'")], &[("이익", None)], None);
        let fields: Vec<String> = ["날짜", "매출", "단위 비용"].map(String::from).to_vec();
        let mut second = PivotDef { id: 0, col: 12, extent: (0, 0), calculated: vec![calc("두 배", "매출 * 2")], ..def.clone() };
        second.values[0].field = "두 배".into();
        let second = wb.save_pivot(second, false).unwrap();
        let all = shared_calculated(&[&def, &second], second.id, &fields).unwrap();
        assert_eq!(all.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["이익", "두 배"]);
        // The same name with another formula cannot be on the same cache.
        let clash = PivotDef { id: 99, calculated: vec![calc("이익", "매출")], ..second.clone() };
        assert!(shared_calculated(&[&def, &clash], 99, &fields).is_none());
        assert_eq!(shared_calculated(&[&def, &clash], def.id, &fields).unwrap().len(), 1);
    }

    #[test]
    fn pivot_filters_sort_and_top_are_written_and_read_back() {
        let mut wb = Workbook::new().unwrap();
        let rows = [["지역", "상품", "금액"], ["서울", "A", "100"], ["부산", "A", "50"], ["서울", "B", "30"], ["대구", "B", "70"]];
        let mut cells = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            for (j, v) in r.iter().enumerate() {
                cells.push((i as i32 + 1, j as i32 + 1, v.to_string()));
            }
        }
        wb.set_inputs(0, &cells).unwrap();
        let def = PivotDef {
            id: 0,
            source: PivotSource::Range { range: "Sheet1!A1:C5".into() },
            rows: vec!["지역".into()],
            columns: None,
            values: vec![PivotValue { field: "금액".into(), agg: Aggregate::Sum, measure: None, show_as: None }],
            calculated: Vec::new(),
            sheet: 0,
            row: 1,
            col: 6,
            extent: (0, 0),
            // A filter on a field off the axes (a page field) and one on the row field.
            filters: vec![
                PivotFilter { field: "상품".into(), values: vec!["A".into()] },
                PivotFilter { field: "지역".into(), values: vec!["서울".into(), "부산".into()] },
            ],
            date_groups: Vec::new(),
            periods: Vec::new(),
            sort: Some(PivotSort { value: 0, descending: true }),
            top: Some(2),
            subtotals: Vec::new(),
            collapsed: Vec::new(),
            excel_items: None,
            lookup: None,
        };
        wb.save_pivot(def, false).unwrap();
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("pivot-options.xlsx");
        wb.save_xlsx(&path).unwrap();
        let mut z = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut table = String::new();
        std::io::Read::read_to_string(&mut z.by_name("xl/pivotTables/pivotTable1.xml").unwrap(), &mut table).unwrap();
        roxmltree::Document::parse(&table).unwrap();
        // 지역 items sorted: 대구, 부산, 서울 — 대구 is filtered out.
        assert!(table.contains(r#"<item x="0" h="1"/><item x="1"/><item x="2"/>"#), "{table}");
        assert!(table.contains(r#"sortType="descending""#));
        assert!(table.contains(r#"<pageFields count="1"><pageField fld="1" hier="-1"/></pageFields>"#));
        assert!(table.contains(r#"rowPageCount="1""#));
        assert!(table.contains(r#"<top10 val="2" filterVal="2"/>"#));
        let back = Workbook::open_xlsx(&path).unwrap();
        let p = &back.pivots()[0];
        let mut filters = p.filters.clone();
        filters.sort_by(|a, b| a.field.cmp(&b.field));
        assert_eq!(filters.len(), 2);
        assert_eq!(filters.iter().find(|f| f.field == "상품").unwrap().values, vec!["A".to_string()]);
        assert_eq!(filters.iter().find(|f| f.field == "지역").unwrap().values, vec!["부산".to_string(), "서울".to_string()]);
        assert_eq!(p.sort, Some(PivotSort { value: 0, descending: true }));
        assert_eq!(p.top, Some(2));
    }

    #[test]
    fn serial_numbers_to_dates() {
        assert_eq!(serial_date(1.0), (1900, 1, 1));
        assert_eq!(serial_date(59.0), (1900, 2, 28));
        assert_eq!(serial_date(61.0), (1900, 3, 1));
        assert_eq!(serial_date(45292.0), (2024, 1, 1));
        assert_eq!(serial_date(45351.5), (2024, 2, 29));
    }

    #[test]
    fn pivot_date_groups_are_written_and_read_back() {
        for (group, by, years_field) in [
            (DateGroup::Year, "years", false),
            (DateGroup::Month, "months", false),
            (DateGroup::Quarter, "quarters", true),
            (DateGroup::YearMonth, "months", true),
        ] {
            let mut wb = Workbook::new().unwrap();
            // 2024-01-15, 2024-05-02, 2025-11-30 as serial numbers.
            let rows = [["날짜", "금액"], ["45306", "10"], ["45414", "20"], ["45991", "30"]];
            let mut cells = Vec::new();
            for (i, r) in rows.iter().enumerate() {
                for (j, v) in r.iter().enumerate() {
                    cells.push((i as i32 + 1, j as i32 + 1, v.to_string()));
                }
            }
            wb.set_inputs(0, &cells).unwrap();
            let def = PivotDef {
                id: 0,
                source: PivotSource::Range { range: "Sheet1!A1:B4".into() },
                rows: vec!["날짜".into()],
                columns: None,
                values: vec![PivotValue { field: "금액".into(), agg: Aggregate::Sum, measure: None, show_as: None }],
                calculated: Vec::new(),
                sheet: 0,
                row: 1,
                col: 5,
                extent: (0, 0),
                filters: Vec::new(),
                date_groups: vec![PivotDateGroup { field: "날짜".into(), group }],
                periods: Vec::new(),
                sort: None,
                top: None,
                subtotals: Vec::new(),
                collapsed: Vec::new(),
                excel_items: None,
                lookup: None,
            };
            wb.save_pivot(def, false).unwrap();
            let dir = crate::project::new_work_dir().unwrap();
            let path = dir.join("pivot-dates.xlsx");
            wb.save_xlsx(&path).unwrap();
            let mut z = zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
            let mut read = |n: &str| {
                let mut s = String::new();
                std::io::Read::read_to_string(&mut z.by_name(n).unwrap(), &mut s).unwrap();
                s
            };
            let cache = read("xl/pivotCache/pivotCacheDefinition1.xml");
            let table = read("xl/pivotTables/pivotTable1.xml");
            roxmltree::Document::parse(&cache).unwrap();
            roxmltree::Document::parse(&table).unwrap();
            assert!(cache.contains(&format!(r#"<rangePr groupBy="{by}" startDate="2024-01-15T00:00:00" endDate="2025-12-01T00:00:00"/>"#)), "{cache}");
            assert!(cache.contains(r#"<d v="2024-05-02T00:00:00"/>"#));
            if years_field {
                assert!(cache.contains(r#"<cacheFields count="3">"#));
                assert!(cache.contains(r#"<fieldGroup par="2" base="0">"#));
                assert!(cache.contains(r#"<s v="2024"/><s v="2025"/>"#));
                assert!(table.contains(r#"<rowFields count="2"><field x="2"/><field x="0"/></rowFields>"#), "{table}");
            } else {
                assert!(table.contains(r#"<rowFields count="1"><field x="0"/></rowFields>"#));
            }
            let back = Workbook::open_xlsx(&path).unwrap();
            let p = &back.pivots()[0];
            assert_eq!(p.rows, vec!["날짜".to_string()]);
            assert_eq!(p.date_groups, vec![PivotDateGroup { field: "날짜".into(), group }]);
        }
    }
}

/// Writes /tmp/cellx-features.xlsx with every kind of object, to open in other programs.
#[test]
#[ignore]
fn write_feature_sample() {
    use crate::extras::{ChartKind, PivotDef};
    use crate::shapes::ShapeKind;
    use crate::sparklines::SparkKind;
    use crate::workbook::CellRange;
    let mut wb = Workbook::new().unwrap();
    let rows = [["지역", "상품", "금액", "1월", "2월", "3월"], ["서울", "A", "100", "1", "3", "2"], ["부산", "A", "50", "4", "2", "5"], ["서울", "B", "30", "2", "2", "1"]];
    let mut cells = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        for (j, v) in r.iter().enumerate() {
            cells.push((i as i32 + 1, j as i32 + 1, v.to_string()));
        }
    }
    wb.set_inputs(0, &cells).unwrap();
    wb.create_table(0, CellRange { r0: 1, c0: 1, r1: 4, c1: 6 }, true, "TableStyleMedium2").unwrap();
    wb.add_sparklines(0, SparkKind::Line, "D2:F4", CellRange { r0: 2, c0: 7, r1: 4, c1: 7 }).unwrap();
    let mut t = wb.add_shape(0, 8, 2, ShapeKind::TextBox).unwrap();
    t.text = "텍스트 상자".into();
    wb.update_shape(t).unwrap();
    wb.add_shape(0, 8, 6, ShapeKind::Ellipse).unwrap();
    wb.add_shape(0, 14, 2, ShapeKind::Arrow).unwrap();
    wb.add_slicer("표1", "지역", 0).unwrap();
    let c = wb.add_chart(0, ChartKind::Column, CellRange { r0: 1, c0: 3, r1: 4, c1: 3 }).unwrap();
    let mut c2 = c.clone();
    c2.trendline = true;
    wb.update_chart(c2).unwrap();
    wb.save_pivot(
        PivotDef {
            id: 0,
            source: PivotSource::Range { range: "Sheet1!A1:C4".into() },
            rows: vec!["지역".into()],
            columns: None,
            values: vec![PivotValue { field: "금액".into(), agg: Aggregate::Sum, measure: None, show_as: None }],
            calculated: Vec::new(),
            sheet: 0,
            row: 20,
            col: 1,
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
        },
        true,
    )
    .unwrap();
    wb.set_inputs(0, &[(30, 1, "0.1".into()), (31, 1, "100".into()), (32, 1, "=A31*A30".into()), (30, 3, "=A32".into()), (31, 2, "0.2".into()), (32, 2, "0.3".into())]).unwrap();
    wb.add_data_table(0, CellRange { r0: 30, c0: 2, r1: 32, c1: 3 }, None, Some("A30")).unwrap();
    wb.set_scenario(crate::whatif::Scenario { sheet: 0, name: "높음".into(), comment: String::new(), cells: vec![(31, 1, "200".into())] }).unwrap();
    wb.add_custom_view("기본", 0).unwrap();
    wb.protect_book(None).unwrap();
    wb.save_xlsx(std::path::Path::new("/tmp/cellx-features.xlsx")).unwrap();
}
