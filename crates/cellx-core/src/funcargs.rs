//! 함수 인수 창의 미리 보기와, 화면의 함수 목록(`functions/catalog.txt`) 검사.

use ironcalc_base::preview::{Preview, PreviewItem};
use serde::Serialize;

use crate::{bridge, workbook::Workbook};

/// 미리 보기에 보이는 범위·배열의 값 수.
const ITEMS: usize = 24;

/// 식 하나의 미리 보기.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum FormulaPreview {
    /// 화면에 보일 값(`"a"`, `3`, `{1,2;3,4}`).
    Value { text: String, error: bool },
    /// 식이 아직 완성되지 않았거나 틀렸다.
    Invalid,
    /// 데이터 시트를 조회하는 식은 입력 중에 실행하지 않는다.
    Skipped,
}

fn item_text(item: &PreviewItem) -> String {
    match item {
        PreviewItem::Empty => "0".to_string(),
        PreviewItem::Number(n) => format!("{n}"),
        PreviewItem::Text(s) => {
            let short: String = s.chars().take(80).collect();
            let more = if short.len() < s.len() { "…" } else { "" };
            format!("\"{}{more}\"", short.replace('"', "\"\""))
        }
        PreviewItem::Boolean(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        PreviewItem::Error(e) => e.clone(),
    }
}

impl Workbook {
    /// 셀 (`sheet`, `row`, `col`)에 쓴 것처럼 `expression`(`=` 없이)을 계산해
    /// 본다. 셀·실행 취소 기록은 바뀌지 않고, 다른 수식은 저장된 값을 읽는다.
    /// 데이터 시트 조회(`DQUERY`, 데이터 열 함수)는 실행하지 않는다.
    pub fn preview_formula(&mut self, sheet: u32, row: i32, col: i32, expression: &str) -> FormulaPreview {
        let formula = format!("={expression}");
        if !bridge::find_calls(&formula, &|n| self.data.has_table(n)).is_empty() {
            return FormulaPreview::Skipped;
        }
        match self.um_model_mut().preview_expression(expression, sheet, row, col, ITEMS) {
            None => FormulaPreview::Invalid,
            Some(Preview::Single(v)) => {
                FormulaPreview::Value { error: matches!(v, PreviewItem::Error(_)), text: item_text(&v) }
            }
            Some(Preview::Array { rows, more }) => {
                let body: Vec<String> =
                    rows.iter().map(|r| r.iter().map(item_text).collect::<Vec<_>>().join(",")).collect();
                let more = if more { "…" } else { "" };
                FormulaPreview::Value { text: format!("{{{}{more}}}", body.join(";")), error: false }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use std::collections::BTreeSet;

    use super::*;

    const CATALOG: &str = include_str!("../../../apps/desktop/src/functions/catalog.txt");

    /// (이름, 필수 인수 수, 가장 긴 형태의 인수 수, 반복 묶음 크기)
    fn catalog() -> Vec<(String, usize, usize, usize)> {
        CATALOG
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with('['))
            .map(|line| {
                let (name, args) = line.split_once(' ').unwrap_or((line, ""));
                let (mut required, mut total, mut repeat) = (0, 0, 0);
                let mut depth = 0;
                let mut group = 0;
                for part in args.split(',').filter(|p| !p.is_empty()) {
                    let part = part.trim();
                    if part.starts_with('[') {
                        depth += 1;
                        group = 0;
                    }
                    total += 1;
                    group += 1;
                    if depth == 0 {
                        required += 1;
                    }
                    if part.ends_with('…') {
                        repeat = if part.ends_with("]…") { group } else { 1 };
                    }
                    if part.trim_end_matches('…').ends_with(']') {
                        depth -= 1;
                    }
                }
                (name.to_string(), required, total, repeat)
            })
            .collect()
    }

    #[test]
    fn catalog_lists_exactly_the_engine_functions() {
        let listed: Vec<String> = catalog().into_iter().map(|f| f.0).collect();
        let set: BTreeSet<&String> = listed.iter().collect();
        assert_eq!(set.len(), listed.len(), "catalog.txt에 같은 함수가 두 번 있습니다");
        let engine = Workbook::function_names();
        let missing: Vec<&String> = engine.iter().filter(|n| !set.contains(n)).collect();
        let unknown: Vec<&&String> = set.iter().filter(|n| !engine.contains(n)).collect();
        assert!(missing.is_empty() && unknown.is_empty(), "catalog.txt에 없는 함수 {missing:?}, 엔진에 없는 함수 {unknown:?}");
    }

    #[test]
    fn catalog_argument_counts_are_accepted_by_the_engine() {
        let wb = Workbook::new().unwrap();
        let problem = |name: &str, n: usize| {
            let formula = format!("={name}({})", vec!["1"; n].join(","));
            wb.model().argument_count_problem(0, 1, 1, &formula).map(|p| p.too_many)
        };
        let mut wrong = Vec::new();
        for (name, required, total, repeat) in catalog() {
            // 인수가 이름과 본문인 함수, 엔진 밖에서 처리하는 함수.
            if matches!(name.as_str(), "LET" | "LAMBDA" | "DQUERY") {
                continue;
            }
            for n in [required, total, total + repeat] {
                if let Some(many) = problem(&name, n) {
                    wrong.push(format!("{name}({n}) {}", if many { "too many" } else { "too few" }));
                }
            }
        }
        assert!(wrong.is_empty(), "catalog.txt의 인수가 엔진과 다릅니다: {wrong:#?}");
    }

    #[test]
    fn preview_reads_values_without_changing_anything() {
        let mut wb = Workbook::new().unwrap();
        wb.set_input(0, 1, 1, "1").unwrap();
        wb.set_input(0, 2, 1, "2").unwrap();
        wb.set_input(0, 3, 1, "=RAND()").unwrap();
        let random = wb.value(0, 3, 1).unwrap();
        let undo = wb.can_undo();
        let value = |text: &str| FormulaPreview::Value { text: text.into(), error: false };
        assert_eq!(wb.preview_formula(0, 1, 2, "SUM(A1:A2)*2"), value("6"));
        assert_eq!(wb.preview_formula(0, 1, 2, "A1:A2"), value("{1;2}"));
        assert_eq!(wb.preview_formula(0, 1, 2, "{\"a\",TRUE}"), value("{\"a\",TRUE}"));
        assert_eq!(wb.preview_formula(0, 1, 2, "A3*0"), value("0"));
        assert!(matches!(wb.preview_formula(0, 1, 2, "A:A"), FormulaPreview::Value { text, .. } if text.ends_with("…}")));
        assert_eq!(wb.preview_formula(0, 1, 2, "1/0"), FormulaPreview::Value { text: "#DIV/0!".into(), error: true });
        assert_eq!(wb.preview_formula(0, 1, 2, "SUM(1,"), FormulaPreview::Invalid);
        assert_eq!(wb.preview_formula(0, 1, 2, "DQUERY(\"SELECT 1\")"), FormulaPreview::Skipped);
        assert_eq!(wb.value(0, 3, 1).unwrap(), random);
        assert_eq!(wb.value(0, 1, 2).unwrap(), crate::value::Scalar::Empty);
        assert_eq!(wb.can_undo(), undo);
    }
}
