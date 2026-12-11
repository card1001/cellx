//! Data quality checks: rules about a data sheet's columns, run in one pass
//! over the table, with how many rows break each rule and a few examples.
//!
//! A rule never changes the data. The rows that break the rules can be kept
//! as a data sheet of their own ([`DataStore::save_quality_failures`]) to fix
//! or hand on.

use serde::{Deserialize, Serialize};

use crate::data::{quote_ident, ColumnKind, DataStore};
use crate::error::{CellxError, Result};
use crate::Scalar;

/// One check on a data sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum QualityRule {
    /// No empty values (NULL, or "" in a text column).
    NotEmpty { column: String },
    /// No two rows share the same values in these columns.
    Unique { columns: Vec<String> },
    /// Numbers (or dates, as ISO text) between the bounds; either may be left open.
    Range {
        column: String,
        min: Option<String>,
        max: Option<String>,
    },
    /// Text that matches the whole regular expression (RE2 syntax).
    Pattern { column: String, pattern: String },
    /// Only these values.
    AllowedValues { column: String, values: Vec<String> },
    /// Numbers outside Q1 − k·IQR … Q3 + k·IQR (Tukey's fences; k is 1.5 by default).
    Outliers {
        column: String,
        #[serde(default)]
        factor: Option<f64>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RuleResult {
    pub rule: QualityRule,
    /// A short description of the rule, in Korean, for the report.
    pub label: String,
    pub checked: u64,
    pub failed: u64,
    /// Up to [`EXAMPLES`] failing rows: their row id and the value(s) checked.
    pub examples: Vec<(u64, String)>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QualityReport {
    pub table: String,
    pub rows: u64,
    pub results: Vec<RuleResult>,
    /// Rows that break at least one rule.
    pub failed_rows: u64,
}

pub const EXAMPLES: usize = 20;

fn bad(message: impl Into<String>) -> CellxError {
    CellxError::Bridge(message.into())
}

fn sql_text(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

impl DataStore {
    /// The SQL condition that is true for the rows breaking `rule`, and a
    /// label. Column names are checked against the table.
    fn rule_condition(
        &mut self,
        table: &str,
        rule: &QualityRule,
    ) -> Result<(String, String, String)> {
        let info = self.table_info(table)?;
        let column = |name: &str| -> Result<(String, ColumnKind)> {
            info.columns
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(name))
                .map(|c| (quote_ident(&c.name), c.kind))
                .ok_or_else(|| bad(format!("열을 찾을 수 없습니다: {name}")))
        };
        Ok(match rule {
            QualityRule::NotEmpty { column: name } => {
                let (c, kind) = column(name)?;
                let empty = if kind == ColumnKind::Text {
                    format!(" OR trim({c}) = ''")
                } else {
                    String::new()
                };
                (
                    format!("({c} IS NULL{empty})"),
                    c.clone(),
                    format!("{name}: 비어 있지 않음"),
                )
            }
            QualityRule::Unique { columns } => {
                if columns.is_empty() {
                    return Err(bad("중복 검사 열을 하나 이상 고르세요"));
                }
                let cols = columns
                    .iter()
                    .map(|n| column(n).map(|c| c.0))
                    .collect::<Result<Vec<_>>>()?;
                let key = cols.join(", ");
                (
                    format!("(count(*) OVER (PARTITION BY {key}) > 1)"),
                    format!(
                        "concat_ws(' | ', {})",
                        cols.iter()
                            .map(|c| format!("CAST({c} AS VARCHAR)"))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    format!("{}: 중복 없음", columns.join(", ")),
                )
            }
            QualityRule::Range {
                column: name,
                min,
                max,
            } => {
                let (c, kind) = column(name)?;
                if min.is_none() && max.is_none() {
                    return Err(bad("범위 검사에는 최솟값이나 최댓값이 필요합니다"));
                }
                let bound = |v: &str| -> Result<String> {
                    match kind {
                        ColumnKind::Number => v
                            .trim()
                            .parse::<f64>()
                            .ok()
                            .filter(|n| n.is_finite())
                            .map(|n| n.to_string())
                            .ok_or_else(|| bad(format!("숫자가 아닙니다: {v}"))),
                        ColumnKind::Date | ColumnKind::Timestamp => Ok(format!(
                            "CAST({} AS {})",
                            sql_text(v.trim()),
                            if kind == ColumnKind::Date {
                                "DATE"
                            } else {
                                "TIMESTAMP"
                            }
                        )),
                        _ => Err(bad(format!(
                            "{name} 열은 숫자나 날짜가 아니어서 범위를 검사할 수 없습니다"
                        ))),
                    }
                };
                let mut parts = Vec::new();
                if let Some(v) = min.as_deref().filter(|v| !v.trim().is_empty()) {
                    parts.push(format!("{c} < {}", bound(v)?));
                }
                if let Some(v) = max.as_deref().filter(|v| !v.trim().is_empty()) {
                    parts.push(format!("{c} > {}", bound(v)?));
                }
                let lo = min.as_deref().map(str::trim).filter(|v| !v.is_empty());
                let hi = max.as_deref().map(str::trim).filter(|v| !v.is_empty());
                let label = match (lo, hi) {
                    (Some(lo), Some(hi)) => format!("{name}: {lo} ~ {hi}"),
                    (Some(lo), None) => format!("{name}: ≥ {lo}"),
                    (None, Some(hi)) => format!("{name}: ≤ {hi}"),
                    (None, None) => format!("{name}: 범위"),
                };
                (format!("({})", parts.join(" OR ")), c, label)
            }
            QualityRule::Pattern {
                column: name,
                pattern,
            } => {
                let (c, _) = column(name)?;
                if pattern.is_empty() {
                    return Err(bad("검사할 패턴을 입력하세요"));
                }
                // Validate before the full scan so a typo fails at once with a clear message.
                self.rows(
                    &format!("SELECT regexp_full_match('', {})", sql_text(pattern)),
                    &[],
                    1,
                )
                .map_err(|e| bad(format!("정규식이 올바르지 않습니다: {e}")))?;
                (
                    format!(
                        "({c} IS NOT NULL AND NOT regexp_full_match(CAST({c} AS VARCHAR), {}))",
                        sql_text(pattern)
                    ),
                    c,
                    format!("{name}: 형식 {pattern}"),
                )
            }
            QualityRule::AllowedValues {
                column: name,
                values,
            } => {
                let (c, _) = column(name)?;
                if values.is_empty() {
                    return Err(bad("허용 값을 하나 이상 입력하세요"));
                }
                let list = values
                    .iter()
                    .map(|v| sql_text(v))
                    .collect::<Vec<_>>()
                    .join(", ");
                (
                    format!("({c} IS NOT NULL AND CAST({c} AS VARCHAR) NOT IN ({list}))"),
                    c,
                    format!("{name}: 허용 값 {}개", values.len()),
                )
            }
            QualityRule::Outliers {
                column: name,
                factor,
            } => {
                let (c, kind) = column(name)?;
                if kind != ColumnKind::Number {
                    return Err(bad(format!(
                        "{name} 열은 숫자가 아니어서 이상값을 찾을 수 없습니다"
                    )));
                }
                let k = factor.unwrap_or(1.5);
                if !(k.is_finite() && k > 0.0) {
                    return Err(bad("이상값 기준 배수는 0보다 커야 합니다"));
                }
                let (_, rows, _) = self.rows(
                    &format!(
                        "SELECT quantile_cont({c}, 0.25), quantile_cont({c}, 0.75) FROM {}",
                        quote_ident(table)
                    ),
                    &[],
                    1,
                )?;
                let (q1, q3) = match rows.first().map(|r| (&r[0], &r[1])) {
                    Some((Scalar::Number(a), Scalar::Number(b))) => (*a, *b),
                    _ => return Err(bad(format!("{name} 열에 숫자 값이 없습니다"))),
                };
                let iqr = q3 - q1;
                let (low, high) = (q1 - k * iqr, q3 + k * iqr);
                (
                    format!("({c} < {low} OR {c} > {high})"),
                    c,
                    format!(
                        "{name}: 이상값 (정상 범위 {} ~ {})",
                        round(low),
                        round(high)
                    ),
                )
            }
        })
    }

    /// Runs every rule over `table` in one scan.
    pub fn check_quality(&mut self, table: &str, rules: &[QualityRule]) -> Result<QualityReport> {
        if rules.is_empty() {
            return Err(bad("검사 규칙을 하나 이상 추가하세요"));
        }
        let mut conditions = Vec::with_capacity(rules.len());
        for rule in rules {
            conditions.push(self.rule_condition(table, rule)?);
        }
        let t = quote_ident(table);
        // Flags per row first (window functions need the whole table), then counts.
        let flags = conditions
            .iter()
            .enumerate()
            .map(|(i, (cond, value, _))| {
                format!("COALESCE({cond}, false) AS f{i}, CAST({value} AS VARCHAR) AS v{i}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let flagged = format!("SELECT _rid, {flags} FROM {t}");
        let mut sums = vec!["count(*)".to_string()];
        for i in 0..conditions.len() {
            sums.push(format!("count(*) FILTER (WHERE f{i})"));
        }
        let any = (0..conditions.len())
            .map(|i| format!("f{i}"))
            .collect::<Vec<_>>()
            .join(" OR ");
        sums.push(format!("count(*) FILTER (WHERE {any})"));
        self.execute_internal(&format!(
            "CREATE OR REPLACE TEMP TABLE _cellx_quality AS {flagged}"
        ))?;
        let result = (|| {
            let (_, rows, _) = self.rows(
                &format!("SELECT {} FROM _cellx_quality", sums.join(", ")),
                &[],
                1,
            )?;
            let counts: Vec<u64> = rows
                .first()
                .ok_or_else(|| bad("검사 결과를 계산하지 못했습니다"))?
                .iter()
                .map(|v| match v {
                    Scalar::Number(n) => *n as u64,
                    _ => 0,
                })
                .collect();
            let mut results = Vec::with_capacity(rules.len());
            for (i, (rule, (_, _, label))) in rules.iter().zip(&conditions).enumerate() {
                let failed = counts[i + 1];
                let examples = if failed == 0 {
                    Vec::new()
                } else {
                    let (_, rows, _) = self.rows(
                        &format!("SELECT _rid, v{i} FROM _cellx_quality WHERE f{i} ORDER BY _rid LIMIT {EXAMPLES}"),
                        &[],
                        EXAMPLES,
                    )?;
                    rows.into_iter()
                        .map(|r| {
                            let rid = match r[0] {
                                Scalar::Number(n) => n as u64,
                                _ => 0,
                            };
                            let value = match &r[1] {
                                Scalar::Empty => "(빈 값)".to_string(),
                                Scalar::Text(s) => s.clone(),
                                other => other.display(),
                            };
                            (rid, value)
                        })
                        .collect()
                };
                results.push(RuleResult {
                    rule: rule.clone(),
                    label: label.clone(),
                    checked: counts[0],
                    failed,
                    examples,
                });
            }
            Ok(QualityReport {
                table: table.to_string(),
                rows: counts[0],
                failed_rows: *counts.last().unwrap_or(&0),
                results,
            })
        })();
        let _ = self.execute_internal("DROP TABLE IF EXISTS _cellx_quality");
        result
    }

    /// Keeps the rows that break at least one rule as data sheet `output`, with
    /// a column naming the rules each row breaks.
    pub fn save_quality_failures(
        &mut self,
        table: &str,
        rules: &[QualityRule],
        output: &str,
    ) -> Result<crate::data::TableInfo> {
        if output.eq_ignore_ascii_case(table) {
            return Err(bad("검사한 데이터 시트에 결과를 덮어쓸 수 없습니다"));
        }
        let mut conditions = Vec::with_capacity(rules.len());
        for rule in rules {
            conditions.push(self.rule_condition(table, rule)?);
        }
        if conditions.is_empty() {
            return Err(bad("검사 규칙을 하나 이상 추가하세요"));
        }
        let info = self.table_info(table)?;
        let columns = info
            .columns
            .iter()
            .map(|c| quote_ident(&c.name))
            .collect::<Vec<_>>()
            .join(", ");
        let reasons = conditions
            .iter()
            .map(|(cond, _, label)| {
                format!(
                    "CASE WHEN COALESCE({cond}, false) THEN {} END",
                    sql_text(label)
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let failing = format!(
            "SELECT * FROM (SELECT _rid AS 원본_행, concat_ws('; ', {reasons}) AS 위반_규칙, {columns} FROM {}) WHERE 위반_규칙 <> '' ORDER BY 원본_행",
            quote_ident(table)
        );
        self.create_table_from_sql(output, &failing)
    }
}

fn round(v: f64) -> String {
    let r = (v * 1000.0).round() / 1000.0;
    if r.fract() == 0.0 {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> DataStore {
        let mut s = DataStore::open_in_memory().unwrap();
        s.create_table_from_sql(
            "orders",
            "SELECT * FROM (VALUES
                (1, 'A-001', '서울', 100.0, DATE '2026-01-05'),
                (2, 'A-002', '부산', 120.0, DATE '2026-01-06'),
                (3, 'A-002', NULL,   110.0, DATE '2026-01-07'),
                (4, 'B-9',   '제주', 9000.0, DATE '2026-03-01'),
                (5, 'A-005', '  ',   105.0, NULL)
            ) AS t(id, code, region, amount, day)",
        )
        .unwrap();
        s
    }

    #[test]
    fn counts_rows_breaking_each_rule_with_examples() {
        let mut s = store();
        let report = s
            .check_quality(
                "orders",
                &[
                    QualityRule::NotEmpty {
                        column: "region".into(),
                    },
                    QualityRule::Unique {
                        columns: vec!["code".into()],
                    },
                    QualityRule::Range {
                        column: "amount".into(),
                        min: Some("0".into()),
                        max: Some("1000".into()),
                    },
                    QualityRule::Pattern {
                        column: "code".into(),
                        pattern: "[A-Z]-\\d{3}".into(),
                    },
                    QualityRule::AllowedValues {
                        column: "region".into(),
                        values: vec!["서울".into(), "부산".into()],
                    },
                    QualityRule::Outliers {
                        column: "amount".into(),
                        factor: None,
                    },
                    QualityRule::Range {
                        column: "day".into(),
                        min: None,
                        max: Some("2026-01-31".into()),
                    },
                ],
            )
            .unwrap();
        assert_eq!(report.rows, 5);
        let failed: Vec<u64> = report.results.iter().map(|r| r.failed).collect();
        assert_eq!(failed, vec![2, 2, 1, 1, 2, 1, 1]);
        assert_eq!(
            report.results[0].examples,
            vec![(3, "(빈 값)".into()), (5, "  ".into())]
        );
        assert_eq!(
            report.results[1]
                .examples
                .iter()
                .map(|e| e.0)
                .collect::<Vec<_>>(),
            vec![2, 3]
        );
        assert_eq!(report.results[3].examples, vec![(4, "B-9".into())]);
        assert_eq!(
            report.failed_rows, 4,
            "every row but the first breaks something"
        );
    }

    #[test]
    fn keeps_the_failing_rows_with_their_reasons() {
        let mut s = store();
        let rules = [
            QualityRule::NotEmpty {
                column: "region".into(),
            },
            QualityRule::Range {
                column: "amount".into(),
                min: None,
                max: Some("1000".into()),
            },
        ];
        let info = s
            .save_quality_failures("orders", &rules, "orders_issues")
            .unwrap();
        assert_eq!(info.rows, 3);
        let (_, rows, _) = s
            .rows(
                "SELECT 원본_행, 위반_규칙 FROM orders_issues ORDER BY 원본_행",
                &[],
                10,
            )
            .unwrap();
        assert_eq!(
            rows[0],
            vec![
                Scalar::Number(3.0),
                Scalar::Text("region: 비어 있지 않음".into())
            ]
        );
        assert_eq!(
            rows[1],
            vec![Scalar::Number(4.0), Scalar::Text("amount: ≤ 1000".into())]
        );
        assert!(s.save_quality_failures("orders", &rules, "orders").is_err());
    }

    #[test]
    fn rejects_rules_that_cannot_apply() {
        let mut s = store();
        assert!(s
            .check_quality(
                "orders",
                &[QualityRule::NotEmpty {
                    column: "missing".into()
                }]
            )
            .is_err());
        assert!(s
            .check_quality(
                "orders",
                &[QualityRule::Outliers {
                    column: "region".into(),
                    factor: None
                }]
            )
            .is_err());
        assert!(s
            .check_quality(
                "orders",
                &[QualityRule::Range {
                    column: "region".into(),
                    min: Some("1".into()),
                    max: None
                }]
            )
            .is_err());
        assert!(s
            .check_quality(
                "orders",
                &[QualityRule::Pattern {
                    column: "code".into(),
                    pattern: "(".into()
                }]
            )
            .is_err());
        assert!(s.check_quality("orders", &[]).is_err());
    }
}
