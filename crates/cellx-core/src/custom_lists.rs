//! 사용자 지정 목록: the built-in lists and the user's own, which the fill handle,
//! 정렬 and pivot tables follow. The user's lists are an app setting: the screen
//! keeps them and hands them over when it starts and after every change.

use std::collections::{HashMap, HashSet};
use std::sync::RwLock;

use serde::Serialize;

use crate::datatools::number_of;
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

/// Every list, built-in ones first: the first that fits is used.
pub(crate) fn all() -> Vec<Vec<String>> {
    let mut lists = built_in();
    lists.extend(USER.read().unwrap_or_else(|e| e.into_inner()).iter().cloned());
    lists
}

/// Where values stand in one list, ignoring case.
pub(crate) struct ListOrder(HashMap<String, usize>);

impl ListOrder {
    pub(crate) fn new(list: &[String]) -> ListOrder {
        let mut at = HashMap::new();
        for (i, e) in list.iter().enumerate() {
            at.entry(e.trim().to_lowercase()).or_insert(i);
        }
        ListOrder(at)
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
