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

/// Distinct values kept per column (the smallest hashes) to tell whether
/// two columns are the same column with some rows changed.
const SKETCH: usize = 128;

/// Two columns whose value sets overlap this much (Jaccard) are lined up.
const SAME_COLUMN: f64 = 0.5;

/// Estimated Jaccard similarity of two sets from their bottom-k sketches
/// (sorted ascending): of the k smallest hashes of the union, the share
/// that both sets hold. Exact when both sets fit in the sketch.
fn similarity(a: &[u64], b: &[u64]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let k = SKETCH.min(a.len().max(b.len())).max(1);
    let full = a.len() < SKETCH && b.len() < SKETCH;
    let (mut i, mut j, mut seen, mut both) = (0, 0, 0, 0);
    while (full || seen < k) && (i < a.len() || j < b.len()) {
        match (a.get(i), b.get(j)) {
            (Some(x), Some(y)) if x == y => {
                both += 1;
                i += 1;
                j += 1;
            }
            (Some(x), Some(y)) if x < y => i += 1,
            (Some(_), None) => i += 1,
            _ => j += 1,
        }
        seen += 1;
    }
    both as f64 / seen as f64
}

#[derive(Debug, Clone)]
pub struct CompareOptions {
    /// Cell differences listed in the report; counts keep going past it.
    pub max_diffs: usize,
    /// Line up inserted and deleted rows before comparing cells.
    pub align_rows: bool,
    /// Line up inserted and deleted columns the same way (before rows).
    pub align_cols: bool,
    /// Compare defined names, data validation and conditional formatting rules.
    pub rules: bool,
    /// Report formatting (number format, font, fill, border, alignment) changes.
    pub formats: bool,
    /// For this many changed input cells, count the formulas in the new
    /// workbook that depend on them (directly or not). 0 turns it off.
    pub impact_cells: usize,
}

impl Default for CompareOptions {
    fn default() -> Self {
        CompareOptions { max_diffs: 10_000, align_rows: true, align_cols: true, rules: true, formats: true, impact_cells: 500 }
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

impl DiffKind {
    pub const ALL: [DiffKind; 7] = [
        DiffKind::Added,
        DiffKind::Removed,
        DiffKind::ValueChanged,
        DiffKind::FormulaChanged,
        DiffKind::FormulaToConstant,
        DiffKind::ConstantToFormula,
        DiffKind::FormatChanged,
    ];

    /// Short Korean label (CLI, report workbook).
    pub fn label(self) -> &'static str {
        match self {
            DiffKind::Added => "추가",
            DiffKind::Removed => "삭제",
            DiffKind::ValueChanged => "값",
            DiffKind::FormulaChanged => "수식",
            DiffKind::FormulaToConstant => "수식→상수",
            DiffKind::ConstantToFormula => "상수→수식",
            DiffKind::FormatChanged => "서식",
        }
    }
}

/// One side of a changed cell.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct CellSide {
    pub row: i32,
    /// The column on this side (differs from `CellDiff::col` when columns
    /// were inserted or deleted).
    pub col: i32,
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
    pub inserted_cols: usize,
    pub deleted_cols: usize,
    /// Defined names, data validation and conditional formatting rules
    /// added, removed or changed.
    pub rules: usize,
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
        self.inserted_cols += o.inserted_cols;
        self.deleted_cols += o.deleted_cols;
        self.rules += o.rules;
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

impl SheetStatus {
    pub fn label(self) -> &'static str {
        match self {
            SheetStatus::Same => "같음",
            SheetStatus::Changed => "바뀜",
            SheetStatus::Added => "새 시트",
            SheetStatus::Removed => "없어진 시트",
        }
    }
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
    /// Columns of the new sheet with no counterpart in the old one.
    pub inserted_cols: Vec<i32>,
    /// Columns of the old sheet with no counterpart in the new one.
    pub deleted_cols: Vec<i32>,
    /// False when the sheet was too large to align and rows were compared
    /// by position.
    pub aligned: bool,
    /// Paired rows as runs `[old_row, new_row, length]`: row `old_row + k`
    /// of the old sheet lines up with `new_row + k` of the new one. Rows
    /// in no run (empty or not) have no counterpart. The side-by-side view
    /// uses it to show matching rows next to each other.
    pub row_runs: Vec<[i32; 3]>,
    /// Paired columns as runs `[old_col, new_col, length]`, like `row_runs`.
    pub col_runs: Vec<[i32; 3]>,
    pub counts: DiffCounts,
    pub cells: Vec<CellDiff>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct CompareReport {
    pub sheets: Vec<SheetDiff>,
    /// Defined names, data validation and conditional formatting changes.
    pub rules: Vec<RuleDiff>,
    pub counts: DiffCounts,
    /// More cell differences than `max_diffs`; `counts` are still complete.
    pub truncated: bool,
}

impl CompareReport {
    pub fn is_identical(&self) -> bool {
        self.sheets.iter().all(|s| s.status == SheetStatus::Same) && self.rules.is_empty()
    }
}

/// Which kind of workbook rule changed.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    /// 이름 정의 (workbook or sheet scope).
    Name,
    /// 데이터 유효성 검사.
    Validation,
    /// 조건부 서식.
    ConditionalFormat,
}

impl RuleKind {
    pub fn label(self) -> &'static str {
        match self {
            RuleKind::Name => "이름",
            RuleKind::Validation => "유효성",
            RuleKind::ConditionalFormat => "조건부 서식",
        }
    }
}

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RuleChange {
    Added,
    Removed,
    Changed,
}

impl RuleChange {
    pub fn label(self) -> &'static str {
        match self {
            RuleChange::Added => "추가",
            RuleChange::Removed => "삭제",
            RuleChange::Changed => "변경",
        }
    }
}

/// One side of a changed rule.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct RuleSide {
    /// The name (for defined names) or the ranges the rule applies to.
    pub range: String,
    /// The rule in short text: the name's formula, or the rule's settings.
    pub rule: String,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct RuleDiff {
    pub kind: RuleKind,
    pub change: RuleChange,
    /// The sheet of a validation or conditional formatting rule, or the
    /// scope of a sheet-level name; `None` for workbook names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub old: Option<RuleSide>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new: Option<RuleSide>,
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
    max_col: i32,
}

impl SheetSnap {
    fn row(&self, r: i32) -> impl Iterator<Item = (&(i32, i32), &Snap)> {
        self.cells.range((r, i32::MIN)..=(r, i32::MAX))
    }

    /// A fingerprint of the row's content (formulas in relative form), so a
    /// row that moved keeps its key. Columns go in as their place in the
    /// column alignment (`colmap`), and columns only one side has are left
    /// out, so an inserted column does not change every row.
    fn row_key(&self, r: i32, colmap: &[Option<usize>]) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for ((_, c), s) in self.row(r).filter(|(_, s)| s.has_content()) {
            let Some(Some(k)) = colmap.get(*c as usize - 1) else {
                continue;
            };
            k.hash(&mut h);
            s.key().hash(&mut h);
        }
        h.finish()
    }

    /// Each column's content: an exact fingerprint (values top to bottom,
    /// row numbers left out) and a sketch of its distinct values, so that a
    /// column still matches when rows were inserted or edited.
    fn col_keys(&self) -> (Vec<u64>, Vec<Vec<u64>>) {
        let mut hs: Vec<std::collections::hash_map::DefaultHasher> = (0..self.max_col).map(|_| Default::default()).collect();
        let mut sets: Vec<BTreeSet<u64>> = vec![BTreeSet::new(); self.max_col as usize];
        for ((_, c), s) in self.cells.iter().filter(|(_, s)| s.has_content()) {
            let i = *c as usize - 1;
            s.key().hash(&mut hs[i]);
            let mut h = std::collections::hash_map::DefaultHasher::new();
            s.key().hash(&mut h);
            let set = &mut sets[i];
            set.insert(h.finish());
            if set.len() > SKETCH {
                set.pop_last();
            }
        }
        (hs.into_iter().map(|h| h.finish()).collect(), sets.into_iter().map(|s| s.into_iter().collect()).collect())
    }
}

fn snapshot(wb: &Workbook, sheet: u32) -> Result<SheetSnap> {
    let model = wb.model();
    let ws = model.workbook.worksheet(sheet)?;
    let mut cells = BTreeMap::new();
    let mut max_row = 0;
    let mut max_col = 0;
    for (row, col, cell) in ws.sheet_data.cells() {
        max_col = max_col.max(col);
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
    Ok(SheetSnap { cells, max_row, max_col })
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
///
/// Middle sections too large for the LCS table are first split at anchor
/// rows (keys that occur exactly once on each side, kept in order: patience
/// diff), and each piece between anchors is aligned on its own. Only a piece
/// that is still too large and has no anchor is paired by position.
pub fn align_rows(old: &[u64], new: &[u64]) -> (Vec<(Option<usize>, Option<usize>)>, bool) {
    let mut out = Vec::with_capacity(old.len().max(new.len()));
    let aligned = align_keys(old, new, 0, 0, 0, &mut out);
    (out, aligned)
}

/// Deepest nesting of anchor splits before a piece is paired by position.
const MAX_ANCHOR_DEPTH: usize = 32;

/// Aligns `old` and `new` (slices starting at `oo` and `no` of the whole
/// sequences) into `out`; false when some piece was paired by position.
fn align_keys(old: &[u64], new: &[u64], oo: usize, no: usize, depth: usize, out: &mut Vec<(Option<usize>, Option<usize>)>) -> bool {
    let (n, m) = (old.len(), new.len());
    let mut p = 0;
    while p < n && p < m && old[p] == new[p] {
        p += 1;
    }
    let mut s = 0;
    while s < n - p && s < m - p && old[n - 1 - s] == new[m - 1 - s] {
        s += 1;
    }
    let (a, b) = (&old[p..n - s], &new[p..m - s]);
    let anchors = if a.len().saturating_mul(b.len()) > MAX_ALIGN_PAIRS && depth < MAX_ANCHOR_DEPTH { unique_anchors(a, b) } else { Vec::new() };
    if anchors.is_empty() {
        let (pairs, aligned) = align_by(n, m, |i, j| old[i] == new[j]);
        out.extend(pairs.into_iter().map(|(i, j)| (i.map(|i| i + oo), j.map(|j| j + no))));
        return aligned;
    }
    for k in 0..p {
        out.push((Some(oo + k), Some(no + k)));
    }
    let mut aligned = true;
    let (mut i, mut j) = (0, 0);
    for &(ai, aj) in &anchors {
        aligned &= align_keys(&a[i..ai], &b[j..aj], oo + p + i, no + p + j, depth + 1, out);
        out.push((Some(oo + p + ai), Some(no + p + aj)));
        i = ai + 1;
        j = aj + 1;
    }
    aligned &= align_keys(&a[i..], &b[j..], oo + p + i, no + p + j, depth + 1, out);
    for k in 0..s {
        out.push((Some(oo + n - s + k), Some(no + m - s + k)));
    }
    aligned
}

/// Keys that occur exactly once in `a` and once in `b`, as (index in `a`,
/// index in `b`) pairs, reduced to the longest run that is increasing on
/// both sides (patience sorting).
fn unique_anchors(a: &[u64], b: &[u64]) -> Vec<(usize, usize)> {
    // key -> (count in a, index in a, count in b, index in b)
    let mut seen: HashMap<u64, (u32, usize, u32, usize)> = HashMap::with_capacity(a.len() + b.len());
    for (i, k) in a.iter().enumerate() {
        let e = seen.entry(*k).or_insert((0, i, 0, 0));
        e.0 += 1;
    }
    for (j, k) in b.iter().enumerate() {
        if let Some(e) = seen.get_mut(k) {
            e.2 += 1;
            e.3 = j;
        }
    }
    // Candidates in the order of `b`; keep the longest increasing run of `a` indices.
    let cand: Vec<(usize, usize)> = b
        .iter()
        .enumerate()
        .filter_map(|(j, k)| seen.get(k).filter(|e| e.0 == 1 && e.2 == 1 && e.3 == j).map(|e| (e.1, j)))
        .collect();
    // tails[l]: index into cand of the smallest tail of an increasing run of length l + 1.
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; cand.len()];
    for (x, &(ai, _)) in cand.iter().enumerate() {
        let l = tails.partition_point(|&t| cand[t].0 < ai);
        if l > 0 {
            prev[x] = Some(tails[l - 1]);
        }
        if l == tails.len() {
            tails.push(x);
        } else {
            tails[l] = x;
        }
    }
    let mut run = Vec::with_capacity(tails.len());
    let mut at = tails.last().copied();
    while let Some(x) = at {
        run.push(cand[x]);
        at = prev[x];
    }
    run.reverse();
    run
}

/// `align_rows` with any match test (`same(old index, new index)`).
fn align_by(n: usize, m: usize, same: impl Fn(usize, usize) -> bool) -> (Vec<(Option<usize>, Option<usize>)>, bool) {
    let mut p = 0;
    while p < n && p < m && same(p, p) {
        p += 1;
    }
    let mut s = 0;
    while s < n - p && s < m - p && same(n - 1 - s, m - 1 - s) {
        s += 1;
    }
    let (alen, blen) = (n - s - p, m - s - p);
    let eq = |i: usize, j: usize| same(p + i, p + j);
    let mut aligned = true;
    // Matched (old, new) pairs inside the middle section.
    let mut matches: Vec<(usize, usize)> = Vec::new();
    if alen > 0 && blen > 0 {
        if alen.saturating_mul(blen) <= MAX_ALIGN_PAIRS {
            let w = blen + 1;
            let mut t = vec![0u32; (alen + 1) * w];
            for i in (0..alen).rev() {
                for j in (0..blen).rev() {
                    t[i * w + j] = if eq(i, j) { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) };
                }
            }
            let (mut i, mut j) = (0, 0);
            while i < alen && j < blen {
                if eq(i, j) {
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
    gap(&mut out, i, alen, j, blen);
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

fn side(s: &Snap, row: i32, col: i32) -> CellSide {
    CellSide { row, col, input: s.input.clone(), value: s.value.display() }
}

/// A cell on one side: row, column and content.
type At<'a> = (i32, i32, &'a Snap);

fn diff_cell(sides: &mut Sides, o: Option<At>, n: Option<At>, formats: bool) -> Option<CellDiff> {
    let oc = o.filter(|(_, _, s)| s.has_content());
    let nc = n.filter(|(_, _, s)| s.has_content());
    let kind = match (oc, nc) {
        (None, None) => None,
        (None, Some(_)) => Some(DiffKind::Added),
        (Some(_), None) => Some(DiffKind::Removed),
        (Some((_, _, a)), Some((_, _, b))) => match (&a.rel, &b.rel) {
            (Some(x), Some(y)) if x != y => Some(DiffKind::FormulaChanged),
            (Some(_), Some(_)) => (!same_value(&a.value, &b.value)).then_some(DiffKind::ValueChanged),
            (Some(_), None) => Some(DiffKind::FormulaToConstant),
            (None, Some(_)) => Some(DiffKind::ConstantToFormula),
            (None, None) => (a.input != b.input || !same_value(&a.value, &b.value)).then_some(DiffKind::ValueChanged),
        },
    };
    let format = if formats {
        let os = o.map(|(_, _, s)| s.style).unwrap_or(0);
        let ns = n.map(|(_, _, s)| s.style).unwrap_or(0);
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
    let (row, col, _) = n.or(o)?;
    Some(CellDiff {
        kind,
        col,
        cell: format!("{}{}", column_name(col), row),
        old: oc.map(|(r, c, s)| side(s, r, c)),
        new: nc.map(|(r, c, s)| side(s, r, c)),
        format,
        impact: None,
    })
}

fn compare_sheet(
    old: &Workbook,
    new: &Workbook,
    os: u32,
    ns: u32,
    name: &str,
    opts: &CompareOptions,
    budget: &mut usize,
    truncated: &mut bool,
) -> Result<SheetDiff> {
    let a = snapshot(old, os)?;
    let b = snapshot(new, ns)?;
    // Columns first: a column's key does not depend on the columns around
    // it, and rows are then keyed by the aligned columns.
    let (col_pairs, cols_aligned) = if opts.align_cols {
        let ((ka, sa), (kb, sb)) = (a.col_keys(), b.col_keys());
        align_by(ka.len(), kb.len(), |i, j| ka[i] == kb[j] || similarity(&sa[i], &sb[j]) >= SAME_COLUMN)
    } else {
        (by_position(a.max_col, b.max_col), true)
    };
    let mut ocol: Vec<Option<usize>> = vec![None; a.max_col as usize];
    let mut ncol: Vec<Option<usize>> = vec![None; b.max_col as usize];
    // Same, but only for columns both sides have (for row keys).
    let mut ocol_both = ocol.clone();
    let mut ncol_both = ncol.clone();
    for (k, (oi, ni)) in col_pairs.iter().enumerate() {
        if let Some(i) = oi {
            ocol[*i] = Some(k);
        }
        if let Some(j) = ni {
            ncol[*j] = Some(k);
        }
        if let (Some(i), Some(j)) = (oi, ni) {
            ocol_both[*i] = Some(k);
            ncol_both[*j] = Some(k);
        }
    }
    let (pairs, rows_aligned) = if opts.align_rows {
        let ka: Vec<u64> = (1..=a.max_row).map(|r| a.row_key(r, &ocol_both)).collect();
        let kb: Vec<u64> = (1..=b.max_row).map(|r| b.row_key(r, &ncol_both)).collect();
        align_rows(&ka, &kb)
    } else {
        (by_position(a.max_row, b.max_row), true)
    };
    let aligned = rows_aligned && cols_aligned;
    let mut sides = Sides { old: &a, new: &b, old_styles: Styles::new(old), new_styles: Styles::new(new) };
    let mut diff = SheetDiff {
        name: name.to_string(),
        status: SheetStatus::Same,
        old_index: Some(os),
        new_index: Some(ns),
        inserted_rows: Vec::new(),
        deleted_rows: Vec::new(),
        inserted_cols: Vec::new(),
        deleted_cols: Vec::new(),
        aligned,
        row_runs: Vec::new(),
        col_runs: Vec::new(),
        counts: DiffCounts::default(),
        cells: Vec::new(),
    };
    for (oi, ni) in &col_pairs {
        let oc = oi.map(|k| k as i32 + 1);
        let nc = ni.map(|k| k as i32 + 1);
        match (oc, nc) {
            (Some(o), Some(n)) => push_run(&mut diff.col_runs, o, n),
            (Some(c), None) if a.cells.iter().any(|((_, cc), s)| *cc == c && s.has_content()) => {
                diff.deleted_cols.push(c);
                diff.counts.deleted_cols += 1;
            }
            (None, Some(c)) if b.cells.iter().any(|((_, cc), s)| *cc == c && s.has_content()) => {
                diff.inserted_cols.push(c);
                diff.counts.inserted_cols += 1;
            }
            _ => {}
        }
    }
    for (oi, ni) in pairs {
        let orow = oi.map(|k| k as i32 + 1);
        let nrow = ni.map(|k| k as i32 + 1);
        if let (Some(o), Some(n)) = (orow, nrow) {
            push_run(&mut diff.row_runs, o, n);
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
        // Places in the column alignment that this row pair has a cell in.
        let places: BTreeSet<usize> = ocells.keys().filter_map(|c| ocol[*c as usize - 1]).chain(ncells.keys().filter_map(|c| ncol[*c as usize - 1])).collect();
        for k in places {
            let (oc, nc) = col_pairs[k];
            let o = orow.zip(oc).and_then(|(r, c)| ocells.get(&(c as i32 + 1)).map(|s| (r, c as i32 + 1, *s)));
            let n = nrow.zip(nc).and_then(|(r, c)| ncells.get(&(c as i32 + 1)).map(|s| (r, c as i32 + 1, *s)));
            // A whole inserted or deleted row is reported once, as a row;
            // its cells are counted but only listed while there is room.
            if let Some(d) = diff_cell(&mut sides, o, n, opts.formats) {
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
    if diff.counts.total_cells() > 0 || diff.counts.inserted_rows + diff.counts.deleted_rows + diff.counts.inserted_cols + diff.counts.deleted_cols > 0 {
        diff.status = SheetStatus::Changed;
    }
    Ok(diff)
}

/// Pairs rows (or columns) by position: `1..=n` with `1..=m`.
fn by_position(n: i32, m: i32) -> Vec<(Option<usize>, Option<usize>)> {
    (0..n.max(m) as usize).map(|k| (((k as i32) < n).then_some(k), ((k as i32) < m).then_some(k))).collect()
}

fn push_run(runs: &mut Vec<[i32; 3]>, o: i32, n: i32) {
    match runs.last_mut() {
        Some(run) if run[0] + run[2] == o && run[1] + run[2] == n => run[2] += 1,
        _ => runs.push([o, n, 1]),
    }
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
        let sd = Some(side(s, *row, *col));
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
        inserted_cols: Vec::new(),
        deleted_cols: Vec::new(),
        aligned: true,
        row_runs: Vec::new(),
        col_runs: Vec::new(),
        counts,
        cells,
    })
}

// ------------------------------------------------------------ rules

/// Renders a rule's settings as short text, leaving out empty and false
/// fields and the ones named in `skip`. Used both to show and to compare.
fn describe(v: &serde_json::Value, skip: &[&str]) -> String {
    use serde_json::Value;
    match v {
        Value::Object(m) => m
            .iter()
            .filter(|(k, _)| !skip.contains(&k.as_str()))
            .filter(|(_, v)| !matches!(v, Value::Null | Value::Bool(false)) && v.as_str() != Some("") && v.as_array().is_none_or(|a| !a.is_empty()))
            .map(|(k, v)| match v {
                Value::Bool(true) => k.clone(),
                Value::String(t) => format!("{k}: {t}"),
                Value::Object(_) => format!("{k}: {{{}}}", describe(v, skip)),
                _ => format!("{k}: {v}"),
            })
            .collect::<Vec<_>>()
            .join(", "),
        Value::String(t) => t.clone(),
        _ => v.to_string(),
    }
}

/// A conditional formatting rule with its `dxf_id` replaced by the format
/// itself (ids differ between files even for the same format).
fn cf_text(wb: &Workbook, rule: &ironcalc_base::cf_types::CfRule) -> String {
    let mut v = serde_json::to_value(rule).unwrap_or_default();
    if let Some(m) = v.as_object_mut() {
        if let Some(id) = m.remove("dxf_id").and_then(|d| d.as_u64()) {
            let dxf = wb.model().workbook.styles.dxfs.get(id as usize).cloned().unwrap_or_default();
            m.insert("format".into(), serde_json::to_value(dxf).unwrap_or_default());
        }
    }
    describe(&v, &[])
}

/// Pairs the rules of one kind: identical rules drop out, then rules on the
/// same range (or the same name) are changed, then the same rule on another
/// range is changed (moved); the rest were added or removed.
fn match_rules(kind: RuleKind, sheet: Option<&str>, old: Vec<RuleSide>, new: Vec<RuleSide>, out: &mut Vec<RuleDiff>) -> usize {
    let mut old: Vec<Option<RuleSide>> = old.into_iter().map(Some).collect();
    let mut new: Vec<Option<RuleSide>> = new.into_iter().map(Some).collect();
    let before = out.len();
    let mut push = |o: Option<RuleSide>, n: Option<RuleSide>| {
        let change = match (&o, &n) {
            (Some(_), Some(_)) => RuleChange::Changed,
            (None, _) => RuleChange::Added,
            _ => RuleChange::Removed,
        };
        out.push(RuleDiff { kind, change, sheet: sheet.map(str::to_string), old: o, new: n });
    };
    type Same = fn(&RuleSide, &RuleSide) -> bool;
    let passes: [(Same, bool); 3] = [
        (|a, b| a.range.to_uppercase() == b.range.to_uppercase() && a.rule == b.rule, false),
        (|a, b| a.range.to_uppercase() == b.range.to_uppercase(), true),
        (|a, b| a.rule == b.rule, true),
    ];
    for (same, report) in passes {
        for o in old.iter_mut() {
            let Some(a) = o.as_ref() else { continue };
            if let Some(n) = new.iter_mut().find(|n| n.as_ref().is_some_and(|b| same(a, b))) {
                let (a, b) = (o.take(), n.take());
                if report {
                    push(a, b);
                }
            }
        }
    }
    for o in old.into_iter().flatten() {
        push(Some(o), None);
    }
    for n in new.into_iter().flatten() {
        push(None, Some(n));
    }
    out.len() - before
}

fn sheet_rules(wb: &Workbook, sheet: u32) -> Result<(Vec<RuleSide>, Vec<RuleSide>)> {
    let validations = wb
        .validations(sheet)
        .iter()
        .map(|v| RuleSide { range: v.range.clone(), rule: describe(&serde_json::to_value(v).unwrap_or_default(), &["sheet", "range"]) })
        .collect();
    let cfs = wb.conditional_formats(sheet)?.iter().map(|c| RuleSide { range: c.range.clone(), rule: cf_text(wb, &c.cf_rule) }).collect();
    Ok((validations, cfs))
}

fn names(wb: &Workbook) -> Vec<(Option<String>, RuleSide)> {
    let sheets = wb.sheet_names();
    wb.names().into_iter().map(|n| (n.scope.and_then(|i| sheets.get(i as usize).cloned()), RuleSide { range: n.name, rule: n.formula })).collect()
}

/// Defined names, matched by name and scope (sheet name, ignoring case).
fn compare_names(old: &Workbook, new: &Workbook, out: &mut Vec<RuleDiff>) -> usize {
    let (a, b) = (names(old), names(new));
    let scopes: BTreeSet<Option<String>> = a.iter().chain(b.iter()).map(|(s, _)| s.as_ref().map(|t| t.to_lowercase())).collect();
    let mut count = 0;
    for scope in scopes {
        let pick = |v: &[(Option<String>, RuleSide)]| -> (Option<String>, Vec<RuleSide>) {
            let mine: Vec<_> = v.iter().filter(|(s, _)| s.as_ref().map(|t| t.to_lowercase()) == scope).collect();
            (mine.first().and_then(|(s, _)| s.clone()), mine.into_iter().map(|(_, r)| r.clone()).collect())
        };
        let (os, ol) = pick(&a);
        let (ns, nl) = pick(&b);
        // Only same-name pairs count as changed: a renamed name is removed and added.
        let before = out.len();
        let mut rest = Vec::new();
        match_rules(RuleKind::Name, ns.or(os).as_deref(), ol, nl, &mut rest);
        for d in rest {
            match (&d.old, &d.new) {
                (Some(o), Some(n)) if o.range.to_uppercase() != n.range.to_uppercase() => {
                    out.push(RuleDiff { change: RuleChange::Removed, new: None, ..d.clone() });
                    out.push(RuleDiff { change: RuleChange::Added, old: None, ..d });
                }
                _ => out.push(d),
            }
        }
        count += out.len() - before;
    }
    count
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
    let mut rules = Vec::new();
    for (ni, name) in new_names.iter().enumerate() {
        let d = match find(&old_names, name) {
            Some(oi) => {
                let mut d = compare_sheet(old, new, oi as u32, ni as u32, name, opts, &mut budget, &mut truncated)?;
                if opts.rules {
                    let (ov, oc) = sheet_rules(old, oi as u32)?;
                    let (nv, nc) = sheet_rules(new, ni as u32)?;
                    d.counts.rules += match_rules(RuleKind::Validation, Some(name), ov, nv, &mut rules);
                    d.counts.rules += match_rules(RuleKind::ConditionalFormat, Some(name), oc, nc, &mut rules);
                    if d.counts.rules > 0 {
                        d.status = SheetStatus::Changed;
                    }
                }
                d
            }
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
                let input_changed = !n.input.starts_with('=') && matches!(d.kind, DiffKind::Added | DiffKind::ValueChanged | DiffKind::FormulaToConstant);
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
    if opts.rules {
        counts.rules += compare_names(old, new, &mut rules);
    }
    Ok(CompareReport { sheets, rules, counts, truncated })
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
    fn large_sheets_are_aligned_at_unique_rows() {
        // 3,000 × 3,000 rows is past the LCS limit: anchors split it.
        let old: Vec<u64> = (0..3000).collect();
        let mut new = old.clone();
        new.insert(10, 90_001);
        new.remove(2501); // old row 2500
        new[1500] = 90_002; // changed in place (old row 1499)
        // Repeated keys (empty-looking rows) between anchors.
        let mut old2 = old.clone();
        let mut new2 = new.clone();
        old2.extend([7_000_000; 5]);
        new2.extend([7_000_000; 5]);
        for (o, n) in [(&old, &new), (&old2, &new2)] {
            let (p, ok) = align_rows(o, n);
            assert!(ok);
            assert_eq!(p.iter().filter(|(i, j)| i.is_some() && j.is_none()).map(|(i, _)| i.unwrap()).collect::<Vec<_>>(), vec![2500]);
            assert_eq!(p.iter().filter(|(i, j)| i.is_none() && j.is_some()).map(|(_, j)| j.unwrap()).collect::<Vec<_>>(), vec![10]);
            assert!(p.contains(&(Some(1499), Some(1500))));
            // Every row of each side appears once, in order.
            let olds: Vec<usize> = p.iter().filter_map(|x| x.0).collect();
            let news: Vec<usize> = p.iter().filter_map(|x| x.1).collect();
            assert_eq!(olds, (0..o.len()).collect::<Vec<_>>());
            assert_eq!(news, (0..n.len()).collect::<Vec<_>>());
        }
        // No unique keys at all: still paired by position and flagged.
        let (p, ok) = align_rows(&[1; 2500].iter().chain(&[2; 2500]).copied().collect::<Vec<_>>(), &[2; 2500].iter().chain(&[1; 2500]).copied().collect::<Vec<_>>());
        assert!(!ok);
        assert_eq!(p.len(), 5000);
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
            (1, 1, "item"),
            (1, 2, "qty"),
            (1, 3, "x2"),
            (2, 1, "a"),
            (2, 2, "1"),
            (2, 3, "=B2*2"),
            (3, 1, "b"),
            (3, 2, "2"),
            (3, 3, "=B3*2"),
            (4, 1, "c"),
            (4, 2, "3"),
            (4, 3, "=B4*2"),
        ]);
        let mut new = book(&[
            (1, 1, "item"),
            (1, 2, "qty"),
            (1, 3, "x2"),
            (2, 1, "a"),
            (2, 2, "1"),
            (2, 3, "=B2*2"),
            (3, 1, "b"),
            (3, 2, "2"),
            (3, 3, "=B3*2"),
            (4, 1, "c"),
            (4, 2, "3"),
            (4, 3, "=B4*2"),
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

    #[test]
    fn inserted_column_is_lined_up() {
        let cells = [(1, 1, "item"), (1, 2, "qty"), (1, 3, "x2"), (2, 1, "a"), (2, 2, "1"), (2, 3, "=B2*2"), (3, 1, "b"), (3, 2, "2"), (3, 3, "=B3*2")];
        let old = book(&cells);
        let mut new = book(&cells);
        new.insert_columns(0, 2, 1).unwrap();
        new.set_inputs(0, &[(1, 2, "note".into()), (2, 2, "x".into())]).unwrap();
        new.set_input(0, 3, 3, "20").unwrap(); // b: 2 → 20 (old B3, new C3)
        let r = old.compare_with(&new, &CompareOptions::default()).unwrap();
        let s = &r.sheets[0];
        assert_eq!(s.inserted_cols, vec![2]);
        assert!(s.deleted_cols.is_empty());
        assert_eq!(s.col_runs, vec![[1, 1, 1], [2, 3, 2]]);
        assert!(s.inserted_rows.is_empty() && s.deleted_rows.is_empty());
        // Only the new column's cells, the changed constant and the value of
        // the formula that reads it (the formula itself is the same).
        assert_eq!(s.counts.added, 2);
        assert_eq!(s.counts.values, 2, "{:?}", s.cells);
        assert_eq!(s.counts.formulas, 0, "{:?}", s.cells);
        let cells: Vec<&str> = s.cells.iter().filter(|d| d.kind == DiffKind::ValueChanged).map(|d| d.cell.as_str()).collect();
        assert_eq!(cells, vec!["C3", "D3"]);
        let v = s.cells.iter().find(|d| d.cell == "C3").unwrap();
        assert_eq!(v.cell, "C3");
        assert_eq!(v.old.as_ref().unwrap().col, 2);
        assert_eq!(v.new.as_ref().unwrap().col, 3);
        // Without alignment every shifted cell differs.
        let opts = CompareOptions { align_cols: false, ..CompareOptions::default() };
        let r = old.compare_with(&new, &opts).unwrap();
        assert!(r.sheets[0].counts.total_cells() > 3);
        // By position, only the extra last column has no counterpart.
        assert_eq!(r.sheets[0].inserted_cols, vec![4]);
    }

    #[test]
    fn deleted_column_and_inserted_row_together() {
        let cells = [
            (1, 1, "k"),
            (1, 2, "drop"),
            (1, 3, "v"),
            (2, 1, "a"),
            (2, 2, "z"),
            (2, 3, "1"),
            (3, 1, "b"),
            (3, 2, "z"),
            (3, 3, "2"),
            (4, 1, "c"),
            (4, 2, "z"),
            (4, 3, "3"),
        ];
        let old = book(&cells);
        let mut new = book(&cells);
        new.delete_columns(0, 2, 1).unwrap();
        new.insert_rows(0, 3, 1).unwrap();
        new.set_inputs(0, &[(3, 1, "new".into()), (3, 2, "9".into())]).unwrap();
        let r = old.compare_with(&new, &CompareOptions::default()).unwrap();
        let s = &r.sheets[0];
        assert_eq!(s.deleted_cols, vec![2]);
        assert_eq!(s.inserted_rows, vec![3]);
        assert_eq!(s.counts.values + s.counts.formulas, 0, "{:?}", s.cells);
        assert_eq!(s.counts.added, 2);
        assert_eq!(s.counts.removed, 4);
    }

    #[test]
    fn rules_are_compared() {
        use crate::datatools::{ErrorStyle, Validation, ValidationKind, ValidationOp};
        use crate::objects::CfRuleInput;
        use crate::workbook::CellRange;
        let v = Validation {
            sheet: 0,
            range: String::new(),
            kind: ValidationKind::WholeNumber,
            op: ValidationOp::Between,
            formula1: "1".into(),
            formula2: "10".into(),
            allow_blank: true,
            in_cell_dropdown: true,
            show_input: false,
            input_title: String::new(),
            input_message: String::new(),
            show_error: true,
            error_style: ErrorStyle::Stop,
            error_title: String::new(),
            error_message: String::new(),
        };
        let cf = |color: &str| -> CfRuleInput {
            serde_json::from_str(&format!(
                r##"{{"type":"CellIs","operator":"GreaterThan","formula":"60","formula2":null,"format":{{"font":null,"fill":{{"color":"{color}"}},"border":null,"num_fmt":null,"alignment":null}},"stop_if_true":false}}"##
            ))
            .unwrap()
        };
        let mut old = book(&[(1, 1, "1")]);
        let mut new = book(&[(1, 1, "1")]);
        for (wb, max, color) in [(&mut old, "10", "#FFC7CE"), (&mut new, "20", "#C6EFCE")] {
            wb.add_name("Rate", None, "=Sheet1!$A$1").unwrap();
            wb.set_validation(0, CellRange { r0: 1, c0: 2, r1: 5, c1: 2 }, Validation { formula2: max.into(), ..v.clone() }).unwrap();
            wb.add_conditional_format(0, CellRange { r0: 1, c0: 3, r1: 5, c1: 3 }, cf(color)).unwrap();
        }
        // Same format in both, added in a different order: no difference.
        old.add_conditional_format(0, CellRange { r0: 1, c0: 4, r1: 5, c1: 4 }, cf("#FFEB9C")).unwrap();
        new.add_conditional_format(0, CellRange { r0: 1, c0: 4, r1: 5, c1: 4 }, cf("#FFEB9C")).unwrap();
        old.add_name("Old", None, "=1").unwrap();
        new.add_name("Fresh", None, "=2").unwrap();
        let r = old.compare_with(&new, &CompareOptions::default()).unwrap();
        let kinds: Vec<(RuleKind, RuleChange)> = r.rules.iter().map(|d| (d.kind, d.change)).collect();
        assert_eq!(
            kinds,
            vec![
                (RuleKind::Validation, RuleChange::Changed),
                (RuleKind::ConditionalFormat, RuleChange::Changed),
                (RuleKind::Name, RuleChange::Removed),
                (RuleKind::Name, RuleChange::Added),
            ],
            "{:#?}",
            r.rules
        );
        let val = &r.rules[0];
        assert_eq!(val.sheet.as_deref(), Some("Sheet1"));
        assert!(val.old.as_ref().unwrap().rule.contains("formula2: 10"), "{:?}", val.old);
        assert!(val.new.as_ref().unwrap().rule.contains("formula2: 20"));
        assert!(r.rules[1].new.as_ref().unwrap().rule.contains("C6EFCE"), "{:?}", r.rules[1]);
        assert_eq!(r.sheets[0].status, SheetStatus::Changed);
        assert_eq!(r.sheets[0].counts.rules, 2);
        assert_eq!(r.counts.rules, 4);
        assert!(!r.is_identical());
        let off = CompareOptions { rules: false, ..CompareOptions::default() };
        let r = old.compare_with(&new, &off).unwrap();
        assert!(r.rules.is_empty() && r.is_identical());
    }

    #[test]
    fn column_similarity() {
        assert_eq!(similarity(&[1, 2, 3, 4], &[1, 2, 3, 4, 5]), 0.8);
        assert_eq!(similarity(&[1, 2], &[3, 4]), 0.0);
        assert_eq!(similarity(&[], &[]), 1.0);
        let a: Vec<u64> = (0..SKETCH as u64).collect();
        let b: Vec<u64> = (0..SKETCH as u64).map(|x| x * 2).collect();
        let s = similarity(&a, &b);
        assert!(s > 0.2 && s < 0.6, "{s}");
    }

    #[test]
    fn moved_rule_is_one_change() {
        let mut out = Vec::new();
        let side = |range: &str, rule: &str| RuleSide { range: range.into(), rule: rule.into() };
        let n = match_rules(RuleKind::Validation, Some("S"), vec![side("A1:A5", "x"), side("B1", "y")], vec![side("A1:A6", "x"), side("b1", "y")], &mut out);
        assert_eq!(n, 1);
        assert_eq!(out[0].change, RuleChange::Changed);
        assert_eq!(out[0].new.as_ref().unwrap().range, "A1:A6");
    }
}
