//! One run of the spelling check over a sheet or a selection. The workbook is
//! read a chunk at a time, so the caller can stop between chunks, and each
//! distinct word is checked once.

use std::collections::{HashMap, HashSet};

use ironcalc_base::types::Cell;
use serde::Serialize;

use super::{words, Script, SpellOptions, Speller, Token};
use crate::error::{CellxError, Result};
use crate::rich_text::{splice_text, TextEdit};
use crate::value::Scalar;
use crate::sheetopts::Guard;
use crate::workbook::{CellRange, RecalcStats, Workbook};

/// What is to be checked.
#[derive(Debug, Clone)]
pub enum SpellScope {
    /// The sheet, from the active cell to the end, then from the start.
    Sheet { row: i32, col: i32 },
    /// Only these cells.
    Ranges(Vec<CellRange>),
}

#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SpellStep {
    /// A word not in the dictionary.
    Word { row: i32, col: i32, word: String, text: String, suggestions: Vec<String> },
    /// The chunk ended; call again.
    Working { done: usize, total: usize },
    /// The end of the sheet: ask whether to continue at the start.
    Wrap,
    Done {
        /// Protected cells with unknown words, left as they are.
        protected: usize,
        /// Words left unchecked for want of a dictionary for their script.
        unchecked: Vec<Script>,
    },
}

/// Where the current word is.
#[derive(Clone)]
struct At {
    row: i32,
    col: i32,
    start: usize,
    word: String,
    script: Script,
}

pub struct SpellSession {
    sheet: u32,
    options: SpellOptions,
    /// Cells holding text constants, by row and column.
    cells: Vec<(i32, i32)>,
    /// Index of the first cell at or after the active cell.
    first: usize,
    /// Whether the cells before `first` are being checked.
    wrapped: bool,
    pos: usize,
    /// Bytes of the cell at `pos` already dealt with.
    offset: usize,
    /// Each distinct word looked up, and whether it is spelled correctly.
    cache: HashMap<(Script, String), Option<bool>>,
    protected: HashSet<(i32, i32)>,
    unchecked: HashSet<Script>,
    current: Option<At>,
}

impl SpellSession {
    pub fn new(wb: &Workbook, sheet: u32, scope: SpellScope, options: SpellOptions) -> Result<SpellSession> {
        let ws = wb.model().workbook.worksheet(sheet)?;
        let inside = |r: i32, c: i32| match &scope {
            SpellScope::Sheet { .. } => true,
            SpellScope::Ranges(ranges) => ranges.iter().any(|a| a.contains(r, c)),
        };
        let mut cells: Vec<(i32, i32)> = ws
            .sheet_data
            .cells()
            .filter(|(r, c, cell)| matches!(**cell, Cell::SharedString { .. }) && inside(*r, *c))
            .map(|(r, c, _)| (r, c))
            .collect();
        cells.sort_unstable();
        let first = match scope {
            SpellScope::Sheet { row, col } => cells.partition_point(|at| *at < (row, col)),
            SpellScope::Ranges(_) => 0,
        };
        Ok(SpellSession {
            sheet,
            options,
            cells,
            first,
            wrapped: false,
            pos: first,
            offset: 0,
            cache: HashMap::new(),
            protected: HashSet::new(),
            unchecked: HashSet::new(),
            current: None,
        })
    }

    /// The text of a cell that holds a text constant.
    fn text(wb: &Workbook, sheet: u32, row: i32, col: i32) -> Result<Option<String>> {
        let ws = wb.model().workbook.worksheet(sheet)?;
        if !ws.cell(row, col).is_some_and(|c| matches!(*c, Cell::SharedString { .. })) {
            return Ok(None);
        }
        Ok(match wb.value(sheet, row, col)? {
            Scalar::Text(t) => Some(t),
            _ => None,
        })
    }

    fn end(&self) -> usize {
        if self.wrapped {
            self.first
        } else {
            self.cells.len()
        }
    }

    /// Looks at up to `chunk` cells for the next unknown word.
    pub fn next(&mut self, wb: &Workbook, speller: &Speller, ignored: &HashSet<String>, chunk: usize) -> Result<SpellStep> {
        self.current = None;
        let mut left = chunk.max(1);
        while self.pos < self.end() {
            if left == 0 {
                let done = if self.wrapped { self.cells.len() - self.first + self.pos } else { self.pos - self.first };
                return Ok(SpellStep::Working { done, total: self.cells.len() });
            }
            left -= 1;
            let (row, col) = self.cells[self.pos];
            if let Some(text) = Self::text(wb, self.sheet, row, col)? {
                let cell = CellRange { r0: row, c0: col, r1: row, c1: col };
                for t in words(&text, &self.options) {
                    if t.start < self.offset || ignored.contains(t.word) || self.correct(speller, &t) {
                        continue;
                    }
                    if wb.guard(self.sheet, cell, Guard::Content).is_err() {
                        self.protected.insert((row, col));
                        break;
                    }
                    let suggestions = speller.suggest(t.word, t.script);
                    self.current = Some(At { row, col, start: t.start, word: t.word.to_string(), script: t.script });
                    let word = t.word.to_string();
                    return Ok(SpellStep::Word { row, col, word, text, suggestions });
                }
            }
            self.pos += 1;
            self.offset = 0;
        }
        if !self.wrapped && self.first > 0 {
            return Ok(SpellStep::Wrap);
        }
        let mut unchecked: Vec<Script> = self.unchecked.iter().copied().collect();
        unchecked.sort_by_key(|s| s.key());
        Ok(SpellStep::Done { protected: self.protected.len(), unchecked })
    }

    /// Words without a dictionary count as correct, and their script is noted.
    fn correct(&mut self, speller: &Speller, t: &Token) -> bool {
        let known = *self
            .cache
            .entry((t.script, t.word.to_string()))
            .or_insert_with(|| speller.check(t.word, t.script));
        if known.is_none() {
            self.unchecked.insert(t.script);
        }
        known != Some(false)
    }

    /// Continue at the start of the sheet.
    pub fn wrap(&mut self) {
        if !self.wrapped {
            self.wrapped = true;
            self.pos = 0;
            self.offset = 0;
        }
    }

    /// 한 번 건너뛰기.
    pub fn ignore(&mut self) {
        if let Some(at) = &self.current {
            self.offset = at.start + at.word.len();
        }
    }

    /// The word being shown, for 모두 건너뛰기 and 사전에 추가.
    pub fn current_word(&self) -> Option<&str> {
        self.current.as_ref().map(|a| a.word.as_str())
    }

    /// The dictionaries changed: look words up again.
    pub fn forget(&mut self) {
        self.cache.clear();
    }

    /// 변경: the word being shown becomes `to`, as one undo step.
    pub fn change(&mut self, wb: &mut Workbook, to: &str) -> Result<RecalcStats> {
        let Some(at) = self.current.clone() else { return Err(CellxError::Calc("바꿀 단어가 없습니다.".into())) };
        let Some(text) = Self::text(wb, self.sheet, at.row, at.col)? else { return Ok(RecalcStats::default()) };
        if text.get(at.start..at.start + at.word.len()) != Some(at.word.as_str()) {
            // The cell changed since it was read; it is looked at again.
            self.offset = 0;
            return Ok(RecalcStats::default());
        }
        let edits = [(at.start..at.start + at.word.len(), to.to_string())];
        let start = wb.begin();
        if let Err(e) = rewrite_text(wb, self.sheet, at.row, at.col, &text, &edits) {
            wb.roll_back(start);
            return Err(e);
        }
        self.offset = at.start + to.len();
        wb.commit(start)
    }

    /// 모두 변경: every occurrence of the word in the cells being checked, as one
    /// undo step. Returns the cells changed; protected ones are counted apart.
    pub fn change_all(&mut self, wb: &mut Workbook, to: &str) -> Result<(usize, RecalcStats)> {
        let Some(at) = self.current.clone() else { return Err(CellxError::Calc("바꿀 단어가 없습니다.".into())) };
        let start = wb.begin();
        let mut changed = 0;
        for &(row, col) in &self.cells {
            let Some(text) = Self::text(wb, self.sheet, row, col)? else { continue };
            if !text.contains(&at.word) {
                continue;
            }
            let found: Vec<usize> = words(&text, &self.options)
                .iter()
                .filter(|t| t.word == at.word && t.script == at.script)
                .map(|t| t.start)
                .collect();
            if found.is_empty() {
                continue;
            }
            if wb.guard(self.sheet, CellRange { r0: row, c0: col, r1: row, c1: col }, Guard::Content).is_err() {
                self.protected.insert((row, col));
                continue;
            }
            let edits: Vec<TextEdit> = found.into_iter().map(|i| (i..i + at.word.len(), to.to_string())).collect();
            if let Err(e) = rewrite_text(wb, self.sheet, row, col, &text, &edits) {
                wb.roll_back(start);
                return Err(e);
            }
            changed += 1;
        }
        // Read the current cell again from its start: its offsets moved.
        self.offset = 0;
        // What was typed is the user's choice, even if the dictionary lacks it.
        for t in words(to, &self.options) {
            self.cache.insert((t.script, t.word.to_string()), Some(true));
        }
        Ok((changed, wb.commit(start)?))
    }
}

/// Changes parts of a cell's text; the other letters keep their fonts.
pub(crate) fn rewrite_text(wb: &mut Workbook, sheet: u32, row: i32, col: i32, text: &str, edits: &[TextEdit]) -> Result<()> {
    let runs = wb.runs_before(sheet, row, col);
    write_text(wb, sheet, row, col, &splice_text(text, edits))?;
    match runs {
        Some(runs) => wb.splice_cell_runs(sheet, row, col, &runs, edits),
        None => Ok(()),
    }
}

/// Writes `text` so that it stays text: an entry such as "1/2", "TRUE" or
/// "=A1" would otherwise be read as a number, a logical value or a formula.
fn write_text(wb: &mut Workbook, sheet: u32, row: i32, col: i32, text: &str) -> Result<()> {
    let quoted = wb.input(sheet, row, col)?.starts_with('\'');
    if !quoted && !text.starts_with(['=', '\'']) {
        wb.write_input(sheet, row, col, text, true)?;
        if text.is_empty() || matches!(wb.value(sheet, row, col)?, Scalar::Text(t) if t == text) {
            return Ok(());
        }
    }
    wb.write_input(sheet, row, col, &format!("'{text}"), true)
}
