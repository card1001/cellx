//! The sort an AutoFilter remembers: what 다시 적용 sorts by again, and the
//! `<sortState>` of an xlsx.
//!
//! A sort read from a file is written back as it was (with what CellX does not
//! model, such as icon sorts or case-sensitive sorting) until CellX sorts the
//! range again. A sort by colour names a `dxf`, whose number changes on save,
//! so those are written from the model.

use serde::{Deserialize, Serialize};

use crate::color_filter::{ColorDxfs, ColorKey};
use crate::datatools::{AutoFilter, SortKey};
use crate::ooxml::esc;
use crate::refs::column_name;
use crate::workbook::CellRange;

/// Excel takes at most 255 characters as the order of a sort by a list.
const MAX_CUSTOM_LIST: usize = 255;
/// Sort levels Excel allows.
const MAX_CONDITIONS: usize = 64;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct SortState {
    /// Empty when the file's sort is one CellX cannot repeat.
    pub keys: Vec<SortKey>,
    /// The file's own `<sortState>`, while it stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
}

impl SortState {
    pub(crate) fn of(keys: &[SortKey]) -> SortState {
        SortState { keys: keys.to_vec(), raw: None }
    }

    /// After rows or columns were inserted or deleted: `column` gives where a
    /// column went. `None` when nothing is left to keep.
    pub(crate) fn shifted(mut self, column: impl Fn(i32) -> Option<i32>) -> Option<SortState> {
        self.raw = None;
        self.keys.retain_mut(|k| column(k.col).map(|c| k.col = c).is_some());
        (!self.keys.is_empty()).then_some(self)
    }
}

/// `<sortState>` of the filter, or nothing.
pub(crate) fn xml(f: &AutoFilter, dxfs: &ColorDxfs) -> String {
    let Some(state) = &f.sort else { return String::new() };
    if let Some(raw) = &state.raw {
        return raw.clone();
    }
    let r = f.range;
    if r.r1 <= r.r0 {
        return String::new();
    }
    let mut conditions = String::new();
    for k in state.keys.iter().filter(|k| k.col >= r.c0 && k.col <= r.c1).take(MAX_CONDITIONS) {
        let col = column_name(k.col);
        let mut extra = String::new();
        if let Some(color) = &k.color {
            // A colour the file cannot name: leave the whole sort out rather
            // than write one that sorts by the value.
            let Some(id) = dxfs.dxf_id(color) else { return String::new() };
            extra = format!(r#" sortBy="{}" dxfId="{id}""#, if color.font { "fontColor" } else { "cellColor" });
        } else if let Some(list) = &k.list {
            let joined = list.join(",");
            if list.iter().any(|e| e.contains(',')) || joined.chars().count() > MAX_CUSTOM_LIST {
                return String::new();
            }
            extra = format!(r#" customList="{}""#, esc(&joined));
        }
        let descending = if k.descending { r#" descending="1""# } else { "" };
        conditions.push_str(&format!(r#"<sortCondition{descending} ref="{col}{}:{col}{}"{extra}/>"#, r.r0 + 1, r.r1));
    }
    if conditions.is_empty() {
        return String::new();
    }
    format!(
        r#"<sortState ref="{}{}:{}{}">{conditions}</sortState>"#,
        column_name(r.c0),
        r.r0 + 1,
        column_name(r.c1),
        r.r1
    )
}

/// The element with its own attributes only: prefixes declared elsewhere in
/// the file would not be declared where it is written again.
fn copy(node: roxmltree::Node) -> String {
    let name = node.tag_name().name();
    let attrs: String = node
        .attributes()
        .filter(|a| a.namespace().is_none())
        .map(|a| format!(r#" {}="{}""#, a.name(), esc(a.value())))
        .collect();
    let children: String = node.children().filter(|n| n.has_tag_name("sortCondition")).map(copy).collect();
    if children.is_empty() {
        format!("<{name}{attrs}/>")
    } else {
        format!("<{name}{attrs}>{children}</{name}>")
    }
}

/// Reads the sort of an `<autoFilter>` over `range`: inside it (a sheet's
/// filter) or next to it (a table's). A colour is left as its `dxf`.
pub(crate) fn parse(auto_filter: roxmltree::Node, range: CellRange) -> Option<SortState> {
    let is_state = |n: &roxmltree::Node| n.has_tag_name("sortState");
    let within = |n: &roxmltree::Node| {
        n.attribute("ref")
            .and_then(crate::extras::parse_range)
            .is_some_and(|(_, r0, c0, r1, c1)| r0 >= range.r0 && r1 <= range.r1 && c0 >= range.c0 && c1 <= range.c1)
    };
    let node = auto_filter
        .children()
        .find(is_state)
        .or_else(|| auto_filter.parent()?.children().find(|n| is_state(n) && within(n)))?;

    let yes = |n: roxmltree::Node, k: &str| matches!(n.attribute(k), Some("1" | "true"));
    let conditions: Vec<_> = node.children().filter(|n| n.has_tag_name("sortCondition")).collect();
    let mut dxf = false;
    let keys: Option<Vec<SortKey>> = conditions
        .iter()
        .map(|&c| {
            let (_, _, c0, _, c1) = crate::extras::parse_range(c.attribute("ref")?)?;
            if c0 != c1 {
                return None;
            }
            let id = c.attribute("dxfId").and_then(|v| v.parse().ok());
            let color = match c.attribute("sortBy").unwrap_or("value") {
                "value" => None,
                by @ ("cellColor" | "fontColor") => Some(ColorKey { font: by == "fontColor", color: None, dxf: Some(id?) }),
                _ => return None,
            };
            let list = c
                .attribute("customList")
                .map(|l| l.split(',').map(str::to_string).collect::<Vec<_>>());
            Some(SortKey { col: c0, descending: yes(c, "descending"), color, list })
        })
        .collect();
    for c in &conditions {
        dxf |= c.attribute("dxfId").is_some();
    }
    let unmodelled = yes(node, "columnSort") || yes(node, "caseSensitive") || node.attribute("sortMethod").is_some_and(|m| m != "none");
    let keys = keys.filter(|_| !unmodelled).unwrap_or_default();
    let raw = (!dxf).then(|| copy(node));
    (!keys.is_empty() || raw.is_some()).then_some(SortState { keys, raw })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::{open_project, save_project};
    use crate::workbook::Workbook;

    fn book(values: &[&str]) -> Workbook {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "직급").unwrap();
        for (i, v) in values.iter().enumerate() {
            wb.set_input(0, i as i32 + 2, 1, v).unwrap();
        }
        wb
    }

    fn rg(r0: i32, c0: i32, r1: i32, c1: i32) -> CellRange {
        CellRange { r0, c0, r1, c1 }
    }

    fn column(wb: &Workbook, rows: std::ops::RangeInclusive<i32>) -> Vec<String> {
        rows.map(|r| wb.input(0, r, 1).unwrap()).collect()
    }

    fn ranks() -> Vec<String> {
        ["사원", "대리", "과장"].map(String::from).to_vec()
    }

    fn by_rank() -> SortKey {
        SortKey { col: 1, descending: false, color: None, list: Some(ranks()) }
    }

    fn parsed(xml: &str) -> Option<SortState> {
        let doc = roxmltree::Document::parse(xml).unwrap();
        let af = doc.root_element().children().find(|n| n.has_tag_name("autoFilter")).unwrap();
        crate::ooxml::parse_auto_filter(af, 0).unwrap().sort
    }

    #[test]
    fn reapply_sorts_again_with_the_chosen_list_and_undoes_at_once() {
        let mut wb = book(&["과장", "사원", "대리"]);
        wb.toggle_auto_filter(0, rg(1, 1, 4, 1)).unwrap();
        wb.sort_range(0, rg(1, 1, 4, 1), &[by_rank()], true).unwrap();
        assert_eq!(column(&wb, 2..=4), ["사원", "대리", "과장"]);
        wb.set_input(0, 5, 1, "사원").unwrap();
        wb.apply_filter(0).unwrap();
        assert_eq!(column(&wb, 2..=5), ["사원", "사원", "대리", "과장"]);
        wb.undo().unwrap();
        assert_eq!(column(&wb, 2..=5), ["사원", "대리", "과장", "사원"]);
    }

    #[test]
    fn the_sort_and_its_list_survive_xlsx() {
        let mut wb = book(&["과장", "사원", "대리"]);
        wb.toggle_auto_filter(0, rg(1, 1, 4, 1)).unwrap();
        wb.sort_range(0, rg(1, 1, 4, 1), &[by_rank()], true).unwrap();
        let bytes = wb.xlsx_bytes().unwrap();
        let again = crate::ooxml::read_sheet_rules(&crate::ooxml::read_sheets(&bytes)).into_iter().find_map(|r| r.1).unwrap();
        assert_eq!(again.sort.unwrap().keys, [by_rank()]);
    }

    #[test]
    fn a_project_keeps_the_lists_it_uses() {
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("a.cellx");
        // Too long for the xlsx: only lists.json holds this one.
        let long: Vec<String> = (0..80).map(|i| format!("단계{i}번")).collect();
        let key = SortKey { col: 1, descending: true, color: None, list: Some(long.clone()) };
        let mut wb = book(&["단계1번", "단계70번", "단계3번"]);
        wb.toggle_auto_filter(0, rg(1, 1, 4, 1)).unwrap();
        wb.sort_range(0, rg(1, 1, 4, 1), std::slice::from_ref(&key), true).unwrap();
        save_project(&mut wb, &path).unwrap();
        let opened = open_project(&path).unwrap();
        assert_eq!(opened.file_lists(), [long]);
        assert_eq!(opened.auto_filter(0).unwrap().sort.unwrap().keys, [key]);
        assert_eq!(crate::project::format_version_for(&opened), 4);
    }

    #[test]
    fn a_files_sort_is_kept_as_it_was() {
        let xml = r#"<w xmlns:x="urn:x"><autoFilter ref="A1:B4"><sortState ref="A2:B4" caseSensitive="1" x:extra="1"><sortCondition descending="1" ref="B2:B4" sortBy="icon" iconSet="3Arrows" iconId="1"/></sortState></autoFilter></w>"#;
        let state = parsed(xml).unwrap();
        assert!(state.keys.is_empty());
        assert_eq!(
            state.raw.unwrap(),
            r#"<sortState ref="A2:B4" caseSensitive="1"><sortCondition descending="1" ref="B2:B4" sortBy="icon" iconSet="3Arrows" iconId="1"/></sortState>"#
        );
        // A table's sort stands next to its filter; colours are named anew on save.
        let xml = r#"<table><autoFilter ref="A1:B4"/><sortState ref="A2:B4"><sortCondition ref="A2:A4" sortBy="cellColor" dxfId="3"/></sortState></table>"#;
        let state = parsed(xml).unwrap();
        assert_eq!(state.raw, None);
        assert_eq!(state.keys[0].color.as_ref().unwrap().dxf, Some(3));
    }

    #[test]
    fn a_colour_sort_round_trips() {
        let mut wb = book(&["가", "나", "다"]);
        wb.set_style(0, rg(3, 1, 3, 1), "fill.color", "#FF0000").unwrap();
        wb.toggle_auto_filter(0, rg(1, 1, 4, 1)).unwrap();
        let key = SortKey { col: 1, descending: false, color: Some(ColorKey::fill(Some("#FF0000"))), list: None };
        wb.sort_range(0, rg(1, 1, 4, 1), std::slice::from_ref(&key), true).unwrap();
        let dir = crate::project::new_work_dir().unwrap();
        let path = dir.join("a.cellx");
        save_project(&mut wb, &path).unwrap();
        let opened = open_project(&path).unwrap();
        assert_eq!(opened.auto_filter(0).unwrap().sort.unwrap().keys, [key]);
    }
}
