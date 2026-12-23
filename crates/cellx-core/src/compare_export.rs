//! 차이 보고서 내보내기: a comparison (`compare::CompareReport`) written out
//! as xlsx — a report workbook (summary and one list sheet per changed sheet,
//! like Spreadsheet Compare's 'Export Results'), and a colored copy of the new
//! workbook with every changed cell filled by kind and a memo holding what the
//! cell was before. Design: `docs/design/workbook-compare.md` 5.3.

use std::collections::{HashMap, HashSet};

use ironcalc_base::types::{Color, Comment, Style};

use crate::compare::{CompareReport, DiffKind, RuleDiff, RuleSide, SheetDiff, SheetStatus};
use crate::error::{CellxError, Result};
use crate::refs::column_name;
use crate::workbook::Workbook;

/// Fill color of each kind of change, in the report and the colored copy
/// (Excel's light 'good/bad/neutral' fills; the same hues as the compare
/// dialog: added green, removed red, value yellow, formula blue, format purple).
pub fn kind_color(kind: DiffKind) -> &'static str {
    match kind {
        DiffKind::Added => "#C6EFCE",
        DiffKind::Removed => "#FFC7CE",
        DiffKind::ValueChanged => "#FFEB9C",
        DiffKind::FormulaChanged => "#BDD7EE",
        DiffKind::FormulaToConstant => "#F8CBAD",
        DiffKind::ConstantToFormula => "#DDEBF7",
        DiffKind::FormatChanged => "#E4DFEC",
    }
}

const HEADER_FILL: &str = "#D9E1F2";
const TAB_CHANGED: &str = "#ED7D31";
const TAB_ADDED: &str = "#70AD47";
/// Memo author of the colored copy's notes.
pub const NOTE_AUTHOR: &str = "CellX 비교";

/// Row (or column) numbers as ranges: `3-5, 9, 11-12`.
pub fn runs_text(rows: &[i32]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let mut j = i;
        while j + 1 < rows.len() && rows[j + 1] == rows[j] + 1 {
            j += 1;
        }
        parts.push(if i == j { rows[i].to_string() } else { format!("{}-{}", rows[i], rows[j]) });
        i = j + 1;
    }
    parts.join(", ")
}

fn cols_text(cols: &[i32]) -> String {
    cols.iter().map(|c| column_name(*c)).collect::<Vec<_>>().join(", ")
}

/// Where an old row (or column) sits in the new sheet, from paired runs.
fn map_run(runs: &[[i32; 3]], old: i32) -> Option<i32> {
    runs.iter().find(|r| old >= r[0] && old < r[0] + r[2]).map(|r| r[1] + old - r[0])
}

/// A sheet name Excel accepts (no `[]:*?/\`, at most 31 characters, not
/// empty), unique (ignoring case) among `used`.
fn sheet_name(want: &str, used: &mut HashSet<String>) -> String {
    let clean: String = want.chars().map(|c| if "[]:*?/\\".contains(c) { '_' } else { c }).collect();
    let clean = clean.trim_matches('\'').trim();
    let base: String = if clean.is_empty() { "시트".into() } else { clean.chars().take(31).collect() };
    let mut name = base.clone();
    let mut k = 2;
    while used.contains(&name.to_lowercase()) {
        let suffix = format!(" ({k})");
        name = format!("{}{suffix}", base.chars().take(31 - suffix.chars().count()).collect::<String>());
        k += 1;
    }
    used.insert(name.to_lowercase());
    name
}

/// Cell writes and styles straight on the model: a report has tens of
/// thousands of cells, and none of them are formulas or need undo.
struct Sheet<'a> {
    wb: &'a mut Workbook,
    sheet: u32,
    styles: HashMap<(i32, &'static str, bool), i32>,
}

impl<'a> Sheet<'a> {
    fn text(&mut self, row: i32, col: i32, text: &str) -> Result<()> {
        if !text.is_empty() {
            self.wb.model_mut().update_cell_with_text(self.sheet, row, col, text)?;
        }
        Ok(())
    }

    /// A cell's input or value as it was: plain numbers as numbers, the
    /// rest (formulas too) as text.
    fn shown(&mut self, row: i32, col: i32, text: &str) -> Result<()> {
        match text.parse::<f64>() {
            Ok(n) if n.is_finite() && n.to_string() == text => self.number(row, col, n),
            _ => self.text(row, col, text),
        }
    }

    fn number(&mut self, row: i32, col: i32, n: f64) -> Result<()> {
        self.wb.model_mut().update_cell_with_number(self.sheet, row, col, n)?;
        Ok(())
    }

    fn count(&mut self, row: i32, col: i32, n: usize) -> Result<()> {
        if n > 0 {
            self.number(row, col, n as f64)?;
        }
        Ok(())
    }

    /// Fills a cell (`fill` may be empty) and makes it bold or not.
    fn style(&mut self, row: i32, col: i32, fill: &'static str, bold: bool) -> Result<()> {
        paint(self.wb, &mut self.styles, self.sheet, row, col, fill, bold)
    }

    fn header(&mut self, row: i32, labels: &[&str]) -> Result<()> {
        for (i, l) in labels.iter().enumerate() {
            self.text(row, i as i32 + 1, l)?;
            self.style(row, i as i32 + 1, HEADER_FILL, true)?;
        }
        Ok(())
    }
}

/// Sets a cell's fill (and bold, when asked) on top of its own style,
/// reusing the style index made for the same (old style, fill) before.
fn paint(wb: &mut Workbook, cache: &mut HashMap<(i32, &'static str, bool), i32>, sheet: u32, row: i32, col: i32, fill: &'static str, bold: bool) -> Result<()> {
    let model = wb.model_mut();
    let old = model.get_cell_style_index(sheet, row, col)?;
    if let Some(&idx) = cache.get(&(old, fill, bold)) {
        return Ok(model.workbook.worksheet_mut(sheet)?.set_cell_style(row, col, idx)?);
    }
    let mut style: Style = model.workbook.styles.get_style(old)?;
    if !fill.is_empty() {
        style.fill.color = Color::from_param(fill)?;
    }
    style.font.b |= bold;
    model.set_cell_style(sheet, row, col, &style)?;
    let idx = model.get_cell_style_index(sheet, row, col)?;
    cache.insert((old, fill, bold), idx);
    Ok(())
}

/// What a report workbook holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReportStats {
    /// List sheets (one per sheet with differences).
    pub list_sheets: usize,
    /// Cell difference rows written over all list sheets.
    pub rows: usize,
}

fn side_parts(s: Option<&crate::compare::CellSide>) -> (String, String, String) {
    match s {
        Some(s) => (format!("{}{}", column_name(s.col), s.row), s.input.clone(), s.value.clone()),
        None => Default::default(),
    }
}

fn write_list(sh: &mut Sheet, d: &SheetDiff) -> Result<usize> {
    sh.header(1, &["셀", "종류", "이전 셀", "이전 입력", "이전 값", "새 셀", "새 입력", "새 값", "서식", "영향 수식"])?;
    let mut row = 1;
    for c in &d.cells {
        row += 1;
        let (oc, oi, ov) = side_parts(c.old.as_ref());
        let (nc, ni, nv) = side_parts(c.new.as_ref());
        sh.text(row, 1, &c.cell)?;
        sh.text(row, 2, c.kind.label())?;
        sh.style(row, 2, kind_color(c.kind), false)?;
        for (k, t) in [oc, oi, ov, nc, ni, nv].iter().enumerate() {
            sh.shown(row, 3 + k as i32, t)?;
        }
        sh.text(row, 9, &c.format.join(", "))?;
        if let Some(n) = c.impact.filter(|n| *n > 0) {
            sh.number(row, 10, n as f64)?;
        }
    }
    Ok((row - 1) as usize)
}

fn write_rules(sh: &mut Sheet, rules: &[RuleDiff]) -> Result<()> {
    sh.header(1, &["종류", "변경", "시트", "이전 범위", "이전 규칙", "새 범위", "새 규칙"])?;
    let parts = |s: &Option<RuleSide>| s.as_ref().map(|s| (s.range.clone(), s.rule.clone())).unwrap_or_default();
    for (i, r) in rules.iter().enumerate() {
        let row = i as i32 + 2;
        let (or, ou) = parts(&r.old);
        let (nr, nu) = parts(&r.new);
        sh.text(row, 1, r.kind.label())?;
        sh.text(row, 2, r.change.label())?;
        sh.text(row, 3, r.sheet.as_deref().unwrap_or("(통합 문서)"))?;
        for (k, t) in [or, ou, nr, nu].iter().enumerate() {
            sh.text(row, 4 + k as i32, t)?;
        }
    }
    Ok(())
}

/// The report workbook: a '요약' sheet (per-sheet counts, inserted and
/// deleted rows and columns, color legend), one list sheet per sheet with
/// differences (cell, kind, old and new input and value, format parts,
/// impact) and a '규칙' sheet when names or rules changed. `old_label` and
/// `new_label` name the compared files.
pub fn report_workbook(report: &CompareReport, old_label: &str, new_label: &str) -> Result<(Workbook, ReportStats)> {
    let mut wb = Workbook::new()?;
    let mut used = HashSet::new();
    let summary = sheet_name("요약", &mut used);
    wb.rename_sheet(0, &summary)?;
    let changed: Vec<&SheetDiff> = report.sheets.iter().filter(|s| s.status != SheetStatus::Same).collect();
    let rules_name = (!report.rules.is_empty()).then(|| sheet_name("규칙", &mut used));
    let mut stats = ReportStats::default();
    let mut list_names = Vec::new();
    for d in &changed {
        let name = sheet_name(&d.name, &mut used);
        let idx = wb.add_sheet()?;
        wb.rename_sheet(idx, &name)?;
        let mut sh = Sheet { wb: &mut wb, sheet: idx, styles: HashMap::new() };
        stats.rows += write_list(&mut sh, d)?;
        stats.list_sheets += 1;
        wb.set_frozen(idx, 1, 0)?;
        wb.set_column_width(idx, 1, 3, 70.0)?;
        wb.set_column_width(idx, 4, 5, 160.0)?;
        wb.set_column_width(idx, 6, 6, 70.0)?;
        wb.set_column_width(idx, 7, 8, 160.0)?;
        wb.set_column_width(idx, 9, 9, 120.0)?;
        list_names.push(name);
    }
    if let Some(name) = &rules_name {
        let idx = wb.add_sheet()?;
        wb.rename_sheet(idx, name)?;
        write_rules(&mut Sheet { wb: &mut wb, sheet: idx, styles: HashMap::new() }, &report.rules)?;
        wb.set_frozen(idx, 1, 0)?;
        wb.set_column_width(idx, 4, 7, 200.0)?;
    }

    let mut sh = Sheet { wb: &mut wb, sheet: 0, styles: HashMap::new() };
    sh.text(1, 1, "통합 문서 비교 보고서")?;
    sh.style(1, 1, "", true)?;
    sh.text(2, 1, "이전")?;
    sh.text(2, 2, old_label)?;
    sh.text(3, 1, "새")?;
    sh.text(3, 2, new_label)?;
    let mut row = 5;
    sh.header(
        row,
        &["시트", "상태", "셀 차이", "추가", "삭제", "값", "수식", "수식→상수", "상수→수식", "서식", "삽입 행", "삭제 행", "삽입 열", "삭제 열", "목록 시트"],
    )?;
    let mut lists = list_names.iter();
    for d in &report.sheets {
        row += 1;
        let c = &d.counts;
        sh.text(row, 1, &d.name)?;
        sh.text(row, 2, d.status.label())?;
        for (k, n) in [
            c.total_cells(),
            c.added,
            c.removed,
            c.values,
            c.formulas,
            c.formula_to_constant,
            c.constant_to_formula,
            c.formats,
            c.inserted_rows,
            c.deleted_rows,
            c.inserted_cols,
            c.deleted_cols,
        ]
        .into_iter()
        .enumerate()
        {
            sh.count(row, 3 + k as i32, n)?;
        }
        if d.status != SheetStatus::Same {
            if let Some(l) = lists.next() {
                sh.text(row, 15, l)?;
            }
        }
    }
    row += 1;
    let c = &report.counts;
    sh.text(row, 1, "합계")?;
    for (k, n) in [
        c.total_cells(),
        c.added,
        c.removed,
        c.values,
        c.formulas,
        c.formula_to_constant,
        c.constant_to_formula,
        c.formats,
        c.inserted_rows,
        c.deleted_rows,
        c.inserted_cols,
        c.deleted_cols,
    ]
    .into_iter()
    .enumerate()
    {
        sh.number(row, 3 + k as i32, n as f64)?;
    }
    for col in 1..=15 {
        sh.style(row, col, "", true)?;
    }
    row += 2;
    if let Some(name) = &rules_name {
        sh.text(row, 1, "이름·유효성·조건부 서식 규칙 차이")?;
        sh.number(row, 3, c.rules as f64)?;
        sh.text(row, 15, name)?;
        row += 2;
    }
    if report.truncated {
        sh.text(row, 1, &format!("목록은 상한({}개)까지만 적었습니다. 개수는 모든 차이를 센 값입니다.", stats.rows))?;
        row += 2;
    }
    for d in report.sheets.iter().filter(|d| !d.aligned) {
        sh.text(row, 1, &format!("'{}' 시트는 행·열을 맞추지 못해 같은 위치끼리 비교했습니다.", d.name))?;
        row += 1;
    }
    let moved: Vec<&SheetDiff> = report
        .sheets
        .iter()
        .filter(|d| !(d.inserted_rows.is_empty() && d.deleted_rows.is_empty() && d.inserted_cols.is_empty() && d.deleted_cols.is_empty()))
        .collect();
    if !moved.is_empty() {
        row += 1;
        sh.header(row, &["시트", "삽입된 행(새 문서)", "삭제된 행(이전 문서)", "삽입된 열(새 문서)", "삭제된 열(이전 문서)"])?;
        for d in moved {
            row += 1;
            sh.text(row, 1, &d.name)?;
            sh.shown(row, 2, &runs_text(&d.inserted_rows))?;
            sh.shown(row, 3, &runs_text(&d.deleted_rows))?;
            sh.text(row, 4, &cols_text(&d.inserted_cols))?;
            sh.text(row, 5, &cols_text(&d.deleted_cols))?;
        }
    }
    row += 2;
    sh.text(row, 1, "색 구분 (목록의 '종류'와 색칠한 사본)")?;
    sh.style(row, 1, "", true)?;
    for k in DiffKind::ALL {
        row += 1;
        sh.text(row, 1, k.label())?;
        sh.style(row, 1, kind_color(k), false)?;
    }
    wb.set_column_width(0, 1, 1, 180.0)?;
    wb.set_column_width(0, 2, 2, 90.0)?;
    wb.set_column_width(0, 15, 15, 120.0)?;
    Ok((wb, stats))
}

/// What `mark_differences` changed in the copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MarkStats {
    /// Cells filled with their kind's color.
    pub cells: usize,
    /// Memos added (or extended) with the old content.
    pub notes: usize,
    /// Sheets given a tab color.
    pub sheets: usize,
    /// Removed cells with no place in the new sheet (deleted rows or columns).
    pub unplaced: usize,
}

fn note_text(d: &crate::compare::CellDiff) -> Option<String> {
    let shown = |s: &crate::compare::CellSide| {
        if s.input.starts_with('=') && s.input != s.value {
            format!("{} (값 {})", s.input, s.value)
        } else {
            s.input.clone()
        }
    };
    let text = match d.kind {
        DiffKind::Added => return None,
        DiffKind::FormatChanged => format!("서식 바뀜: {}", d.format.join(", ")),
        _ => {
            let old = d.old.as_ref().map(shown).unwrap_or_default();
            let mut t = format!("{}: 이전 {old}", d.kind.label());
            if let Some(o) = &d.old {
                if (o.row, o.col) != d.new.as_ref().map_or((0, 0), |n| (n.row, n.col)) && d.new.is_some() {
                    t.push_str(&format!(" [이전 {}{}]", column_name(o.col), o.row));
                }
            }
            if !d.format.is_empty() {
                t.push_str(&format!("; 서식: {}", d.format.join(", ")));
            }
            t
        }
    };
    Some(text)
}

impl Workbook {
    /// Colors the differences of `report` in this workbook, which must be
    /// the *new* workbook of that comparison (or a fresh copy of its file):
    /// each listed cell gets its kind's fill (`kind_color`), changed sheets
    /// an orange tab and added sheets a green one. With `notes`, a memo on
    /// each changed cell holds the old content (appended to a memo already
    /// there). Removed cells are colored where their row and column still
    /// exist; only listed differences (`max_diffs`) are colored. Not undoable:
    /// meant for a copy that is saved and dropped.
    pub fn mark_differences(&mut self, report: &CompareReport, notes: bool) -> Result<MarkStats> {
        let names = self.sheet_names();
        let mut stats = MarkStats::default();
        let mut cache = HashMap::new();
        for d in &report.sheets {
            let Some(sheet) = d.new_index else { continue };
            if d.status == SheetStatus::Same {
                continue;
            }
            if !names.get(sheet as usize).is_some_and(|n| n.eq_ignore_ascii_case(&d.name)) {
                return Err(CellxError::Calc(format!("비교한 새 통합 문서가 아닙니다: '{}' 시트가 {}번째에 없습니다", d.name, sheet + 1)));
            }
            let tab = if d.status == SheetStatus::Added { TAB_ADDED } else { TAB_CHANGED };
            self.model_mut().workbook.worksheet_mut(sheet)?.color = Color::from_param(tab)?;
            stats.sheets += 1;
            let mut memo: Vec<(i32, i32, String)> = Vec::new();
            for c in &d.cells {
                let at = match (&c.new, &c.old) {
                    (Some(n), _) => Some((n.row, n.col)),
                    (None, Some(o)) => map_run(&d.row_runs, o.row).zip(map_run(&d.col_runs, o.col)),
                    (None, None) => None,
                };
                let Some((row, col)) = at else {
                    stats.unplaced += 1;
                    continue;
                };
                paint(self, &mut cache, sheet, row, col, kind_color(c.kind), false)?;
                stats.cells += 1;
                if notes {
                    if let Some(t) = note_text(c) {
                        match self.thread_at(sheet, row, col) {
                            Some(thread) => {
                                self.push_reply(thread, NOTE_AUTHOR, &t);
                                stats.notes += 1;
                            }
                            None => memo.push((row, col, t)),
                        }
                    }
                }
            }
            if memo.is_empty() {
                continue;
            }
            let ws = self.model_mut().workbook.worksheet_mut(sheet)?;
            let mut at: HashMap<String, usize> = ws.comments.iter().enumerate().map(|(i, c)| (c.cell_ref.to_ascii_uppercase(), i)).collect();
            for (row, col, text) in memo {
                let cell_ref = format!("{}{}", column_name(col), row);
                match at.get(&cell_ref) {
                    Some(&i) => {
                        let c = &mut ws.comments[i];
                        c.text = format!("{}\n\n[{NOTE_AUTHOR}] {text}", c.text);
                    }
                    None => {
                        at.insert(cell_ref.clone(), ws.comments.len());
                        ws.comments.push(Comment { text, author_name: NOTE_AUTHOR.into(), author_id: None, cell_ref });
                    }
                }
                stats.notes += 1;
            }
        }
        Ok(stats)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compare::CompareOptions;
    use crate::workbook::CellRange;

    fn book(cells: &[(i32, i32, &str)]) -> Workbook {
        let mut wb = Workbook::new().unwrap();
        for (r, c, v) in cells {
            wb.set_input(0, *r, *c, v).unwrap();
        }
        wb
    }

    fn fill(wb: &Workbook, sheet: u32, row: i32, col: i32) -> Color {
        wb.model().get_style_for_cell(sheet, row, col).unwrap().fill.color
    }

    fn pair() -> (Workbook, Workbook) {
        let mut a = book(&[
            (1, 1, "이름"),
            (1, 2, "금액"),
            (2, 1, "가"),
            (2, 2, "10"),
            (3, 1, "나"),
            (3, 2, "20"),
            (4, 1, "다"),
            (4, 2, "30"),
            (5, 1, "마"),
            (5, 2, "50"),
            (6, 2, "=SUM(B2:B5)"),
        ]);
        a.set_memo(0, 2, 2, Some("원래 메모")).unwrap();
        // 가 changed, 나 deleted, 라 inserted after 다, the total overwritten.
        let mut b = book(&[
            (1, 1, "이름"),
            (1, 2, "금액"),
            (2, 1, "가"),
            (2, 2, "15"),
            (3, 1, "다"),
            (3, 2, "30"),
            (4, 1, "라"),
            (4, 2, "40"),
            (5, 1, "마"),
            (5, 2, "50"),
            (6, 2, "135"),
        ]);
        b.set_memo(0, 2, 2, Some("원래 메모")).unwrap();
        b.set_style(0, CellRange { r0: 1, c0: 1, r1: 1, c1: 1 }, "font.b", "true").unwrap();
        b.add_sheet().unwrap();
        b.set_input(1, 1, 1, "새 시트").unwrap();
        (a, b)
    }

    #[test]
    fn report_workbook_lists_each_changed_sheet() {
        let (a, b) = pair();
        let r = a.compare_with(&b, &CompareOptions::default()).unwrap();
        let (wb, stats) = report_workbook(&r, "a.xlsx", "b.xlsx").unwrap();
        assert_eq!(wb.sheet_names(), vec!["요약", "Sheet1", "Sheet2"]);
        assert_eq!(stats.list_sheets, 2);
        assert_eq!(stats.rows, r.sheets.iter().map(|s| s.cells.len()).sum::<usize>());
        // Summary: one row per sheet, status and list sheet name.
        assert_eq!(wb.input(0, 6, 1).unwrap(), "Sheet1");
        assert_eq!(wb.input(0, 6, 2).unwrap(), "바뀜");
        assert_eq!(wb.input(0, 6, 15).unwrap(), "Sheet1");
        assert_eq!(wb.input(0, 7, 2).unwrap(), "새 시트");
        assert_eq!(wb.input(0, 8, 1).unwrap(), "합계");
        assert_eq!(wb.input(0, 8, 3).unwrap(), r.counts.total_cells().to_string());
        // The list: a value change B2 10 → 15, colored by kind.
        let rows: Vec<i32> = (2..=stats.rows as i32 + 1).filter(|row| wb.input(1, *row, 1).unwrap() == "B2").collect();
        assert_eq!(rows.len(), 1, "{:?}", r.sheets[0].cells);
        let row = rows[0];
        assert_eq!(wb.input(1, row, 2).unwrap(), "값");
        assert_eq!(wb.input(1, row, 4).unwrap(), "10");
        assert_eq!(wb.input(1, row, 7).unwrap(), "15");
        assert_eq!(fill(&wb, 1, row, 2), Color::Rgb(kind_color(DiffKind::ValueChanged).into()));
        // A formula overwritten with a constant keeps its formula as text.
        let f2c = (2..=stats.rows as i32 + 1).find(|row| wb.input(1, *row, 2).unwrap() == "수식→상수").unwrap();
        assert_eq!(wb.value(1, f2c, 4).unwrap(), crate::value::Scalar::Text("=SUM(B2:B5)".into()));
        assert_eq!(wb.input(1, f2c, 5).unwrap(), "110");
        // Deleted and inserted rows are in the summary.
        let found = (1..60).any(|row| wb.input(0, row, 2).unwrap() == "4" && wb.input(0, row, 3).unwrap() == "3");
        assert!(found, "삽입 4행·삭제 3행 줄이 요약에 없음");
        // It saves and opens again.
        let dir = std::env::temp_dir().join(format!("cellx-cmp-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        wb.save_xlsx(&dir.join("r.xlsx")).unwrap();
        let back = Workbook::open_xlsx(&dir.join("r.xlsx")).unwrap();
        assert_eq!(back.sheet_names(), wb.sheet_names());
        assert_eq!(back.input(1, row, 7).unwrap(), "15");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn colored_copy_marks_cells_tabs_and_notes() {
        let (a, mut b) = pair();
        let r = a.compare_with(&b, &CompareOptions::default()).unwrap();
        let stats = b.mark_differences(&r, true).unwrap();
        assert_eq!(stats.sheets, 2);
        assert_eq!(fill(&b, 0, 2, 2), Color::Rgb(kind_color(DiffKind::ValueChanged).into()));
        assert_eq!(fill(&b, 0, 4, 1), Color::Rgb(kind_color(DiffKind::Added).into()));
        assert_eq!(fill(&b, 0, 6, 2), Color::Rgb(kind_color(DiffKind::FormulaToConstant).into()));
        assert_eq!(fill(&b, 0, 1, 1), Color::Rgb(kind_color(DiffKind::FormatChanged).into()));
        // Unchanged cells keep their fill; the bold header keeps its bold.
        assert_eq!(fill(&b, 0, 3, 2), Color::None);
        assert!(b.model().get_style_for_cell(0, 1, 1).unwrap().font.b);
        assert_eq!(fill(&b, 1, 1, 1), Color::Rgb(kind_color(DiffKind::Added).into()));
        assert_eq!(b.model().workbook.worksheet(0).unwrap().color, Color::Rgb(TAB_CHANGED.into()));
        assert_eq!(b.model().workbook.worksheet(1).unwrap().color, Color::Rgb(TAB_ADDED.into()));
        // Deleted row 3 has no place in the new sheet.
        assert_eq!(stats.unplaced, 2);
        let memos = b.memos(0).unwrap();
        let b2 = memos.iter().find(|m| (m.row, m.col) == (2, 2)).unwrap();
        assert!(b2.text.starts_with("원래 메모") && b2.text.contains("값: 이전 10"), "{}", b2.text);
        let b6 = memos.iter().find(|m| (m.row, m.col) == (6, 2)).unwrap();
        assert!(b6.text.contains("=SUM(B2:B5) (값 110)"), "{}", b6.text);
        // Saved copy keeps colors and memos.
        let dir = std::env::temp_dir().join(format!("cellx-cmp-mark-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        b.save_xlsx(&dir.join("m.xlsx")).unwrap();
        let back = Workbook::open_xlsx(&dir.join("m.xlsx")).unwrap();
        assert_eq!(fill(&back, 0, 2, 2), Color::Rgb(kind_color(DiffKind::ValueChanged).into()));
        assert!(back.memos(0).unwrap().iter().any(|m| m.text.contains("수식→상수")));
        std::fs::remove_dir_all(&dir).ok();
        // Not the compared workbook.
        let mut other = book(&[(1, 1, "x")]);
        other.rename_sheet(0, "다른").unwrap();
        assert!(other.mark_differences(&r, false).is_err());
    }

    #[test]
    fn removed_cells_in_kept_rows_are_colored_and_names_are_safe() {
        let a = book(&[(1, 1, "a"), (1, 2, "b"), (2, 1, "c"), (2, 2, "d")]);
        let mut b = book(&[(1, 1, "a"), (2, 1, "c"), (2, 2, "d")]);
        let r = a.compare_with(&b, &CompareOptions::default()).unwrap();
        let stats = b.mark_differences(&r, true).unwrap();
        assert_eq!((stats.cells, stats.unplaced), (1, 0));
        assert_eq!(fill(&b, 0, 1, 2), Color::Rgb(kind_color(DiffKind::Removed).into()));
        assert!(b.memos(0).unwrap()[0].text.contains("삭제: 이전 b"));

        let mut used = HashSet::new();
        assert_eq!(sheet_name("요약", &mut used), "요약");
        assert_eq!(sheet_name("요약", &mut used), "요약 (2)");
        assert_eq!(sheet_name("a/b:c", &mut used), "a_b_c");
        let long = "가".repeat(40);
        let n = sheet_name(&long, &mut used);
        assert_eq!(n.chars().count(), 31);
        let n2 = sheet_name(&long, &mut used);
        assert!(n2.ends_with(" (2)") && n2.chars().count() == 31);
        assert_eq!(runs_text(&[3, 4, 5, 9, 11, 12]), "3-5, 9, 11-12");
        assert_eq!(map_run(&[[1, 1, 2], [4, 3, 5]], 6), Some(5));
        assert_eq!(map_run(&[[1, 1, 2]], 3), None);
    }
}
