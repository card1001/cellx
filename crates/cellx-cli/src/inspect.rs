//! `cellx compare`, `cellx audit`: 통합 문서 비교와 수식 감사를 터미널에서.

use std::path::Path;

use anyhow::Result;
use cellx_core::compare::{
    CompareOptions, CompareReport, DiffKind, RuleChange, RuleKind, SheetStatus,
};
use cellx_core::formula_audit::{AuditOptions, AuditReport, FindingKind};
use cellx_core::refs::column_name;
use cellx_core::Workbook;

fn kind_label(k: DiffKind) -> &'static str {
    match k {
        DiffKind::Added => "추가",
        DiffKind::Removed => "삭제",
        DiffKind::ValueChanged => "값",
        DiffKind::FormulaChanged => "수식",
        DiffKind::FormulaToConstant => "수식→상수",
        DiffKind::ConstantToFormula => "상수→수식",
        DiffKind::FormatChanged => "서식",
    }
}

fn finding_label(k: FindingKind) -> &'static str {
    match k {
        FindingKind::RefError => "#REF!",
        FindingKind::MissingSheet => "없는 시트",
        FindingKind::ErrorValue => "오류 값",
        FindingKind::ExternalLink => "외부 연결",
        FindingKind::BlankReference => "빈 셀 참조",
        FindingKind::ConstantInFormulaRun => "상수로 덮인 수식",
        FindingKind::InconsistentFormula => "일관되지 않은 수식",
    }
}

pub fn print_compare(r: &CompareReport) {
    for s in &r.sheets {
        let status = match s.status {
            SheetStatus::Same => "같음",
            SheetStatus::Changed => "바뀜",
            SheetStatus::Added => "새 시트",
            SheetStatus::Removed => "없어진 시트",
        };
        println!("[{}] {status}", s.name);
        if s.status == SheetStatus::Same {
            continue;
        }
        let c = &s.counts;
        println!(
            "  행 +{} -{} 열 +{} -{} | 추가 {} 삭제 {} 값 {} 수식 {} 수식→상수 {} 상수→수식 {} 서식 {}{}",
            c.inserted_rows, c.deleted_rows, c.inserted_cols, c.deleted_cols, c.added, c.removed, c.values, c.formulas,
            c.formula_to_constant, c.constant_to_formula, c.formats,
            if s.aligned { "" } else { " (너무 커서 맞춤 없이 위치로 비교)" }
        );
        if !s.inserted_rows.is_empty() {
            println!("  삽입된 행(새 문서): {}", rows_text(&s.inserted_rows));
        }
        if !s.deleted_rows.is_empty() {
            println!("  삭제된 행(이전 문서): {}", rows_text(&s.deleted_rows));
        }
        if !s.inserted_cols.is_empty() {
            println!("  삽입된 열(새 문서): {}", cols_text(&s.inserted_cols));
        }
        if !s.deleted_cols.is_empty() {
            println!("  삭제된 열(이전 문서): {}", cols_text(&s.deleted_cols));
        }
        for d in &s.cells {
            let old = d
                .old
                .as_ref()
                .map(|o| {
                    format!(
                        "{} [{}{}]",
                        shown(&o.input, &o.value),
                        column_name(o.col),
                        o.row
                    )
                })
                .unwrap_or_default();
            let new = d
                .new
                .as_ref()
                .map(|n| shown(&n.input, &n.value))
                .unwrap_or_default();
            let mut line = format!("  {:<6} {:<9} {old} → {new}", d.cell, kind_label(d.kind));
            if !d.format.is_empty() {
                line.push_str(&format!(" (서식: {})", d.format.join(",")));
            }
            if let Some(n) = d.impact.filter(|n| *n > 0) {
                line.push_str(&format!(" (영향 수식 {n}개)"));
            }
            println!("{line}");
        }
    }
    if !r.rules.is_empty() {
        println!("[규칙]");
        for d in &r.rules {
            let kind = match d.kind {
                RuleKind::Name => "이름",
                RuleKind::Validation => "유효성",
                RuleKind::ConditionalFormat => "조건부 서식",
            };
            let change = match d.change {
                RuleChange::Added => "추가",
                RuleChange::Removed => "삭제",
                RuleChange::Changed => "변경",
            };
            let at = d
                .sheet
                .as_ref()
                .map(|s| format!("{s}!"))
                .unwrap_or_default();
            let side = |s: &Option<cellx_core::compare::RuleSide>| {
                s.as_ref()
                    .map(|s| format!("{}{} {}", at, s.range, s.rule))
                    .unwrap_or_default()
            };
            println!("  {kind:<6} {change} {} → {}", side(&d.old), side(&d.new));
        }
    }
    let c = &r.counts;
    println!(
        "\n합계: 셀 차이 {}개(값 {}, 수식 {}, 수식→상수 {}, 서식 {}), 행 +{} -{}, 열 +{} -{}, 규칙 {}{}",
        c.total_cells(), c.values, c.formulas, c.formula_to_constant, c.formats, c.inserted_rows, c.deleted_rows,
        c.inserted_cols, c.deleted_cols, c.rules,
        if r.truncated { " — 목록은 상한까지만" } else { "" }
    );
}

fn shown(input: &str, value: &str) -> String {
    if input.starts_with('=') && input != value {
        format!("{input} ({value})")
    } else {
        input.to_string()
    }
}

fn cols_text(cols: &[i32]) -> String {
    cols.iter()
        .map(|c| column_name(*c))
        .collect::<Vec<_>>()
        .join(", ")
}

fn rows_text(rows: &[i32]) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        let mut j = i;
        while j + 1 < rows.len() && rows[j + 1] == rows[j] + 1 {
            j += 1;
        }
        parts.push(if i == j {
            rows[i].to_string()
        } else {
            format!("{}-{}", rows[i], rows[j])
        });
        i = j + 1;
    }
    parts.join(", ")
}

/// Prints the comparison; true when the workbooks are the same.
pub fn compare(old: &Path, new: &Path, opts: &CompareOptions, json: Option<&Path>) -> Result<bool> {
    let a = Workbook::open_xlsx(old)?;
    let b = Workbook::open_xlsx(new)?;
    let report = a.compare_with(&b, opts)?;
    print_compare(&report);
    if let Some(path) = json {
        std::fs::write(path, serde_json::to_vec_pretty(&report)?)?;
        println!("JSON 저장: {}", path.display());
    }
    Ok(report.is_identical())
}

pub fn print_audit(r: &AuditReport) {
    for f in &r.findings {
        println!(
            "{}!{:<6} {:<16} {} | {}",
            f.sheet_name,
            f.cell,
            finding_label(f.kind),
            f.input,
            f.detail
        );
    }
    println!(
        "\n수식 {}개(서로 다른 수식 {}개)",
        r.formula_cells, r.distinct_formulas
    );
    for (k, n) in &r.counts {
        println!("  {}: {n}", finding_label(*k));
    }
    if r.truncated {
        println!("  (목록은 상한까지만)");
    }
}

pub fn audit(file: &Path, opts: &AuditOptions, json: Option<&Path>) -> Result<()> {
    let wb = Workbook::open_xlsx(file)?;
    let report = wb.audit_formulas(opts)?;
    print_audit(&report);
    if let Some(path) = json {
        std::fs::write(path, serde_json::to_vec_pretty(&report)?)?;
        println!("JSON 저장: {}", path.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_runs() {
        assert_eq!(rows_text(&[3, 4, 5, 9, 11, 12]), "3-5, 9, 11-12");
    }

    #[test]
    fn compare_and_audit_saved_files() {
        let dir = std::env::temp_dir().join(format!("cellx-inspect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut a = Workbook::new().unwrap();
        a.set_input(0, 1, 1, "1").unwrap();
        a.set_input(0, 2, 1, "=A1*2").unwrap();
        a.save_xlsx(&dir.join("a.xlsx")).unwrap();
        a.set_input(0, 2, 1, "2").unwrap();
        a.save_xlsx(&dir.join("b.xlsx")).unwrap();
        let same = compare(
            &dir.join("a.xlsx"),
            &dir.join("b.xlsx"),
            &CompareOptions::default(),
            Some(&dir.join("c.json")),
        )
        .unwrap();
        assert!(!same);
        let json = std::fs::read_to_string(dir.join("c.json")).unwrap();
        assert!(json.contains("\"formula_to_constant\""), "{json}");
        audit(&dir.join("a.xlsx"), &AuditOptions::default(), None).unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }
}
