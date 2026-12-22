//! 모두 찾기: every matching cell of a sheet or of the workbook, a page at a time.

use serde::Serialize;

use ironcalc_base::types::SheetState;

use crate::error::Result;
use crate::workbook::Workbook;

/// Longest text a list entry carries.
const SHOWN_CHARS: usize = 200;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct FindMatch {
    pub sheet: u32,
    pub row: i32,
    pub col: i32,
    /// The text the cell shows.
    pub value: String,
    pub formula: Option<String>,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct FindAllPage {
    /// Matches in all, not only those of this page.
    pub total: usize,
    pub items: Vec<FindMatch>,
}

fn cut(text: String) -> String {
    match text.char_indices().nth(SHOWN_CHARS) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

impl Workbook {
    /// The cells whose shown text or entry holds `query` (or is it, with
    /// `whole_cell`), as 다음 찾기 finds them: by sheet, row and column. `None`
    /// searches every sheet that is not hidden. Returns `limit` entries from
    /// `offset` with the total count.
    pub fn find_all(&self, sheet: Option<u32>, query: &str, match_case: bool, whole_cell: bool, offset: usize, limit: usize) -> Result<FindAllPage> {
        let mut page = FindAllPage::default();
        if query.is_empty() {
            return Ok(page);
        }
        let needle = if match_case { query.to_string() } else { query.to_lowercase() };
        let hit = |text: &str| {
            let lower;
            let text = if match_case {
                text
            } else {
                lower = text.to_lowercase();
                &lower
            };
            if whole_cell { text == needle } else { text.contains(&needle) }
        };
        let worksheets = &self.model().workbook.worksheets;
        let sheets: Vec<u32> = match sheet {
            Some(s) => vec![s],
            None => (0..worksheets.len() as u32).filter(|s| worksheets[*s as usize].state == SheetState::Visible).collect(),
        };
        for s in sheets {
            let ws = self.model().workbook.worksheet(s)?;
            let mut found: Vec<(i32, i32)> = ws
                .sheet_data
                .cells()
                .map(|(r, c, _)| (r, c))
                .filter(|(r, c)| {
                    hit(&self.model().get_formatted_cell_value(s, *r, *c).unwrap_or_default()) || hit(&self.input(s, *r, *c).unwrap_or_default())
                })
                .collect();
            let skip = offset.saturating_sub(page.total);
            page.total += found.len();
            let room = limit - page.items.len();
            if room == 0 || skip >= found.len() {
                continue;
            }
            found.sort_unstable();
            for (row, col) in found.into_iter().skip(skip).take(room) {
                let input = self.input(s, row, col)?;
                page.items.push(FindMatch {
                    sheet: s,
                    row,
                    col,
                    value: cut(self.model().get_formatted_cell_value(s, row, col).unwrap_or_default()),
                    formula: input.starts_with('=').then(|| cut(input)),
                });
            }
        }
        Ok(page)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(p: &FindAllPage) -> Vec<(u32, i32, i32)> {
        p.items.iter().map(|m| (m.sheet, m.row, m.col)).collect()
    }

    #[test]
    fn lists_matches_of_a_sheet_and_the_workbook() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 3, 1, "Seoul card").unwrap();
        wb.set_input(0, 1, 2, "SEOUL").unwrap();
        wb.set_input(0, 2, 1, "=B1&\"!\"").unwrap();
        wb.set_input(0, 4, 1, "Busan").unwrap();
        wb.add_sheet().unwrap();
        wb.set_input(1, 1, 1, "seoul").unwrap();

        let all = wb.find_all(None, "seoul", false, false, 0, 10).unwrap();
        assert_eq!((all.total, at(&all)), (4, vec![(0, 1, 2), (0, 2, 1), (0, 3, 1), (1, 1, 1)]));
        assert_eq!((all.items[1].value.as_str(), all.items[1].formula.as_deref()), ("SEOUL!", Some("=B1&\"!\"")));
        assert_eq!(all.items[0].formula, None);

        assert_eq!(wb.find_all(Some(0), "seoul", false, false, 0, 10).unwrap().total, 3);
        assert_eq!(at(&wb.find_all(None, "seoul", false, true, 0, 10).unwrap()), [(0, 1, 2), (1, 1, 1)]);
        assert_eq!(at(&wb.find_all(None, "seoul", true, false, 0, 10).unwrap()), [(1, 1, 1)]);
        // A formula's own text is searched too.
        assert_eq!(at(&wb.find_all(None, "b1&", false, false, 0, 10).unwrap()), [(0, 2, 1)]);
        assert_eq!(wb.find_all(None, "", false, false, 0, 10).unwrap(), FindAllPage::default());
    }

    #[test]
    fn pages_run_across_sheets_with_the_whole_count() {
        let mut wb = Workbook::new().unwrap();
        wb.add_sheet().unwrap();
        for s in 0..2 {
            for r in 1..=3 {
                wb.set_input(s, r, 1, "x").unwrap();
            }
        }
        let page = |offset| wb.find_all(None, "x", false, false, offset, 2).unwrap();
        assert_eq!(at(&page(0)), [(0, 1, 1), (0, 2, 1)]);
        assert_eq!(at(&page(2)), [(0, 3, 1), (1, 1, 1)]);
        assert_eq!(at(&page(4)), [(1, 2, 1), (1, 3, 1)]);
        assert_eq!((page(6).total, page(6).items.len()), (6, 0));
    }

    #[test]
    fn long_texts_are_cut() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, &"가".repeat(300)).unwrap();
        assert_eq!(wb.find_all(Some(0), "가", false, false, 0, 1).unwrap().items[0].value.chars().count(), SHOWN_CHARS + 1);
    }
}
