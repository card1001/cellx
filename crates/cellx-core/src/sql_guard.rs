//! Read-only check of a user's SQL (`docs/design/sql-editor.md` 4.1).
//!
//! DuckDB parses the statement (`json_serialize_sql`) and this module walks
//! the parse tree: only one SELECT, reading only data sheets of this store
//! (or the statement's own CTEs), with no table function, parameter or
//! function that reaches files, the environment or settings. A quoted name
//! such as `FROM 'a.csv'` is a `BASE_TABLE` in the tree that DuckDB would
//! turn into a file read (a replacement scan); requiring every base table to
//! be an existing data sheet is what stops it.

use serde::Serialize;
use serde_json::Value;

use crate::error::{CellxError, Result};

/// What a checked SELECT reads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SqlAnalysis {
    /// Data sheets read (canonical spelling), CTEs excluded, first-seen order, no repeats.
    pub tables: Vec<String>,
    /// CTE names defined by the statement, in order, no repeats.
    pub ctes: Vec<String>,
}

/// Scalar functions refused anywhere in the statement. Table functions are
/// refused as a class (`TABLE_FUNCTION`). Kept in step with the DuckDB
/// version by the `forbidden_function_watch` test.
pub const FORBIDDEN_FUNCTIONS: &[&str] = &["getenv", "current_setting", "query", "query_table"];

/// Whether a function name may not appear in user SQL.
pub fn is_forbidden_function(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.starts_with("read_") || FORBIDDEN_FUNCTIONS.contains(&name.as_str())
}

/// The statement without surrounding whitespace and trailing `;`s (step 1).
pub fn trim_statement(sql: &str) -> Result<&str> {
    let mut s = sql.trim();
    while let Some(rest) = s.strip_suffix(';') {
        s = rest.trim_end();
    }
    if s.is_empty() {
        return Err(CellxError::UnsafeSql("SQL이 비어 있습니다".into()));
    }
    Ok(s)
}

/// Steps 2-5 on the output of `json_serialize_sql`. `resolve` maps a name to
/// the canonical name of an existing data sheet.
pub fn analyze_json(json: &str, resolve: impl Fn(&str) -> Option<String>) -> Result<SqlAnalysis> {
    analyze_json_in_scope(json, &[], resolve)
}

/// Like `analyze_json`, with `outer` CTE names visible to the whole statement
/// (a pipeline SQL step's `input`). They hide data sheets of the same name and
/// are not listed in `ctes`.
pub fn analyze_json_in_scope(
    json: &str,
    outer: &[&str],
    resolve: impl Fn(&str) -> Option<String>,
) -> Result<SqlAnalysis> {
    let parsed: Value =
        serde_json::from_str(json).map_err(|e| CellxError::UnsafeSql(e.to_string()))?;
    if parsed.get("error").and_then(Value::as_bool) == Some(true) {
        let message = parsed
            .get("error_message")
            .and_then(Value::as_str)
            .unwrap_or("SELECT 문만 실행할 수 있습니다");
        return Err(CellxError::UnsafeSql(message.to_string()));
    }
    let statements = parsed
        .get("statements")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    match statements.len() {
        0 => {
            return Err(CellxError::UnsafeSql(
                "SELECT 문만 실행할 수 있습니다".into(),
            ))
        }
        1 => {}
        _ => {
            return Err(CellxError::UnsafeSql(
                "여러 문장은 실행할 수 없습니다".into(),
            ))
        }
    }
    let scope = outer.iter().map(|name| name.to_string()).collect();
    let mut walker = Walker {
        resolve: &resolve,
        scope,
        out: SqlAnalysis::default(),
    };
    walker.walk(&statements[0])?;
    Ok(walker.out)
}

struct Walker<'a, F: Fn(&str) -> Option<String>> {
    resolve: &'a F,
    /// CTE names visible at the current node (innermost last).
    scope: Vec<String>,
    out: SqlAnalysis,
}

impl<F: Fn(&str) -> Option<String>> Walker<'_, F> {
    fn walk(&mut self, v: &Value) -> Result<()> {
        match v {
            Value::Array(items) => items.iter().try_for_each(|item| self.walk(item)),
            Value::Object(map) => {
                self.check_node(map)?;
                let ctes = cte_entries(map);
                let base = self.scope.len();
                // A CTE sees itself (recursive) and the CTEs before it.
                for (name, body) in &ctes {
                    self.scope.push(name.clone());
                    if !self.out.ctes.iter().any(|c| c.eq_ignore_ascii_case(name)) {
                        self.out.ctes.push(name.clone());
                    }
                    self.walk(body)?;
                }
                for (key, value) in map {
                    if key == "cte_map" {
                        continue;
                    }
                    self.walk(value)?;
                }
                self.scope.truncate(base);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn check_node(&mut self, map: &serde_json::Map<String, Value>) -> Result<()> {
        let ty = map.get("type").and_then(Value::as_str).unwrap_or("");
        let class = map.get("class").and_then(Value::as_str).unwrap_or("");
        if class == "PARAMETER" || ty.ends_with("_PARAMETER") {
            return Err(CellxError::UnsafeSql(
                "매개변수(?, $1)는 쓸 수 없습니다 (DQUERY에서는 셀 참조로 값을 넣으세요)".into(),
            ));
        }
        if class.is_empty() {
            match ty {
                "TABLE_FUNCTION" => {
                    return Err(CellxError::UnsafeSql(
                        "파일을 읽는 테이블 함수(read_csv 등)는 사용할 수 없습니다".into(),
                    ))
                }
                "SHOW_REF" => {
                    return Err(CellxError::UnsafeSql(
                        "DESCRIBE·SUMMARIZE·SHOW는 쓸 수 없습니다".into(),
                    ))
                }
                "BASE_TABLE" => return self.check_base_table(map),
                _ => {}
            }
        }
        if let Some(name) = map.get("function_name").and_then(Value::as_str) {
            if is_forbidden_function(name) {
                return Err(CellxError::UnsafeSql(format!(
                    "함수 {name}()은(는) 쓸 수 없습니다"
                )));
            }
        }
        Ok(())
    }

    fn check_base_table(&mut self, map: &serde_json::Map<String, Value>) -> Result<()> {
        let field = |k: &str| map.get(k).and_then(Value::as_str).unwrap_or("");
        let (catalog, schema, name) = (
            field("catalog_name"),
            field("schema_name"),
            field("table_name"),
        );
        if looks_like_path(name) {
            return Err(CellxError::UnsafeSql(format!(
                "'{name}'은(는) 데이터 시트가 아닙니다. 파일은 데이터 → 가져오기로 여세요"
            )));
        }
        // DuckDB 2.0 also gives the dotted name as `qualified_name.path`.
        let path_len = map
            .get("qualified_name")
            .and_then(|q| q.get("path"))
            .and_then(Value::as_array)
            .map_or(1, Vec::len);
        let qualified = !catalog.is_empty()
            || !(schema.is_empty() || schema.eq_ignore_ascii_case("main"))
            || path_len > 2;
        if qualified {
            let full = [catalog, schema, name]
                .iter()
                .filter(|p| !p.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(".");
            return Err(CellxError::UnsafeSql(format!(
                "데이터 시트 이름만 쓸 수 있습니다: {full}"
            )));
        }
        if schema.is_empty() && self.scope.iter().any(|c| c.eq_ignore_ascii_case(name)) {
            return Ok(());
        }
        let canonical = if name.to_ascii_lowercase().starts_with("_cellx_") {
            None
        } else {
            (self.resolve)(name)
        };
        match canonical {
            Some(table) => {
                if !self.out.tables.contains(&table) {
                    self.out.tables.push(table);
                }
                Ok(())
            }
            None => Err(CellxError::UnsafeSql(format!(
                "데이터 시트 '{name}'가 없습니다"
            ))),
        }
    }
}

/// `(name, body)` of each CTE a query node defines, in order.
fn cte_entries(map: &serde_json::Map<String, Value>) -> Vec<(String, &Value)> {
    let Some(entries) = map
        .get("cte_map")
        .and_then(|c| c.get("map"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|e| Some((e.get("key")?.as_str()?.to_string(), e.get("value")?)))
        .collect()
}

/// A name DuckDB would read as a file or URL rather than a table.
fn looks_like_path(name: &str) -> bool {
    name.contains(['/', '\\', '.', ':', '*', '?'])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimming_the_statement() {
        assert_eq!(trim_statement("  SELECT 1 ; ;\n").unwrap(), "SELECT 1");
        assert!(trim_statement(" ; ").is_err());
    }

    #[test]
    fn forbidden_names() {
        assert!(is_forbidden_function("GETENV"));
        assert!(is_forbidden_function("read_text"));
        assert!(!is_forbidden_function("sum"));
        assert!(!is_forbidden_function("thread_count"));
    }

    #[test]
    fn path_like_names() {
        assert!(looks_like_path("a.csv"));
        assert!(looks_like_path("/etc/passwd"));
        assert!(looks_like_path("https://x/y"));
        assert!(!looks_like_path("매출_2026"));
    }
}
