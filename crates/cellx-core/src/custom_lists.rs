//! 사용자 지정 목록: the built-in lists and the user's own, which the fill handle,
//! 정렬 and pivot tables follow. The user's lists are an app setting: the screen
//! keeps them and hands them over when it starts and after every change.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::RwLock;

use serde::{Deserialize, Serialize};

use crate::datatools::{number_of, SortKey};
use crate::error::Result;
use crate::value::Scalar;
use crate::workbook::{CellRange, Workbook};

const MAX_LISTS: usize = 200;
const MAX_ENTRIES: usize = 2000;
/// Characters of one entry, as in Excel.
const MAX_ENTRY: usize = 255;

const BUILT_IN: &[&str] = &[
    "Sun,Mon,Tue,Wed,Thu,Fri,Sat",
    "Sunday,Monday,Tuesday,Wednesday,Thursday,Friday,Saturday",
    "Jan,Feb,Mar,Apr,May,Jun,Jul,Aug,Sep,Oct,Nov,Dec",
    "January,February,March,April,May,June,July,August,September,October,November,December",
    "일,월,화,수,목,금,토",
    "일요일,월요일,화요일,수요일,목요일,금요일,토요일",
    "1월,2월,3월,4월,5월,6월,7월,8월,9월,10월,11월,12월",
    "1분기,2분기,3분기,4분기",
    "갑,을,병,정,무,기,경,신,임,계",
    "자,축,인,묘,진,사,오,미,신,유,술,해",
    "甲,乙,丙,丁,戊,己,庚,辛,壬,癸",
    "子,丑,寅,卯,辰,巳,午,未,申,酉,戌,亥",
];

static USER: RwLock<Vec<Vec<String>>> = RwLock::new(Vec::new());

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct CustomLists {
    pub built_in: Vec<Vec<String>>,
    pub user: Vec<Vec<String>>,
}

fn built_in() -> Vec<Vec<String>> {
    BUILT_IN.iter().map(|l| l.split(',').map(String::from).collect()).collect()
}

/// Entries of one list: trimmed, each once, no blanks, numbers or formulas.
fn entries(list: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    list.into_iter()
        .map(|e| e.trim().chars().take(MAX_ENTRY).collect::<String>())
        .filter(|e| !e.is_empty() && !e.starts_with('=') && number_of(e).is_none() && seen.insert(e.to_lowercase()))
        .take(MAX_ENTRIES)
        .collect()
}

/// Replaces the user's lists; lists with fewer than two entries are left out.
/// Returns what is now in use.
pub fn set_user(lists: Vec<Vec<String>>) -> CustomLists {
    let user: Vec<Vec<String>> = lists.into_iter().map(entries).filter(|l| l.len() > 1).take(MAX_LISTS).collect();
    *USER.write().unwrap_or_else(|e| e.into_inner()) = user.clone();
    CustomLists { built_in: built_in(), user }
}

fn user() -> Vec<Vec<String>> {
    USER.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// What a project file keeps (`lists.json`), so that another computer and the
/// command line order things the same way.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct SavedLists {
    /// The user-made lists the workbook uses.
    #[serde(default)]
    pub lists: Vec<Vec<String>>,
    /// Those that ordered each pivot table.
    #[serde(default)]
    pub pivots: BTreeMap<u32, Vec<Vec<String>>>,
    /// The sorts of the sheets' filters: the xlsx cannot hold a long list.
    #[serde(default)]
    pub sorts: Vec<(u32, Vec<SortKey>)>,
}

impl SavedLists {
    pub fn is_empty(&self) -> bool {
        self.lists.is_empty()
    }
}

/// An SQL expression giving each value of the text column `column` its place
/// in the list, `NULL` outside it. A tree of small `CASE`s, so that a long
/// list still costs a row only a few comparisons.
pub(crate) fn place_sql(list: &[String], column: &str) -> Option<String> {
    let mut at: BTreeMap<String, usize> = BTreeMap::new();
    for (i, e) in list.iter().take(MAX_ENTRIES).enumerate() {
        let key = e.trim().to_lowercase();
        if !key.is_empty() && !key.contains('\0') {
            at.entry(key).or_insert(i);
        }
    }
    let entries: Vec<(String, usize)> = at.into_iter().map(|(k, i)| (format!("'{}'", k.replace('\'', "''")), i)).collect();
    fn tree(value: &str, entries: &[(String, usize)]) -> String {
        if entries.len() <= 8 {
            let whens: String = entries.iter().map(|(k, i)| format!(" WHEN {k} THEN {i}")).collect();
            return format!("CASE {value}{whens} END");
        }
        let (low, high) = entries.split_at(entries.len() / 2);
        format!("CASE WHEN {value} < {} THEN {} ELSE {} END", high[0].0, tree(value, low), tree(value, high))
    }
    (!entries.is_empty()).then(|| tree(&format!("lower(trim({column}))"), &entries))
}

/// Where values stand in one list, ignoring case.
pub(crate) struct ListOrder(HashMap<String, usize>, Vec<String>);

impl ListOrder {
    pub(crate) fn new(list: &[String]) -> ListOrder {
        let mut at = HashMap::new();
        for (i, e) in list.iter().enumerate() {
            at.entry(e.trim().to_lowercase()).or_insert(i);
        }
        ListOrder(at, list.to_vec())
    }

    pub(crate) fn list(&self) -> &[String] {
        &self.1
    }

    pub(crate) fn place(&self, value: &Scalar) -> Option<usize> {
        match value {
            Scalar::Text(t) => self.0.get(&t.trim().to_lowercase()).copied(),
            _ => None,
        }
    }

    /// The list that holds every text of a pivot field (two or more different
    /// ones, so that a lone "정" among names does not move).
    pub(crate) fn of_field<'a>(lists: &[Vec<String>], values: impl Iterator<Item = &'a Scalar>) -> Option<ListOrder> {
        let texts: HashSet<String> = values
            .filter_map(|v| match v {
                Scalar::Text(t) => Some(t.trim().to_lowercase()),
                _ => None,
            })
            .collect();
        if texts.len() < 2 {
            return None;
        }
        lists.iter().map(|l| ListOrder::new(l)).find(|o| texts.iter().all(|t| o.0.contains_key(t)))
    }
}

impl Workbook {
    /// Every list for this workbook, the first that fits being used: the
    /// built-in ones, the file's, then the app's.
    pub(crate) fn lists(&self) -> Vec<Vec<String>> {
        let mut lists = built_in();
        lists.extend(self.file_lists.iter().cloned());
        lists.extend(user());
        lists
    }

    /// The lists the opened file brought.
    pub fn file_lists(&self) -> &[Vec<String>] {
        &self.file_lists
    }

    pub(crate) fn note_pivot_lists<'a>(&mut self, pivot: u32, used: impl Iterator<Item = &'a [String]>) {
        let built_in = built_in();
        let mut lists: Vec<Vec<String>> = Vec::new();
        for list in used {
            if !built_in.iter().any(|l| l == list) && !lists.iter().any(|l| l == list) {
                lists.push(list.to_vec());
            }
        }
        if lists.is_empty() {
            self.pivot_lists.remove(&pivot);
        } else {
            self.pivot_lists.insert(pivot, lists);
        }
    }

    /// The user-made lists the workbook's sorts and pivot tables use now.
    pub fn saved_lists(&self) -> SavedLists {
        let built_in = built_in();
        let own = |list: &Vec<String>| !built_in.contains(list);
        let mut out = SavedLists::default();
        for pivot in self.pivots() {
            if let Some(lists) = self.pivot_lists.get(&pivot.id) {
                out.pivots.insert(pivot.id, lists.clone());
            }
        }
        for f in &self.filters {
            let Some(sort) = &f.sort else { continue };
            if sort.keys.iter().any(|k| k.list.as_ref().is_some_and(own)) {
                out.sorts.push((f.sheet, sort.keys.clone()));
            }
        }
        let sorted = out.sorts.iter().flat_map(|(_, keys)| keys).filter_map(|k| k.list.as_ref()).filter(|l| own(l));
        for list in out.pivots.values().flatten().chain(sorted) {
            if !out.lists.contains(list) {
                out.lists.push(list.clone());
            }
        }
        out
    }

    /// After a project is opened: its lists and the sorts that use them.
    pub(crate) fn set_saved_lists(&mut self, saved: SavedLists) {
        self.file_lists = saved.lists.into_iter().take(MAX_LISTS).map(entries).filter(|l| l.len() > 1).collect();
        self.pivot_lists = saved.pivots;
        for (sheet, keys) in saved.sorts {
            if let Some(f) = self.filters.iter_mut().find(|f| f.sheet == sheet) {
                // What the xlsx kept of the same sort stays as it was read.
                if f.sort.as_ref().is_none_or(|s| s.keys != keys) {
                    f.sort = Some(crate::sort_state::SortState::of(&keys));
                }
            }
        }
    }

    /// 목록 가져오기: the texts of a range, row by row, as one list.
    pub fn custom_list_from_range(&self, sheet: u32, range: CellRange) -> Result<Vec<String>> {
        let r = range.normalized();
        let (last_row, last_col) = self.dimensions(sheet)?;
        let mut texts = Vec::new();
        'rows: for row in r.r0..=r.r1.min(last_row) {
            for col in r.c0..=r.c1.min(last_col) {
                if let Scalar::Text(t) = self.value(sheet, row, col)? {
                    texts.push(t);
                    if texts.len() >= MAX_ENTRIES {
                        break 'rows;
                    }
                }
            }
        }
        Ok(entries(texts))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datatools::SortKey;

    fn book(cells: &[(i32, i32, &str)]) -> Workbook {
        let mut wb = Workbook::new().unwrap();
        let cells: Vec<_> = cells.iter().map(|(r, c, v)| (*r, *c, v.to_string())).collect();
        wb.set_inputs(0, &cells).unwrap();
        wb
    }

    fn rg(r0: i32, c0: i32, r1: i32, c1: i32) -> CellRange {
        CellRange { r0, c0, r1, c1 }
    }

    fn column(wb: &Workbook, col: i32, rows: std::ops::RangeInclusive<i32>) -> Vec<String> {
        rows.map(|r| wb.input(0, r, col).unwrap()).collect()
    }

    /// Fills down column 1 from the given entries and returns the next `n`.
    fn down(start: &[&str], n: i32) -> Vec<String> {
        let cells: Vec<_> = start.iter().enumerate().map(|(i, v)| (i as i32 + 1, 1, *v)).collect();
        let mut wb = book(&cells);
        let len = start.len() as i32;
        wb.auto_fill(0, rg(1, 1, len, 1), rg(1, 1, len + n, 1)).unwrap();
        column(&wb, 1, len + 1..=len + n)
    }

    #[test]
    fn one_entry_continues_its_list_and_wraps() {
        assert_eq!(down(&["금요일"], 3), ["토요일", "일요일", "월요일"]);
        assert_eq!(down(&["4분기"], 2), ["1분기", "2분기"]);
        assert_eq!(down(&["11월"], 3), ["12월", "1월", "2월"]);
        assert_eq!(down(&["계"], 1), ["갑"]);
        assert_eq!(down(&["亥"], 1), ["子"]);
        assert_eq!(down(&["Sat"], 2), ["Sun", "Mon"]);
        assert_eq!(down(&["DECEMBER"], 1), ["JANUARY"]);
        assert_eq!(down(&["mon"], 1), ["tue"]);
        // Text in no list is copied.
        assert_eq!(down(&["사과"], 2), ["사과", "사과"]);
    }

    #[test]
    fn two_entries_set_the_step() {
        assert_eq!(down(&["월", "수"], 3), ["금", "일", "화"]);
        assert_eq!(down(&["Nov", "Jan"], 2), ["Mar", "May"]);
        assert_eq!(down(&["수", "월"], 2), ["토", "목"]);
        // Uneven steps repeat the entries.
        assert_eq!(down(&["1월", "2월", "5월"], 3), ["1월", "2월", "5월"]);
    }

    #[test]
    fn filling_up_and_across_and_copying() {
        let mut wb = book(&[(4, 1, "월요일"), (1, 3, "Jan")]);
        wb.auto_fill(0, rg(4, 1, 4, 1), rg(1, 1, 4, 1)).unwrap();
        assert_eq!(column(&wb, 1, 1..=3), ["금요일", "토요일", "일요일"]);
        wb.auto_fill(0, rg(1, 3, 1, 3), rg(1, 3, 1, 5)).unwrap();
        assert_eq!((wb.input(0, 1, 4).unwrap(), wb.input(0, 1, 5).unwrap()), ("Feb".into(), "Mar".into()));
        wb.undo().unwrap();
        assert_eq!(wb.input(0, 1, 4).unwrap(), "");
        // Ctrl+D copies.
        wb.copy_fill(0, rg(4, 1, 4, 1), rg(4, 1, 6, 1)).unwrap();
        assert_eq!(column(&wb, 1, 5..=6), ["월요일", "월요일"]);
    }

    #[test]
    fn user_lists_fill_sort_and_come_from_ranges() {
        let wb = book(&[(1, 1, " 사원 "), (2, 1, "대리"), (3, 1, "3"), (4, 1, "과장"), (5, 1, "대리"), (6, 1, "부장")]);
        let ranks = wb.custom_list_from_range(0, rg(1, 1, 1_048_576, 1)).unwrap();
        assert_eq!(ranks, ["사원", "대리", "과장", "부장"]);
        let saved = set_user(vec![ranks.clone(), vec!["혼자".into()], vec!["=A1".into(), "2".into()]]);
        assert_eq!(saved.user, [ranks.clone()]);
        assert_eq!(down(&["과장"], 3), ["부장", "사원", "대리"]);

        let cells = [(1, 1, "부장"), (2, 1, "인턴"), (3, 1, "사원"), (5, 1, "과장"), (6, 1, "계약")];
        let sorted = |descending| {
            let mut wb = book(&cells);
            let key = SortKey { col: 1, descending, color: None, list: Some(ranks.clone()) };
            wb.sort_range(0, rg(1, 1, 6, 1), &[key], false).unwrap();
            column(&wb, 1, 1..=6)
        };
        assert_eq!(sorted(false), ["사원", "과장", "부장", "계약", "인턴", ""]);
        assert_eq!(sorted(true), ["부장", "과장", "사원", "인턴", "계약", ""]);
        set_user(Vec::new());
    }

    #[test]
    fn a_pivot_field_takes_the_list_order_only_when_all_of_it_is_listed() {
        let texts = |t: &[&str]| t.iter().map(|t| Scalar::Text(t.to_string())).collect::<Vec<_>>();
        let lists = built_in();
        let days = texts(&["월요일", "일요일"]);
        let order = ListOrder::of_field(&lists, days.iter()).unwrap();
        assert!(order.place(&days[1]) < order.place(&days[0]));
        assert!(ListOrder::of_field(&lists, texts(&["정", "김"]).iter()).is_none());
        assert!(ListOrder::of_field(&lists, texts(&["정"]).iter()).is_none());
    }
}

#[cfg(test)]
mod saved_tests {
    use super::*;
    use crate::data::{DataStore, Sort};

    #[test]
    fn data_sheets_sort_by_a_list() {
        let dir = crate::project::new_work_dir().unwrap();
        let csv = dir.join("t.csv");
        std::fs::write(&csv, "rank\n과장\n인턴\n사원\nDept'o\n\n부장\n계약\n").unwrap();
        let mut store = DataStore::open(&dir.join("t.duckdb")).unwrap();
        store.import_file(&csv, "t").unwrap();
        // Longer than one CASE, with a quote in it.
        let mut list: Vec<String> = ["사원", "과장", "부장", "dept'o"].map(String::from).to_vec();
        list.extend((0..40).map(|i| format!("x{i}")));
        let mut sorted = |descending| {
            let sort = Sort { column: "rank".into(), descending, list: Some(list.clone()) };
            let page = store.page("t", 0, 20, Some(&sort), &[]).unwrap();
            page.rows.iter().map(|r| r[0].display()).collect::<Vec<_>>()
        };
        assert_eq!(sorted(false), ["사원", "과장", "부장", "Dept'o", "계약", "인턴", ""]);
        assert_eq!(sorted(true), ["Dept'o", "부장", "과장", "사원", "인턴", "계약", ""]);
    }

    #[test]
    fn a_files_list_goes_before_the_apps_own() {
        let mut wb = Workbook::new().unwrap();
        let list = ["하", "중", "상"].map(String::from).to_vec();
        wb.set_saved_lists(SavedLists { lists: vec![list.clone()], ..SavedLists::default() });
        assert_eq!(wb.lists()[BUILT_IN.len()], list);
        // Only what is used is saved again.
        assert!(wb.saved_lists().is_empty());
        wb.note_pivot_lists(1, std::iter::once(list.as_slice()));
        assert_eq!(wb.pivot_lists.get(&1), Some(&vec![list]));
    }
}
