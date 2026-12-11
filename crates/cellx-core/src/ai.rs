//! Questions about a data sheet for a language model running on this machine.
//!
//! This module only prepares and reads text; the request itself is made by
//! the app. What a model is told about a data sheet is its columns, a few
//! statistics per column and its first rows, never the whole table, and only
//! a model on this machine is talked to ([`check_local_endpoint`]).

use crate::data::{quote_ident, DataStore};
use crate::error::{CellxError, Result};
use crate::Scalar;

/// Rows of the data sheet shown to the model.
pub const SAMPLE_ROWS: usize = 20;
const MAX_CELL: usize = 60;

fn bad(message: impl Into<String>) -> CellxError {
    CellxError::Bridge(message.into())
}

/// The base address of a model server on this machine (Ollama, LM Studio,
/// llama.cpp…), without a trailing slash. Other hosts are refused: a data
/// sheet's rows must not leave the machine.
pub fn check_local_endpoint(address: &str) -> Result<String> {
    let trimmed = address.trim().trim_end_matches('/');
    let rest = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .ok_or_else(|| bad("AI 서버 주소는 http:// 또는 https:// 로 시작해야 합니다"))?;
    let host_port = rest.split('/').next().unwrap_or("");
    if host_port.contains('@') {
        return Err(bad("AI 서버 주소에 사용자 정보를 넣을 수 없습니다"));
    }
    let host = if let Some(v6) = host_port.strip_prefix('[') {
        v6.split(']').next().unwrap_or("")
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    if !matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1"
    ) {
        return Err(bad("로컬 AI는 이 PC(localhost, 127.0.0.1)의 서버에만 연결합니다. 데이터가 PC 밖으로 나가지 않게 하기 위해서입니다"));
    }
    // A path such as /v1 is the user's to give; the app appends the endpoint.
    Ok(trimmed.trim_end_matches("/v1").to_string())
}

fn cell(value: &Scalar) -> String {
    let text = match value {
        Scalar::Empty => String::new(),
        Scalar::Text(t) => t.clone(),
        other => other.display(),
    };
    let text = text.replace(['\n', '\r', '\t'], " ");
    if text.chars().count() > MAX_CELL {
        format!("{}…", text.chars().take(MAX_CELL).collect::<String>())
    } else {
        text
    }
}

/// A plain-text description of a data sheet for the model: its columns with
/// type and statistics, then its first [`SAMPLE_ROWS`] rows.
pub fn table_brief(store: &mut DataStore, table: &str) -> Result<String> {
    let profile = store.profile(table)?;
    let mut out = format!(
        "데이터 시트 \"{}\": {}행, {}열\n\n열:\n",
        profile.table,
        profile.row_count,
        profile.columns.len()
    );
    for c in &profile.columns {
        let range = match (&c.min, &c.max) {
            (Some(min), Some(max)) => format!(", 최솟값 {}, 최댓값 {}", cell(min), cell(max)),
            _ => String::new(),
        };
        out.push_str(&format!(
            "- {} ({}): 비어 있음 {}, 고유값 {}{range}\n",
            c.name,
            c.sql_type,
            c.null_count + c.empty_count,
            c.distinct_count
        ));
    }
    let info = store.table_info(table)?;
    let columns = info
        .columns
        .iter()
        .map(|c| quote_ident(&c.name))
        .collect::<Vec<_>>()
        .join(", ");
    let (_, rows, _) = store.rows(
        &format!(
            "SELECT {columns} FROM {} ORDER BY _rid LIMIT {SAMPLE_ROWS}",
            quote_ident(&info.name)
        ),
        &[],
        SAMPLE_ROWS,
    )?;
    out.push_str(&format!("\n처음 {}행 (탭으로 구분):\n", rows.len()));
    out.push_str(
        &info
            .columns
            .iter()
            .map(|c| c.name.clone())
            .collect::<Vec<_>>()
            .join("\t"),
    );
    out.push('\n');
    for row in rows {
        out.push_str(&row.iter().map(cell).collect::<Vec<_>>().join("\t"));
        out.push('\n');
    }
    Ok(out)
}

/// What the model is asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AskMode {
    /// Answer about the data in words.
    Explain,
    /// Write one DuckDB SELECT that answers the question.
    Sql,
}

/// The chat messages (role, content) for a question about a data sheet.
pub fn messages(table: &str, brief: &str, question: &str, mode: AskMode) -> Vec<(String, String)> {
    let system = match mode {
        AskMode::Explain => "당신은 스프레드시트 데이터 분석을 돕는 조수입니다. 주어진 데이터 시트의 열 정보, 통계, 처음 몇 행만 보고 답합니다. \
             표본에 없는 내용은 추측하지 말고, 전체 데이터를 봐야 알 수 있는 것은 그렇다고 말한 뒤 확인할 방법(필터, 피벗, SQL)을 제안하세요. \
             질문한 언어로 간결하게 답하세요."
            .to_string(),
        AskMode::Sql => format!(
            "당신은 DuckDB SQL을 쓰는 조수입니다. 질문에 답하는 SELECT 문 하나를 씁니다. \
             테이블 이름은 \"{table}\"이고, 열 이름은 큰따옴표로 감싸세요. _rid 열은 쓰지 마세요. \
             데이터를 바꾸는 문장은 쓰지 말고, SQL은 ```sql 코드 블록 하나에 넣은 뒤 한두 문장으로 설명하세요."
        ),
    };
    vec![
        ("system".to_string(), system),
        (
            "user".to_string(),
            format!("{brief}\n질문: {}", question.trim()),
        ),
    ]
}

/// The SQL in a model's answer: the first ```sql block, else the first block,
/// else the answer itself when it starts with SELECT or WITH.
pub fn extract_sql(answer: &str) -> Option<String> {
    let blocks: Vec<&str> = answer.split("```").collect();
    let mut candidates: Vec<String> = Vec::new();
    for (i, block) in blocks.iter().enumerate() {
        if i % 2 == 1 {
            let (lang, body) = block.split_once('\n').unwrap_or(("", block));
            let lang = lang.trim().to_ascii_lowercase();
            let body = body.trim().to_string();
            if lang == "sql" || lang == "duckdb" {
                candidates.insert(0, body);
            } else {
                candidates.push(format!("{lang}\n{body}").trim().to_string());
            }
        }
    }
    let trimmed = answer.trim();
    let first = trimmed
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    if candidates.is_empty() && (first == "SELECT" || first == "WITH") {
        candidates.push(trimmed.to_string());
    }
    candidates
        .into_iter()
        .map(|s| s.trim().trim_end_matches(';').trim().to_string())
        .find(|s| {
            let w = s
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_uppercase();
            w == "SELECT" || w == "WITH"
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talks_only_to_this_machine() {
        assert_eq!(
            check_local_endpoint("http://localhost:11434/").unwrap(),
            "http://localhost:11434"
        );
        assert_eq!(
            check_local_endpoint("http://127.0.0.1:1234/v1").unwrap(),
            "http://127.0.0.1:1234"
        );
        assert_eq!(
            check_local_endpoint("http://[::1]:8080").unwrap(),
            "http://[::1]:8080"
        );
        assert!(check_local_endpoint("https://api.example.com/v1").is_err());
        assert!(check_local_endpoint("http://localhost.example.com").is_err());
        assert!(check_local_endpoint("http://user@localhost:11434").is_err());
        assert!(check_local_endpoint("ftp://localhost").is_err());
    }

    #[test]
    fn describes_a_data_sheet_with_a_sample() {
        let mut s = DataStore::open_in_memory().unwrap();
        s.create_table_from_sql(
            "sales",
            "SELECT * FROM (VALUES ('서울', 10.5), ('부산', NULL)) AS t(region, amount)",
        )
        .unwrap();
        let brief = table_brief(&mut s, "sales").unwrap();
        assert!(brief.contains("데이터 시트 \"sales\": 2행, 2열"), "{brief}");
        assert!(
            brief.contains(
                "- amount (DECIMAL(3,1)): 비어 있음 1, 고유값 1, 최솟값 10.5, 최댓값 10.5"
            ),
            "{brief}"
        );
        assert!(
            brief.contains("region\tamount\n서울\t10.5\n부산\t\n"),
            "{brief}"
        );
        assert!(!brief.contains("_rid"));
    }

    #[test]
    fn finds_the_sql_in_an_answer() {
        assert_eq!(
            extract_sql("이렇게 하면 됩니다:\n```sql\nSELECT \"region\", sum(\"amount\") FROM \"sales\" GROUP BY 1;\n```\n지역별 합계입니다."),
            Some("SELECT \"region\", sum(\"amount\") FROM \"sales\" GROUP BY 1".into())
        );
        assert_eq!(
            extract_sql("```\nWITH t AS (SELECT 1) SELECT * FROM t\n```"),
            Some("WITH t AS (SELECT 1) SELECT * FROM t".into())
        );
        assert_eq!(extract_sql("SELECT 1"), Some("SELECT 1".into()));
        assert_eq!(extract_sql("```sql\nDELETE FROM sales\n```"), None);
        assert_eq!(extract_sql("모르겠습니다"), None);
    }
}
