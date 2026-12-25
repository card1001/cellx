//! Help while typing into cells: the texts a column already holds (셀 내용
//! 자동 완성 and Alt+↓) and 자동 고침 of what was just typed. Imported and
//! pasted data never come through here.

use std::collections::HashSet;
use std::ops::Range;

use ironcalc_base::types::Cell;
use serde::Deserialize;

use crate::error::Result;
use crate::rich_text::TextEdit;
use crate::sheetopts::Guard;
use crate::spell::rewrite_text;
use crate::value::Scalar;
use crate::workbook::{CellRange, RecalcStats, Workbook};

/// Cells looked at above and below the cell being typed into.
const REACH: i32 = 5000;
const LAST_ROW: i32 = 1_048_576;

/// The switches of 자동 고침 and its replace list.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct AutoCorrect {
    pub replace: bool,
    /// What is typed and what takes its place.
    pub list: Vec<(String, String)>,
    pub two_caps: bool,
    pub links: bool,
}

impl Workbook {
    /// The distinct texts in the filled cells that touch `row` from above and
    /// below in this column, sorted. Formulas and numbers are left out. Texts
    /// that differ only in case count once, as the one nearest above.
    pub fn column_entries(&self, sheet: u32, row: i32, col: i32) -> Result<Vec<String>> {
        let ws = self.model().workbook.worksheet(sheet)?;
        let filled = |r: &i32| ws.cell(*r, col).is_some_and(|c| !matches!(*c, Cell::EmptyCell { .. }));
        let above = ((row - REACH).max(1)..row).rev().take_while(filled);
        let below = (row + 1..=row.saturating_add(REACH).min(LAST_ROW)).take_while(filled);
        let mut seen = HashSet::new();
        let mut out: Vec<(String, String)> = Vec::new();
        for r in above.chain(below) {
            if !ws.cell(r, col).is_some_and(|c| matches!(*c, Cell::SharedString { .. })) {
                continue;
            }
            let Scalar::Text(text) = self.value(sheet, r, col)? else { continue };
            let key = text.to_lowercase();
            if !text.is_empty() && seen.insert(key.clone()) {
                out.push((key, text));
            }
        }
        out.sort();
        Ok(out.into_iter().map(|(_, text)| text).collect())
    }

    /// 자동 고침 of a cell just typed into; `before` is the text the typing
    /// started from (empty for a new entry), which is left as it is. The
    /// replace list, two initial capitals and links are one undo step each, so
    /// Ctrl+Z takes them back one at a time. Formulas are never touched.
    /// Nothing is returned when nothing was corrected.
    pub fn autocorrect_cell(&mut self, sheet: u32, row: i32, col: i32, before: &str, options: &AutoCorrect) -> Result<Option<RecalcStats>> {
        let mut stats = None;
        let one = CellRange { r0: row, c0: col, r1: row, c1: col };
        let Some(mut text) = self.typed_text(sheet, row, col)? else { return Ok(stats) };
        if self.guard(sheet, one, Guard::Content).is_err() {
            return Ok(stats);
        }
        let mut typed = changed(before.strip_prefix('\'').unwrap_or(before), &text);
        if link_target(&text).is_none() {
            for step in 0..2 {
                let edits = match step {
                    0 if options.replace => replacements(&text, &options.list),
                    1 if options.two_caps => two_capitals(&text),
                    _ => continue,
                };
                let edits: Vec<TextEdit> = edits.into_iter().filter(|(r, _)| r.start < typed.end && r.end > typed.start).collect();
                if edits.is_empty() {
                    continue;
                }
                let start = self.begin();
                if let Err(e) = rewrite_text(self, sheet, row, col, &text, &edits) {
                    self.roll_back(start);
                    return Err(e);
                }
                stats = Some(self.commit(start)?);
                for (range, to) in &edits {
                    typed.end = (typed.end + to.len()).saturating_sub(range.len());
                }
                let Some(now) = self.typed_text(sheet, row, col)? else { return Ok(stats) };
                text = now;
            }
        }
        if options.links && self.guard(sheet, one, Guard::FormatCells).is_ok() {
            // A cell that has a link follows the new address typed into it.
            let old = self.link_at(sheet, row, col)?.map(|l| l.target);
            if let Some(target) = link_target(&text).filter(|t| old.as_ref() != Some(t)) {
                stats = Some(self.set_link(sheet, row, col, &target, false, None)?);
            }
        }
        Ok(stats)
    }

    /// The text of a cell that holds a typed text, not a formula or a number.
    fn typed_text(&self, sheet: u32, row: i32, col: i32) -> Result<Option<String>> {
        if self.input(sheet, row, col)?.starts_with('=') {
            return Ok(None);
        }
        Ok(match self.value(sheet, row, col)? {
            Scalar::Text(t) => Some(t),
            _ => None,
        })
    }
}

/// The part of `after` that is not the start or the end of `before`.
fn changed(before: &str, after: &str) -> Range<usize> {
    let start: usize = before.chars().zip(after.chars()).take_while(|(a, b)| a == b).map(|(a, _)| a.len_utf8()).sum();
    let end: usize = before[start..]
        .chars()
        .rev()
        .zip(after[start..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    start..after.len() - end
}

/// Where the entries of the replace list are found, longest first. An entry
/// that begins or ends with a letter or digit matches only at a word boundary
/// there. Case is ignored, and a capitalized match capitalizes what replaces it.
fn replacements(text: &str, list: &[(String, String)]) -> Vec<TextEdit> {
    let mut list: Vec<&(String, String)> = list.iter().filter(|(from, _)| !from.is_empty()).collect();
    list.sort_by_key(|(from, _)| std::cmp::Reverse(from.chars().count()));
    let same = |a: char, b: char| a.to_lowercase().eq(b.to_lowercase());
    let mut out: Vec<TextEdit> = Vec::new();
    let mut done = 0;
    for (i, _) in text.char_indices() {
        if i < done {
            continue;
        }
        for (from, to) in &list {
            let mut rest = text[i..].chars();
            let mut len = 0;
            if !from.chars().all(|f| rest.next().is_some_and(|c| {
                len += c.len_utf8();
                same(c, f)
            })) {
                continue;
            }
            let joined = |edge: Option<char>, next: Option<char>| edge.is_some_and(char::is_alphanumeric) && next.is_some_and(char::is_alphanumeric);
            let found = &text[i..i + len];
            if joined(from.chars().next(), text[..i].chars().next_back()) || joined(from.chars().next_back(), text[i + len..].chars().next()) {
                continue;
            }
            let to = in_case_of(found, from, to);
            if to != found {
                out.push((i..i + len, to));
            }
            done = i + len;
            break;
        }
    }
    out
}

fn in_case_of(found: &str, from: &str, to: &str) -> String {
    let first_upper = |s: &str| s.chars().find(|c| c.is_uppercase() || c.is_lowercase()).is_some_and(char::is_uppercase);
    if found == from || !first_upper(found) || first_upper(from) {
        return to.to_string();
    }
    let cased = found.chars().filter(|c| c.is_uppercase() || c.is_lowercase()).count();
    if cased > 1 && !found.chars().any(char::is_lowercase) {
        return to.to_uppercase();
    }
    let mut chars = to.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// Words that start with two capitals and go on in lower case: "THe" → "The".
/// Units such as "MHz" and plurals such as "IDs" stay.
fn two_capitals(text: &str) -> Vec<TextEdit> {
    let cased = |c: char| c.is_uppercase() || c.is_lowercase();
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (cased(c), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                start = None;
                let word: Vec<char> = text[s..i].chars().collect();
                let plural = word.len() == 3 && word[2] == 's';
                if word.len() >= 3
                    && word[0].is_uppercase()
                    && word[1].is_uppercase()
                    && word[2..].iter().all(|c| c.is_lowercase())
                    && !plural
                    && !["MHz", "GHz", "THz", "PHz"].contains(&&text[s..i])
                {
                    let at = s + word[0].len_utf8();
                    out.push((at..at + word[1].len_utf8(), word[1].to_lowercase().collect()));
                }
            }
            _ => {}
        }
    }
    out
}

/// The address a whole entry links to, if it is a web or e-mail address.
fn link_target(text: &str) -> Option<String> {
    let t = text.trim();
    if t.chars().any(char::is_whitespace) {
        return None;
    }
    let lower = t.to_lowercase();
    if ["http://", "https://", "ftp://", "ftps://", "mailto:"].iter().any(|p| lower.len() > p.len() && lower.starts_with(p)) {
        return Some(t.to_string());
    }
    if lower.strip_prefix("www.").is_some_and(|rest| !rest.is_empty() && !rest.starts_with('.')) {
        return Some(format!("http://{t}"));
    }
    let (user, domain) = t.split_once('@')?;
    let labels: Vec<&str> = domain.split('.').collect();
    let address = !user.is_empty()
        && user.chars().all(|c| c.is_alphanumeric() || "._%+-".contains(c))
        && labels.len() > 1
        && labels.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_alphanumeric() || c == '-'))
        && labels.last().is_some_and(|l| l.len() > 1 && l.chars().all(char::is_alphabetic));
    address.then(|| format!("mailto:{t}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rich_text::TextRun;
    use ironcalc_base::types::DxfFont;

    fn all() -> AutoCorrect {
        let list = [("(c)", "©"), ("teh", "the"), ("-->", "→"), ("...", "…")];
        AutoCorrect { replace: true, two_caps: true, links: true, list: list.map(|(a, b)| (a.to_string(), b.to_string())).to_vec() }
    }

    fn typed(wb: &mut Workbook, row: i32, input: &str) -> String {
        wb.set_input(0, row, 1, input).unwrap();
        wb.autocorrect_cell(0, row, 1, "", &all()).unwrap();
        wb.input(0, row, 1).unwrap()
    }

    #[test]
    fn column_entries_are_the_texts_of_the_touching_block() {
        let mut wb = Workbook::new().unwrap();
        for (row, input) in [(1, "far"), (3, "Seoul"), (4, "12"), (5, "=\"made\""), (6, "busan"), (8, "SEOUL"), (9, "Daegu"), (11, "far too")] {
            wb.set_input(0, row, 1, input).unwrap();
        }
        assert_eq!(wb.column_entries(0, 7, 1).unwrap(), ["busan", "Daegu", "Seoul"]);
        assert_eq!(wb.column_entries(0, 7, 2).unwrap(), Vec::<String>::new());
    }

    #[test]
    fn each_correction_is_its_own_undo_step() {
        let mut wb = Workbook::new().unwrap();
        assert_eq!(typed(&mut wb, 1, "(C) Teh THe end..."), "© The The end…");
        wb.undo().unwrap();
        assert_eq!(wb.input(0, 1, 1).unwrap(), "© The THe end…");
        wb.undo().unwrap();
        assert_eq!(wb.input(0, 1, 1).unwrap(), "(C) Teh THe end...");
        wb.undo().unwrap();
        assert_eq!(wb.input(0, 1, 1).unwrap(), "");
    }

    #[test]
    fn addresses_become_links_that_undo_alone() {
        let mut wb = Workbook::new().unwrap();
        for (row, text, target) in [(1, "www.example.com/a...", "http://www.example.com/a..."), (2, "a.b@example.co.kr", "mailto:a.b@example.co.kr"), (3, "https://x.io", "https://x.io")] {
            assert_eq!(typed(&mut wb, row, text), text);
            assert_eq!(wb.link_at(0, row, 1).unwrap().unwrap().target, target);
            wb.undo().unwrap();
            assert!(wb.link_at(0, row, 1).unwrap().is_none());
            assert_eq!(wb.input(0, row, 1).unwrap(), text);
        }
        // Without 자동 고침 (imports, pasting, the switch off) nothing links.
        wb.set_input(0, 9, 1, "www.example.com").unwrap();
        assert!(wb.link_at(0, 9, 1).unwrap().is_none());
        for text in ["see www.example.com", "a@b", "@home", "http://"] {
            assert!(link_target(text).is_none(), "{text}");
        }
    }

    #[test]
    fn formulas_numbers_words_within_words_and_old_text_stay() {
        let mut wb = Workbook::new().unwrap();
        assert_eq!(typed(&mut wb, 1, "=\"(c)\""), "=\"(c)\"");
        assert_eq!(typed(&mut wb, 2, "steh tehs IDs MHz 3GHz"), "steh tehs IDs MHz 3GHz");
        assert_eq!(typed(&mut wb, 3, "'(c)"), "'©");
        // Only what the edit added to a text that was there is corrected.
        wb.set_input(0, 4, 1, "THe (c) THe").unwrap();
        wb.autocorrect_cell(0, 4, 1, "THe (c)", &all()).unwrap();
        assert_eq!(wb.input(0, 4, 1).unwrap(), "THe (c) The");
        // Switches work one by one.
        wb.set_input(0, 5, 1, "(c) THe").unwrap();
        wb.autocorrect_cell(0, 5, 1, "", &AutoCorrect { two_caps: true, ..AutoCorrect::default() }).unwrap();
        assert_eq!(wb.input(0, 5, 1).unwrap(), "(c) The");
    }

    #[test]
    fn replacing_keeps_the_fonts_of_the_other_letters() {
        let bold = Some(DxfFont { b: Some(true), ..Default::default() });
        let run = |text: &str, font: &Option<DxfFont>| TextRun { text: text.into(), font: font.clone() };
        let mut wb = Workbook::new().unwrap();
        let runs = |wb: &Workbook| wb.model().rich_text(0, 1, 1).map(<[TextRun]>::to_vec);
        let before = vec![run("ab", &None), run("cd", &bold), run(" cd", &None)];
        wb.set_rich_text(0, 1, 1, before.clone()).unwrap();
        // The replacement takes the font of the first letter it replaces.
        assert!(wb.replace_in_cell(0, 1, 1, "BC", "xyz", false, false).unwrap());
        assert_eq!(runs(&wb).unwrap(), [run("axyz", &None), run("d", &bold), run(" cd", &None)]);
        wb.undo().unwrap();
        assert_eq!(runs(&wb).unwrap(), before);
        wb.replace_all(Some(0), "cd", "12", true, false).unwrap();
        assert_eq!(runs(&wb).unwrap(), [run("ab", &None), run("12", &bold), run(" 12", &None)]);
        wb.undo().unwrap();
        assert_eq!(runs(&wb).unwrap(), before);
    }
}
