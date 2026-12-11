//! 수식 감사: problems in a workbook's formulas, as Excel's Inquire workbook
//! analysis and background error checking report them — `#REF!` and broken
//! references, links to other workbooks, formulas reading blank cells,
//! constants typed over a filled formula run, and a formula that does not
//! match its neighbours. Design: `docs/design/workbook-compare.md`.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;

use crate::error::Result;
use crate::refs::{column_name, ref_spans, relative_form};
use crate::value::Scalar;
use crate::workbook::Workbook;

#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    /// The formula text holds `#REF!`: a reference whose cells or sheet were deleted.
    RefError,
    /// A reference to a sheet the workbook does not have.
    MissingSheet,
    /// The formula shows an error value (other than the cases above).
    ErrorValue,
    /// A reference into another workbook (`[1]Sheet1!A1`).
    ExternalLink,
    /// A single-cell reference to an empty cell.
    BlankReference,
    /// A number between two cells that hold the same filled formula: most
    /// likely a formula typed over with its value (상수로 덮인 수식).
    ConstantInFormulaRun,
    /// A formula that differs from the same filled formula on both sides
    /// (일관되지 않은 수식).
    InconsistentFormula,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Finding {
    pub kind: FindingKind,
    pub sheet: u32,
    pub sheet_name: String,
    pub row: i32,
    pub col: i32,
    /// `B5`
    pub cell: String,
    /// What the cell holds (formula or constant).
    pub input: String,
    /// The error, the missing sheet, the blank cells, the link or the
    /// neighbouring formula, depending on the kind.
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct AuditOptions {
    pub max_findings: usize,
    /// Report formulas that read empty cells (can be many in templates).
    pub blank_references: bool,
}

impl Default for AuditOptions {
    fn default() -> Self {
        AuditOptions {
            max_findings: 10_000,
            blank_references: true,
        }
    }
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct AuditReport {
    pub formula_cells: usize,
    /// Different formulas once filled copies are counted as one (Inquire's
    /// "unique formulas"), per sheet.
    pub distinct_formulas: usize,
    pub counts: BTreeMap<FindingKind, usize>,
    pub findings: Vec<Finding>,
    /// More findings than `max_findings`; `counts` are complete.
    pub truncated: bool,
}

struct Cell {
    input: String,
    rel: Option<String>,
    value: Scalar,
}

/// The formula with string literals blanked, so `"#REF!"` in quotes or
/// `"[1]"` is not taken for a reference.
fn without_strings(formula: &str) -> String {
    let mut out = String::with_capacity(formula.len());
    let mut in_str = false;
    for ch in formula.chars() {
        if ch == '"' {
            in_str = !in_str;
            out.push('"');
        } else {
            out.push(if in_str { ' ' } else { ch });
        }
    }
    out
}

/// `[1]` (or `[Book.xlsx]`) right before a sheet name: a link to another
/// workbook. Structured references (`t[col]`, `t[[#This Row],[a]]`) follow a
/// name or another bracket and are not links.
fn external_link(code: &str) -> Option<String> {
    let chars: Vec<char> = code.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if ch != '[' {
            continue;
        }
        let prev = if i == 0 { None } else { Some(chars[i - 1]) };
        if prev.is_some_and(|p| p.is_alphanumeric() || p == '_' || p == '.' || p == '[' || p == ']')
        {
            continue;
        }
        let Some(close) = chars[i + 1..].iter().position(|&c| c == ']') else {
            continue;
        };
        let inner: String = chars[i + 1..i + 1 + close].iter().collect();
        if inner.is_empty() || inner.starts_with('#') || inner.starts_with('@') {
            continue;
        }
        // The sheet (or name) and `!` follow; inside quotes it may have spaces.
        let rest: String = chars[i + 1 + close + 1..].iter().take(256).collect();
        if prev == Some('\'') {
            if let Some(end) = rest.find("'!") {
                return Some(format!("[{inner}]{}", &rest[..end]));
            }
            continue;
        }
        let token: String = rest
            .chars()
            .take_while(|c| !matches!(c, ',' | ')' | '(' | '+' | '-' | '*' | '/' | '&' | ' '))
            .collect();
        if let Some((sheet, _)) = token.split_once('!') {
            return Some(format!("[{inner}]{sheet}"));
        }
    }
    None
}

impl Workbook {
    /// 수식 감사: every formula problem the checks in this module find.
    pub fn audit_formulas(&self, opts: &AuditOptions) -> Result<AuditReport> {
        let names = self.sheet_names();
        let lower: HashSet<String> = names.iter().map(|n| n.to_lowercase()).collect();
        let mut report = AuditReport {
            formula_cells: 0,
            distinct_formulas: 0,
            counts: BTreeMap::new(),
            findings: Vec::new(),
            truncated: false,
        };
        let push = |report: &mut AuditReport, f: Finding| {
            *report.counts.entry(f.kind).or_default() += 1;
            if report.findings.len() < opts.max_findings {
                report.findings.push(f);
            } else {
                report.truncated = true;
            }
        };
        let model = self.model();
        for (si, name) in names.iter().enumerate() {
            let sheet = si as u32;
            let ws = model.workbook.worksheet(sheet)?;
            let mut cells: HashMap<(i32, i32), Cell> = HashMap::new();
            let mut order: Vec<(i32, i32)> = Vec::new();
            for (row, col, cell) in ws.sheet_data.cells() {
                let input = self.input(sheet, row, col)?;
                if input.is_empty() {
                    continue;
                }
                let is_formula = cell.get_formula().is_some() || input.starts_with('=');
                let rel = is_formula.then(|| relative_form(&input, row, col));
                // Text that reads like an error (`="#REF!"`) is not one.
                let mut value = self.value(sheet, row, col)?;
                if matches!(value, Scalar::Error(_))
                    && cell.get_type() != ironcalc_base::types::CellType::ErrorValue
                {
                    value = Scalar::Text(value.display());
                }
                cells.insert((row, col), Cell { input, rel, value });
                order.push((row, col));
            }
            let mut distinct = HashSet::new();
            let finding = |kind, row: i32, col: i32, input: &str, detail: String| Finding {
                kind,
                sheet,
                sheet_name: name.clone(),
                row,
                col,
                cell: format!("{}{}", column_name(col), row),
                input: input.to_string(),
                detail,
            };
            for &(row, col) in &order {
                let c = &cells[&(row, col)];
                if let Some(rel) = &c.rel {
                    report.formula_cells += 1;
                    distinct.insert(rel.clone());
                    let code = without_strings(&c.input);
                    let mut broken = false;
                    if code.contains("#REF!") {
                        broken = true;
                        push(
                            &mut report,
                            finding(FindingKind::RefError, row, col, &c.input, "#REF!".into()),
                        );
                    }
                    let link = external_link(&code);
                    if let Some(link) = &link {
                        push(
                            &mut report,
                            finding(FindingKind::ExternalLink, row, col, &c.input, link.clone()),
                        );
                    }
                    if link.is_none() {
                        let mut missing: Vec<String> = ref_spans(&c.input)
                            .into_iter()
                            .filter_map(|s| s.sheet)
                            .filter(|s| !lower.contains(&s.to_lowercase()))
                            .collect();
                        missing.dedup();
                        if !missing.is_empty() {
                            broken = true;
                            push(
                                &mut report,
                                finding(
                                    FindingKind::MissingSheet,
                                    row,
                                    col,
                                    &c.input,
                                    missing.join(", "),
                                ),
                            );
                        }
                    }
                    if let Scalar::Error(e) = &c.value {
                        if !broken {
                            push(
                                &mut report,
                                finding(FindingKind::ErrorValue, row, col, &c.input, e.clone()),
                            );
                        }
                    }
                    if opts.blank_references && !broken {
                        let mut blank = Vec::new();
                        for a in model.cell_precedents(sheet, row, col) {
                            if a.row1 != a.row2 || a.column1 != a.column2 {
                                continue;
                            }
                            let empty = if a.sheet == sheet {
                                !cells.contains_key(&(a.row1, a.column1))
                            } else {
                                self.input(a.sheet, a.row1, a.column1)
                                    .map(|s| s.is_empty())
                                    .unwrap_or(false)
                            };
                            if empty {
                                let at = format!("{}{}", column_name(a.column1), a.row1);
                                blank.push(if a.sheet == sheet {
                                    at
                                } else {
                                    format!(
                                        "{}!{at}",
                                        names.get(a.sheet as usize).cloned().unwrap_or_default()
                                    )
                                });
                            }
                        }
                        blank.dedup();
                        if !blank.is_empty() {
                            push(
                                &mut report,
                                finding(
                                    FindingKind::BlankReference,
                                    row,
                                    col,
                                    &c.input,
                                    blank.join(", "),
                                ),
                            );
                        }
                    }
                }
                // The same filled formula on both sides, vertically first.
                for (a, b) in [
                    ((row - 1, col), (row + 1, col)),
                    ((row, col - 1), (row, col + 1)),
                ] {
                    let (Some(x), Some(y)) = (cells.get(&a), cells.get(&b)) else {
                        continue;
                    };
                    let (Some(rx), Some(ry)) = (&x.rel, &y.rel) else {
                        continue;
                    };
                    if rx != ry {
                        continue;
                    }
                    let kind = match (&c.rel, &c.value) {
                        (Some(rc), _) if rc != rx => Some(FindingKind::InconsistentFormula),
                        (None, Scalar::Number(_)) => Some(FindingKind::ConstantInFormulaRun),
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        push(
                            &mut report,
                            finding(kind, row, col, &c.input, x.input.clone()),
                        );
                        break;
                    }
                }
            }
            report.distinct_formulas += distinct.len();
        }
        report
            .findings
            .sort_by_key(|f| (f.sheet, f.row, f.col, f.kind));
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(r: &AuditReport) -> Vec<(String, FindingKind)> {
        r.findings
            .iter()
            .map(|f| (f.cell.clone(), f.kind))
            .collect()
    }

    #[test]
    fn external_links_are_not_structured_references() {
        assert_eq!(
            external_link("=[1]Sheet1!A1+2").as_deref(),
            Some("[1]Sheet1")
        );
        assert_eq!(
            external_link("='[Book 2.xlsx]My Sheet'!A1").as_deref(),
            Some("[Book 2.xlsx]My Sheet")
        );
        assert_eq!(external_link("=SUM(t[amount])"), None);
        assert_eq!(external_link("=t[[#This Row],[a]]"), None);
        assert_eq!(external_link("=[@a]*2"), None);
    }

    #[test]
    fn constant_over_a_filled_run_and_inconsistent_formula() {
        let mut wb = Workbook::new().unwrap();
        for r in 1..=6 {
            wb.set_input(0, r, 1, &r.to_string()).unwrap();
            wb.set_input(0, r, 2, &format!("=A{r}*2")).unwrap();
        }
        wb.set_input(0, 3, 2, "6").unwrap(); // typed over
        wb.set_input(0, 5, 2, "=A5*3").unwrap(); // differs from B4 and B6
        let r = wb.audit_formulas(&AuditOptions::default()).unwrap();
        assert_eq!(
            kinds(&r),
            vec![
                ("B3".into(), FindingKind::ConstantInFormulaRun),
                ("B5".into(), FindingKind::InconsistentFormula)
            ]
        );
        assert_eq!(r.findings[1].detail, "=A4*2");
        assert_eq!(r.formula_cells, 5);
        assert_eq!(r.distinct_formulas, 2);
    }

    #[test]
    fn broken_references_errors_and_blanks() {
        let mut wb = Workbook::new().unwrap();
        let s = wb.add_sheet().unwrap();
        wb.set_input(s, 1, 1, "5").unwrap();
        wb.set_input(0, 1, 1, &format!("={}!A1*2", wb.sheet_names()[s as usize]))
            .unwrap();
        wb.set_input(0, 2, 1, "=1/0").unwrap();
        wb.set_input(0, 3, 1, "=D9+1").unwrap();
        wb.set_input(0, 4, 1, "=\"#REF!\"").unwrap(); // only text
        wb.set_input(0, 5, 1, "=SUM(#REF!)").unwrap();
        wb.delete_sheet(s).unwrap();
        let r = wb.audit_formulas(&AuditOptions::default()).unwrap();
        assert_eq!(
            kinds(&r),
            vec![
                ("A1".into(), FindingKind::MissingSheet),
                ("A2".into(), FindingKind::ErrorValue),
                ("A3".into(), FindingKind::BlankReference),
                ("A5".into(), FindingKind::RefError)
            ]
        );
        assert_eq!(r.findings[0].detail, "Sheet2");
        assert_eq!(r.findings[1].detail, "#DIV/0!");
        assert_eq!(r.findings[2].detail, "D9");
        let r = wb
            .audit_formulas(&AuditOptions {
                blank_references: false,
                max_findings: 1,
            })
            .unwrap();
        assert_eq!(r.findings.len(), 1);
        assert!(r.truncated);
        assert_eq!(r.counts.values().sum::<usize>(), 3);
    }
}
