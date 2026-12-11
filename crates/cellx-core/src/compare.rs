//! 통합 문서 비교: two workbooks compared sheet by sheet and cell by cell —
//! values, formulas and formatting — with inserted and deleted rows lined up
//! first, as Excel's Spreadsheet Compare does. Design: `docs/design/workbook-compare.md`.
//!
//! Formulas are compared in their relative (R1C1) form, so a formula that only
//! moved down with an inserted row is not reported as changed. Values are the
//! ones the files hold (no recalculation).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};

use ironcalc_base::types::Style;
use serde::Serialize;

use crate::audit::DependentIndex;
use crate::error::Result;
use crate::refs::{column_name, relative_form};
use crate::value::Scalar;
use crate::workbook::Workbook;

/// Middle sections (after the common top and bottom are set aside) larger
/// than this many old×new row pairs are compared row by row instead of
/// being aligned, to keep memory bounded (4M pairs ≈ 16 MB).
const MAX_ALIGN_PAIRS: usize = 4_000_000;

#[derive(Debug, Clone)]
pub struct CompareOptions {
    /// Cell differences listed in the report; counts keep going past it.
    pub max_diffs: usize,
    /// Line up inserted and deleted rows before comparing cells.
    pub align_rows: bool,
    /// Report formatting (number format, font, fill, border, alignment) changes.
    pub formats: bool,
    /// For this many changed input cells, count the formulas in the new
    /// workbook that depend on them (directly or not). 0 turns it off.
    pub impact_cells: usize,
}

impl Default for CompareOptions {
    fn default() -> Self {
        CompareOptions { max_diffs: 10_000, align_rows: true, formats: true, impact_cells: 500 }
    }
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum DiffKind {
    /// A cell that is empty in the old workbook has content in the new one.
    Added,
    /// A cell with content in the old workbook is empty in the new one.
    Removed,
    /// A constant changed, or a formula (unchanged) now shows another value.
    ValueChanged,
    /// Both cells hold formulas but not the same one.
    FormulaChanged,
    /// A formula was overwritten with a constant (상수로 덮인 수식).
    FormulaToConstant,
    ConstantToFormula,
    /// Same content, different formatting.
    FormatChanged,
}

/// One side of a changed cell.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct CellSide {
    pub row: i32,
    /// What the formula bar shows: the formula or the constant.
    pub input: String,
    /// The value the file holds.
    pub value: String,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct CellDiff {
    pub kind: DiffKind,
    pub col: i32,
    /// The cell in the new workbook (or the old one when removed), A1-style.
    pub cell: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old: Option<CellSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<CellSide>,
    /// Which parts of the formatting changed: `num_fmt`, `font`, `fill`,
    /// `border`, `alignment`, `quote_prefix`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub format: Vec<String>,
    /// Formulas in the new workbook that depend on this changed input.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact: Option<usize>,
}

#[derive(Serialize, Debug, Clone, Default, PartialEq)]
pub struct DiffCounts {
    pub added: usize,
    pub removed: usize,
    pub values: usize,
    pub formulas: usize,
    pub formula_to_constant: usize,
    pub constant_to_formula: usize,
    pub formats: usize,
    pub inserted_rows: usize,
    pub deleted_rows: usize,
}

impl DiffCounts {
    fn add(&mut self, kind: DiffKind) {
        match kind {
            DiffKind::Added => self.added += 1,
            DiffKind::Removed => self.removed += 1,
            DiffKind::ValueChanged => self.values += 1,
            DiffKind::FormulaChanged => self.formulas += 1,
            DiffKind::FormulaToConstant => self.formula_to_constant += 1,
            DiffKind::ConstantToFormula => self.constant_to_formula += 1,
            DiffKind::FormatChanged => self.formats += 1,
        }
    }

    fn merge(&mut self, o: &DiffCounts) {
        self.added += o.added;
        self.removed += o.removed;
        self.values += o.values;
        self.formulas += o.formulas;
        self.formula_to_constant += o.formula_to_constant;
        self.constant_to_formula += o.constant_to_formula;
        self.formats += o.formats;
        self.inserted_rows += o.inserted_rows;
        self.deleted_rows += o.deleted_rows;
    }

    pub fn total_cells(&self) -> usize {
        self.added + self.removed + self.values + self.formulas + self.formula_to_constant + self.constant_to_formula + self.formats
    }
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SheetStatus {
    Same,
    Changed,
    Added,
    Removed,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct SheetDiff {
    pub name: String,
    pub status: SheetStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_index: Option<u32>,
    /// Rows of the new sheet with no counterpart in the old one.
    pub inserted_rows: Vec<i32>,
    /// Rows of the old sheet with no counterpart in the new one.
    pub deleted_rows: Vec<i32>,
    /// False when the sheet was too large to align and rows were compared
    /// by position.
    pub aligned: bool,
    /// Paired rows as runs `[old_row, new_row, length]`: row `old_row + k`
    /// of the old sheet lines up with `new_row + k` of the new one. Rows
    /// in no run (empty or not) have no counterpart. The side-by-side view
    /// uses it to show matching rows next to each other.
    pub row_runs: Vec<[i32; 3]>,
    pub counts: DiffCounts,
    pub cells: Vec<CellDiff>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct CompareReport {
    pub sheets: Vec<SheetDiff>,
    pub counts: DiffCounts,
    /// More cell differences than `max_diffs`; `counts` are still complete.
    pub truncated: bool,
}

impl CompareReport {
    pub fn is_identical(&self) -> bool {
        self.sheets.iter().all(|s| s.status == SheetStatus::Same)
    }
}

// ------------------------------------------------------------ snapshots

struct Snap {
    input: String,
    /// Relative form of the formula; `None` for constants.
    rel: Option<String>,
    value: Scalar,
    style: i32,
}

impl Snap {
    fn has_content(&self) -> bool {
        !self.input.is_empty()
    }

    fn key(&self) -> &str {
        self.rel.as_deref().unwrap_or(&self.input)
    }
}

struct SheetSnap {
    cells: BTreeMap<(i32, i32), Snap>,
    max_row: i32,
}

impl SheetSnap {
    fn row(&self, r: i32) -> impl Iterator<Item = (&(i32, i32), &Snap)> {
        self.cells.range((r, i32::MIN)..=(r, i32::MAX))
    }

    /// A fingerprint of the row's content (formulas in relative form), so a
    /// row that moved keeps its key.
    fn row_key(&self, r: i32) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for ((_, c), s) in self.row(r).filter(|(_, s)| s.has_content()) {
            c.hash(&mut h);
            s.key().hash(&mut h);
        }
        h.finish()
    }
}

fn snapshot(wb: &Workbook, sheet: u32) -> Result<SheetSnap> {
    let model = wb.model();
    let ws = model.workbook.worksheet(sheet)?;
    let mut cells = BTreeMap::new();
    let mut max_row = 0;
    for (row, col, cell) in ws.sheet_data.cells() {
        let input = wb.input(sheet, row, col)?;
        let rel = (cell.get_formula().is_some() || input.starts_with('=')).then(|| relative_form(&input, row, col));
        let value = wb.value(sheet, row, col)?;
        let style = model.get_cell_style_index(sheet, row, col)?;
        if !input.is_empty() {
            max_row = max_row.max(row);
        }
        cells.insert((row, col), Snap { input, rel, value, style });
    }
    // Styled empty cells below the last value still count as rows.
    if let Some(((r, _), _)) = cells.iter().next_back() {
        max_row = max_row.max(*r);
    }
    Ok(SheetSnap { cells, max_row })
}

struct Styles<'a> {
    wb: &'a Workbook,
    cache: HashMap<i32, Style>,
}

impl<'a> Styles<'a> {
    fn new(wb: &'a Workbook) -> Self {
        Styles { wb, cache: HashMap::new() }
    }

    fn get(&mut self, index: i32) -> Style {
        if let Some(s) = self.cache.get(&index) {
            return s.clone();
        }
        let s = self.wb.model().workbook.styles.get_style(index).unwrap_or_default();
        self.cache.insert(index, s.clone());
        s
    }
}

fn style_changes(a: &Style, b: &Style) -> Vec<String> {
    let mut out = Vec::new();
    if a.num_fmt != b.num_fmt {
        out.push("num_fmt");
    }
    if a.font != b.font {
        out.push("font");
    }
    if a.fill != b.fill {
        out.push("fill");
    }
    if a.border != b.border {
        out.push("border");
    }
    if a.alignment.clone().unwrap_or_default() != b.alignment.clone().unwrap_or_default() {
        out.push("alignment");
    }
    if a.quote_prefix != b.quote_prefix {
        out.push("quote_prefix");
    }
    out.into_iter().map(String::from).collect()
}

fn same_value(a: &Scalar, b: &Scalar) -> bool {
    match (a, b) {
        (Scalar::Number(x), Scalar::Number(y)) => x == y || (x - y).abs() <= 1e-12 * x.abs().max(y.abs()),
        _ => a == b,
    }
}

// ------------------------------------------------------------ row alignment

/// Lines up two sequences of row keys. Each pair is (old index, new index);
/// one side is `None` for a deleted or inserted row. Rows with equal keys are
/// matched by longest common subsequence; unmatched rows between two matches
/// are paired in order (a changed row) and the rest are inserts or deletes.
/// The flag is false when the middle section was too large and rows were
/// paired by position.
pub fn align_rows(old: &[u64], new: &[u64]) -> (Vec<(Option<usize>, Option<usize>)>, bool) {
    let (n, m) = (old.len(), new.len());
    let mut p = 0;
    while p < n && p < m && old[p] == new[p] {
        p += 1;
    }
    let mut s = 0;
    while s < n - p && s < m - p && old[n - 1 - s] == new[m - 1 - s] {
        s += 1;
    }
    let a = &old[p..n - s];
    let b = &new[p..m - s];
    let mut aligned = true;
    // Matched (old, new) pairs inside the middle section.
    let mut matches: Vec<(usize, usize)> = Vec::new();
    if !a.is_empty() && !b.is_empty() {
        if a.len().saturating_mul(b.len()) <= MAX_ALIGN_PAIRS {
            let w = b.len() + 1;
            let mut t = vec![0u32; (a.len() + 1) * w];
            for i in (0..a.len()).rev() {
                for j in (0..b.len()).rev() {
                    t[i * w + j] = if a[i] == b[j] {
                        t[(i + 1) * w + j + 1] + 1
                    } else {
                        t[(i + 1) * w + j].max(t[i * w + j + 1])
                    };
                }
            }
            let (mut i, mut j) = (0, 0);
            while i < a.len() && j < b.len() {
                if a[i] == b[j] {
                    matches.push((i, j));
                    i += 1;
                    j += 1;
                } else if t[(i + 1) * w + j] >= t[i * w + j + 1] {
                    i += 1;
                } else {
                    j += 1;
                }
            }
        } else {
            aligned = false;
        }
    }
    let mut out = Vec::with_capacity(n.max(m));
    for k in 0..p {
        out.push((Some(k), Some(k)));
    }
    let (mut i, mut j) = (0, 0);
    let gap = |out: &mut Vec<_>, i0: usize, i1: usize, j0: usize, j1: usize| {
        let paired = (i1 - i0).min(j1 - j0);
        for k in 0..paired {
            out.push((Some(p + i0 + k), Some(p + j0 + k)));
        }
        for k in i0 + paired..i1 {
            out.push((Some(p + k), None));
        }
        for k in j0 + paired..j1 {
            out.push((None, Some(p + k)));
        }
    };
    for &(mi, mj) in &matches {
        gap(&mut out, i, mi, j, mj);
        out.push((Some(p + mi), Some(p + mj)));
        i = mi + 1;
        j = mj + 1;
    }
    gap(&mut out, i, a.len(), j, b.len());
    for k in 0..s {
        out.push((Some(n - s + k), Some(m - s + k)));
    }
    (out, aligned)
}

// ------------------------------------------------------------ comparison

struct Sides<'a> {
    old: &'a SheetSnap,
    new: &'a SheetSnap,
    old_styles: Styles<'a>,
    new_styles: Styles<'a>,
}

fn side(s: &Snap, row: i32) -> CellSide {
    CellSide { row, input: s.input.clone(), value: s.value.display() }
}

fn diff_cell(sides: &mut Sides, o: Option<(i32, &Snap)>, n: Option<(i32, &Snap)>, col: i32, formats: bool) -> Option<CellDiff> {
    let oc = o.filter(|(_, s)| s.has_content());
    let nc = n.filter(|(_, s)| s.has_content());
    let kind = match (oc, nc) {
        (None, None) => None,
        (None, Some(_)) => Some(DiffKind::Added),
        (Some(_), None) => Some(DiffKind::Removed),
        (Some((_, a)), Some((_, b))) => match (&a.rel, &b.rel) {
            (Some(x), Some(y)) if x != y => Some(DiffKind::FormulaChanged),
            (Some(_), Some(_)) => (!same_value(&a.value, &b.value)).then_some(DiffKind::ValueChanged),
            (Some(_), None) => Some(DiffKind::FormulaToConstant),
            (None, Some(_)) => Some(DiffKind::ConstantToFormula),
            (None, None) => (a.input != b.input || !same_value(&a.value, &b.value)).then_some(DiffKind::ValueChanged),
        },
    };
    let format = if formats {
        let os = o.map(|(_, s)| s.style).unwrap_or(0);
        let ns = n.map(|(_, s)| s.style).unwrap_or(0);
        let (a, b) = (sides.old_styles.get(os), sides.new_styles.get(ns));
        style_changes(&a, &b)
    } else {
        Vec::new()
    };
    let kind = match kind {
        Some(k) => k,
        None if !format.is_empty() => DiffKind::FormatChanged,
        None => return None,
    };
    let (row, _) = n.or(o)?;
    Some(CellDiff {
        kind,
        col,
        cell: format!("{}{}", column_name(col), row),
        old: o.filter(|(_, s)| s.has_content()).map(|(r, s)| side(s, r)),
        new: n.filter(|(_, s)| s.has_content()).map(|(r, s)| side(s, r)),
        format,
        impact: None,
    })
}

fn compare_sheet(old: &Workbook, new: &Workbook, os: u32, ns: u32, name: &str, opts: &CompareOptions, budget: &mut usize, truncated: &mut bool) -> Result<SheetDiff> {
    let a = snapshot(old, os)?;
    let b = snapshot(new, ns)?;
    let (pairs, aligned) = if opts.align_rows {
        let ka: Vec<u64> = (1..=a.max_row).map(|r| a.row_key(r)).collect();
        let kb: Vec<u64> = (1..=b.max_row).map(|r| b.row_key(r)).collect();
        align_rows(&ka, &kb)
    } else {
        let n = a.max_row.max(b.max_row) as usize;
        let pairs = (0..n)
            .map(|k| (((k as i32) < a.max_row).then_some(k), ((k as i32) < b.max_row).then_some(k)))
            .collect();
        (pairs, true)
    };
    let mut sides = Sides { old: &a, new: &b, old_styles: Styles::new(old), new_styles: Styles::new(new) };
    let mut diff = SheetDiff {
        name: name.to_string(),
        status: SheetStatus::Same,
        old_index: Some(os),
        new_index: Some(ns),
        inserted_rows: Vec::new(),
        deleted_rows: Vec::new(),
        aligned,
        row_runs: Vec::new(),
        counts: DiffCounts::default(),
        cells: Vec::new(),
    };
    for (oi, ni) in pairs {
        let orow = oi.map(|k| k as i32 + 1);
        let nrow = ni.map(|k| k as i32 + 1);
        if let (Some(o), Some(n)) = (orow, nrow) {
            match diff.row_runs.last_mut() {
                Some(run) if run[0] + run[2] == o && run[1] + run[2] == n => run[2] += 1,
                _ => diff.row_runs.push([o, n, 1]),
            }
        }
        let ocells: BTreeMap<i32, &Snap> = orow.map(|r| sides.old.row(r).map(|((_, c), s)| (*c, s)).collect()).unwrap_or_default();
        let ncells: BTreeMap<i32, &Snap> = nrow.map(|r| sides.new.row(r).map(|((_, c), s)| (*c, s)).collect()).unwrap_or_default();
        match (orow, nrow) {
            (Some(r), None) if ocells.values().any(|s| s.has_content()) => {
                diff.deleted_rows.push(r);
                diff.counts.deleted_rows += 1;
            }
            (None, Some(r)) if ncells.values().any(|s| s.has_content()) => {
                diff.inserted_rows.push(r);
                diff.counts.inserted_rows += 1;
            }
            _ => {}
        }
        let cols: BTreeSet<i32> = ocells.keys().chain(ncells.keys()).copied().collect();
        for col in cols {
            let o = orow.and_then(|r| ocells.get(&col).map(|s| (r, *s)));
            let n = nrow.and_then(|r| ncells.get(&col).map(|s| (r, *s)));
            // A whole inserted or deleted row is reported once, as a row;
            // its cells are counted but only listed while there is room.
            if let Some(d) = diff_cell(&mut sides, o, n, col, opts.formats) {
                diff.counts.add(d.kind);
                if *budget > 0 {
                    *budget -= 1;
                    diff.cells.push(d);
                } else {
                    *truncated = true;
                }
            }
        }
    }
    if diff.counts.total_cells() > 0 || diff.counts.inserted_rows > 0 || diff.counts.deleted_rows > 0 {
        diff.status = SheetStatus::Changed;
    }
    Ok(diff)
}

/// A sheet only one workbook has: its cells are all added or all removed.
fn one_sided_sheet(wb: &Workbook, sheet: u32, name: &str, added: bool, budget: &mut usize, truncated: &mut bool) -> Result<SheetDiff> {
    let snap = snapshot(wb, sheet)?;
    let mut counts = DiffCounts::default();
    let mut cells = Vec::new();
    for ((row, col), s) in snap.cells.iter().filter(|(_, s)| s.has_content()) {
        let kind = if added { DiffKind::Added } else { DiffKind::Removed };
        counts.add(kind);
        if *budget == 0 {
            *truncated = true;
            continue;
        }
        *budget -= 1;
        let sd = Some(side(s, *row));
        cells.push(CellDiff {
            kind,
            col: *col,
            cell: format!("{}{}", column_name(*col), row),
            old: if added { None } else { sd.clone() },
            new: if added { sd } else { None },
            format: Vec::new(),
            impact: None,
        });
    }
    Ok(SheetDiff {
        name: name.to_string(),
        status: if added { SheetStatus::Added } else { SheetStatus::Removed },
        old_index: (!added).then_some(sheet),
        new_index: added.then_some(sheet),
        inserted_rows: Vec::new(),
        deleted_rows: Vec::new(),
        aligned: true,
        row_runs: Vec::new(),
        counts,
        cells,
    })
}

/// Compares two workbooks: sheets are matched by name (ignoring case), in
/// the new workbook's order, with removed sheets last.
pub fn compare_workbooks(old: &Workbook, new: &Workbook, opts: &CompareOptions) -> Result<CompareReport> {
    let old_names = old.sheet_names();
    let new_names = new.sheet_names();
    let find = |names: &[String], n: &str| names.iter().position(|s| s.to_lowercase() == n.to_lowercase());
    let mut budget = opts.max_diffs;
    let mut truncated = false;
    let mut sheets = Vec::new();
    for (ni, name) in new_names.iter().enumerate() {
        let d = match find(&old_names, name) {
            Some(oi) => compare_sheet(old, new, oi as u32, ni as u32, name, opts, &mut budget, &mut truncated)?,
            None => one_sided_sheet(new, ni as u32, name, true, &mut budget, &mut truncated)?,
        };
        sheets.push(d);
    }
    for (oi, name) in old_names.iter().enumerate() {
        if find(&new_names, name).is_none() {
            sheets.push(one_sided_sheet(old, oi as u32, name, false, &mut budget, &mut truncated)?);
        }
    }

    // How far each changed input reaches in the new workbook, through the
    // engine's formula dependencies.
    if opts.impact_cells > 0 {
        let mut index: Option<DependentIndex> = None;
        let mut left = opts.impact_cells;
        'sheets: for sheet in &mut sheets {
            let Some(ns) = sheet.new_index else { continue };
            for d in &mut sheet.cells {
                let Some(n) = &d.new else { continue };
                let input_changed = !n.input.starts_with('=')
                    && matches!(d.kind, DiffKind::Added | DiffKind::ValueChanged | DiffKind::FormulaToConstant);
                if !input_changed {
                    continue;
                }
                if left == 0 {
                    break 'sheets;
                }
                left -= 1;
                let index = index.get_or_insert_with(|| DependentIndex::build(new));
                d.impact = Some(index.downstream((ns, n.row, d.col), 10_000));
            }
        }
    }

    let mut counts = DiffCounts::default();
    for s in &sheets {
        counts.merge(&s.counts);
    }
    Ok(CompareReport { sheets, counts, truncated })
}

impl Workbook {
    /// 통합 문서 비교: what changed from `self` (the old workbook) to `new`.
    pub fn compare_with(&self, new: &Workbook, opts: &CompareOptions) -> Result<CompareReport> {
        compare_workbooks(self, new, opts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(cells: &[(i32, i32, &str)]) -> Workbook {
        let mut wb = Workbook::new().unwrap();
        for (r, c, v) in cells {
            wb.set_input(0, *r, *c, v).unwrap();
        }
        wb
    }

    #[test]
    fn alignment_finds_inserted_and_deleted_rows() {
        let (p, ok) = align_rows(&[1, 2, 3, 4], &[1, 2, 9, 3, 4]);
        assert!(ok);
        assert_eq!(p, vec![(Some(0), Some(0)), (Some(1), Some(1)), (None, Some(2)), (Some(2), Some(3)), (Some(3), Some(4))]);
        let (p, _) = align_rows(&[1, 2, 3, 4], &[1, 3, 4]);
        assert_eq!(p, vec![(Some(0), Some(0)), (Some(1), None), (Some(2), Some(1)), (Some(3), Some(2))]);
        // A changed row between matches is paired, not deleted and inserted.
        let (p, _) = align_rows(&[1, 2, 3], &[1, 7, 3]);
        assert_eq!(p, vec![(Some(0), Some(0)), (Some(1), Some(1)), (Some(2), Some(2))]);
        let (p, _) = align_rows(&[], &[5]);
        assert_eq!(p, vec![(None, Some(0))]);
    }

    #[test]
    fn identical_books_have_no_differences() {
        let a = book(&[(1, 1, "10"), (2, 1, "=A1*2")]);
        let b = book(&[(1, 1, "10"), (2, 1, "=A1*2")]);
        let r = a.compare_with(&b, &CompareOptions::default()).unwrap();
        assert!(r.is_identical());
        assert_eq!(r.counts.total_cells(), 0);
    }

    #[test]
    fn inserted_row_moves_formulas_without_reporting_them() {
        // Old: header, 3 items, total. New: one item inserted in the middle.
        let old = book(&[
            (1, 1, "item"), (1, 2, "qty"), (1, 3, "x2"),
            (2, 1, "a"), (2, 2, "1"), (2, 3, "=B2*2"),
            (3, 1, "b"), (3, 2, "2"), (3, 3, "=B3*2"),
            (4, 1, "c"), (4, 2, "3"), (4, 3, "=B4*2"),
        ]);
        let mut new = book(&[
            (1, 1, "item"), (1, 2, "qty"), (1, 3, "x2"),
            (2, 1, "a"), (2, 2, "1"), (2, 3, "=B2*2"),
            (3, 1, "b"), (3, 2, "2"), (3, 3, "=B3*2"),
            (4, 1, "c"), (4, 2, "3"), (4, 3, "=B4*2"),
        ]);
        new.insert_rows(0, 3, 1).unwrap();
        new.set_inputs(0, &[(3, 1, "new".into()), (3, 2, "9".into()), (3, 3, "=B3*2".into())]).unwrap();
        new.set_input(0, 5, 2, "30").unwrap(); // c: 3 → 30
        let r = old.compare_with(&new, &CompareOptions::default()).unwrap();
        let s = &r.sheets[0];
        assert_eq!(s.inserted_rows, vec![3]);
        assert!(s.deleted_rows.is_empty());
        // Old rows 1-2 sit at new rows 1-2, old rows 3-4 moved to 4-5.
        assert_eq!(s.row_runs, vec![[1, 1, 2], [3, 4, 2]]);
        let changed: Vec<_> = s.cells.iter().filter(|d| d.kind != DiffKind::Added).collect();
        // Only the edited quantity and the formula that now shows another
        // value; the moved formulas (=B4*2 → =B5*2) are the same formula.
        assert_eq!(changed.len(), 2, "{changed:#?}");
        assert_eq!(changed[0].kind, DiffKind::ValueChanged);
        assert_eq!(changed[0].cell, "B5");
        assert_eq!(changed[0].old.as_ref().unwrap().row, 4);
        assert_eq!(changed[0].impact, Some(1));
        assert_eq!(changed[1].kind, DiffKind::ValueChanged);
        assert_eq!(changed[1].cell, "C5");
        assert_eq!(s.counts.added, 3);
    }

    #[test]
    fn formula_overwritten_by_constant_and_format_changes() {
        let old = book(&[(1, 1, "1"), (1, 2, "=A1+1"), (2, 1, "x")]);
        let mut new = book(&[(1, 1, "1"), (1, 2, "2"), (2, 1, "x")]);
        new.set_style(0, crate::workbook::CellRange { r0: 2, c0: 1, r1: 2, c1: 1 }, "font.b", "true").unwrap();
        let r = old.compare_with(&new, &CompareOptions::default()).unwrap();
        let kinds: Vec<_> = r.sheets[0].cells.iter().map(|d| (d.cell.as_str(), d.kind)).collect();
        assert_eq!(kinds, vec![("B1", DiffKind::FormulaToConstant), ("A2", DiffKind::FormatChanged)]);
        assert_eq!(r.sheets[0].cells[1].format, vec!["font".to_string()]);
        let r = old.compare_with(&new, &CompareOptions { formats: false, ..Default::default() }).unwrap();
        assert_eq!(r.counts.formats, 0);
    }

    #[test]
    fn sheets_matched_by_name() {
        let old = book(&[(1, 1, "1")]);
        let mut new = book(&[(1, 1, "1")]);
        let s = new.add_sheet().unwrap();
        new.set_input(s, 1, 1, "hi").unwrap();
        let r = old.compare_with(&new, &CompareOptions::default()).unwrap();
        assert_eq!(r.sheets.len(), 2);
        assert_eq!(r.sheets[0].status, SheetStatus::Same);
        assert_eq!(r.sheets[1].status, SheetStatus::Added);
        let r = new.compare_with(&old, &CompareOptions::default()).unwrap();
        assert_eq!(r.sheets[1].status, SheetStatus::Removed);
        assert_eq!(r.counts.removed, 1);
    }

    #[test]
    fn diff_cap_keeps_counting() {
        let old = book(&[]);
        let new = book(&[(1, 1, "1"), (2, 1, "2"), (3, 1, "3")]);
        let r = old.compare_with(&new, &CompareOptions { max_diffs: 2, ..Default::default() }).unwrap();
        assert!(r.truncated);
        assert_eq!(r.sheets[0].cells.len(), 2);
        assert_eq!(r.counts.added, 3);
    }
}
