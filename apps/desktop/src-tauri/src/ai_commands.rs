//! Local AI: questions about a data sheet for a model server on this machine
//! (Ollama, LM Studio, llama.cpp server), through the OpenAI-compatible API
//! they all offer. Only localhost is reached (see `cellx_core::ai`).

use cellx_core::ai::{self, AskMode};
use serde::Serialize;
use tauri::State;

use crate::commands::AppState;

type CmdResult<T> = Result<T, String>;

const PREVIEW_ROWS: usize = 50;

fn client(timeout_secs: u64) -> CmdResult<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(timeout_secs))
        // A redirect could lead off this machine.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())
}

fn not_running(e: reqwest::Error, base: &str) -> String {
    if e.is_connect() {
        format!("{base}에서 AI 서버가 응답하지 않습니다. Ollama나 LM Studio를 실행했는지 확인하세요.")
    } else if e.is_timeout() {
        "AI 서버의 응답이 너무 오래 걸립니다. 더 작은 모델을 고르거나 질문을 줄여 보세요.".into()
    } else {
        format!("AI 서버에 요청하지 못했습니다: {e}")
    }
}

/// The models the server offers.
#[tauri::command]
pub async fn ai_models(endpoint: String) -> CmdResult<Vec<String>> {
    let base = ai::check_local_endpoint(&endpoint).map_err(|e| e.to_string())?;
    let http = client(10)?;
    let response = http.get(format!("{base}/v1/models")).send().await.map_err(|e| not_running(e, &base))?;
    if response.status().is_success() {
        let body: serde_json::Value = response.json().await.map_err(|e| e.to_string())?;
        let mut names: Vec<String> = body["data"]
            .as_array()
            .map(|list| list.iter().filter_map(|m| m["id"].as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        names.sort();
        return Ok(names);
    }
    // Older Ollama versions have only their own listing.
    let body: serde_json::Value = http
        .get(format!("{base}/api/tags"))
        .send()
        .await
        .map_err(|e| not_running(e, &base))?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    Ok(body["models"]
        .as_array()
        .map(|list| list.iter().filter_map(|m| m["name"].as_str().map(str::to_string)).collect())
        .unwrap_or_default())
}

#[derive(Serialize)]
pub struct AiAnswer {
    pub answer: String,
    /// The query the model wrote (SQL mode), checked to be a single SELECT.
    pub sql: Option<String>,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// Why the query could not be shown.
    pub sql_error: Option<String>,
}

/// Asks the model about a data sheet. The model sees the sheet's columns,
/// statistics and first rows; in SQL mode its query is checked and previewed,
/// never run as anything but a read-only SELECT.
#[tauri::command]
pub async fn ai_ask(
    state: State<'_, AppState>,
    endpoint: String,
    model: String,
    table: String,
    question: String,
    mode: AskMode,
) -> CmdResult<AiAnswer> {
    let base = ai::check_local_endpoint(&endpoint).map_err(|e| e.to_string())?;
    if model.trim().is_empty() {
        return Err("모델을 고르세요".into());
    }
    if question.trim().is_empty() {
        return Err("질문을 입력하세요".into());
    }
    let brief = {
        let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
        ai::table_brief(book.wb.data(), &table).map_err(|e| e.to_string())?
    };
    let messages: Vec<serde_json::Value> = ai::messages(&table, &brief, &question, mode)
        .into_iter()
        .map(|(role, content)| serde_json::json!({ "role": role, "content": content }))
        .collect();
    let body = serde_json::json!({ "model": model, "messages": messages, "temperature": 0.2, "stream": false });
    let response = client(300)?
        .post(format!("{base}/v1/chat/completions"))
        .json(&body)
        .send()
        .await
        .map_err(|e| not_running(e, &base))?;
    let status = response.status();
    let reply: serde_json::Value = response.json().await.map_err(|e| format!("AI 서버의 응답을 읽지 못했습니다: {e}"))?;
    if !status.is_success() {
        let detail = reply["error"]["message"].as_str().or_else(|| reply["error"].as_str()).unwrap_or("");
        return Err(format!("AI 서버 오류 (HTTP {status}): {detail}"));
    }
    let answer = reply["choices"][0]["message"]["content"].as_str().unwrap_or("").trim().to_string();
    let mut out = AiAnswer { answer, sql: None, columns: Vec::new(), rows: Vec::new(), sql_error: None };
    if mode == AskMode::Sql {
        match ai::extract_sql(&out.answer) {
            None => out.sql_error = Some("답변에서 SELECT 문을 찾지 못했습니다".into()),
            Some(sql) => {
                let mut book = state.0.lock().map_err(|_| "내부 상태를 잠글 수 없습니다".to_string())?;
                let preview = book
                    .wb
                    .data()
                    .validate_user_select(&sql)
                    .and_then(|_| book.wb.data().rows(&sql, &[], PREVIEW_ROWS));
                match preview {
                    Ok((columns, rows, _)) => {
                        out.columns = columns;
                        out.rows = rows
                            .into_iter()
                            .map(|r| r.into_iter().map(|v| match v {
                                cellx_core::Scalar::Text(t) => t,
                                other => other.display(),
                            }).collect())
                            .collect();
                    }
                    Err(e) => out.sql_error = Some(e.to_string()),
                }
                out.sql = Some(sql);
            }
        }
    }
    Ok(out)
}
