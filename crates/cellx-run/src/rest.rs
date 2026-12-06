//! REST API connections: a JSON array (possibly over several pages) as a
//! temporary CSV the data store imports.

use cellx_core::project::SavedConnector;

use crate::{failed, Credentials, RefreshError, Result};

const MAX_API_RESPONSE_BYTES: usize = 50 * 1024 * 1024;
const MAX_API_ROWS: usize = 250_000;

/// The scheme, host and port a token was entered for. The token is sent only
/// there: a project file names the URL, so a changed or shared project must not
/// be able to send a saved token somewhere else.
pub fn url_origin(url: &reqwest::Url) -> String {
    url.origin().ascii_serialization()
}

/// A token may travel over plain HTTP only to this machine.
pub fn may_carry_token(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        || matches!(url.host_str(), Some("localhost") | Some("127.0.0.1") | Some("[::1]") | Some("::1"))
}

fn api_rows(payload: serde_json::Value, path: &str) -> Result<Vec<serde_json::Map<String, serde_json::Value>>> {
    let mut value = &payload;
    if !path.trim().is_empty() {
        for segment in path.split('.').filter(|part| !part.is_empty()) {
            value = value.get(segment).ok_or_else(|| format!("JSON 경로 '{path}'를 찾을 수 없습니다"))?;
        }
    } else if !value.is_array() {
        value = value.get("data").or_else(|| value.get("results")).or_else(|| value.get("items"))
            .ok_or_else(|| "응답이 배열이 아닙니다. JSON 배열 경로를 지정해 주세요.".to_string())?;
    }
    let rows = value.as_array().ok_or_else(|| "지정한 JSON 경로의 값이 배열이 아닙니다".to_string())?;
    if rows.len() > MAX_API_ROWS { return Err(failed(format!("API 응답 행이 제한({MAX_API_ROWS})을 초과했습니다"))); }
    rows.iter().enumerate().map(|(index, row)| {
        row.as_object().cloned().ok_or_else(|| failed(format!("API 응답의 {}번째 행이 JSON 객체가 아닙니다", index + 1)))
    }).collect()
}
fn json_cell(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(value) => value.clone(),
        serde_json::Value::Number(value) => value.to_string(),
        serde_json::Value::Bool(value) => value.to_string(),
        other => other.to_string(),
    }
}
fn api_next_url(
    payload: &serde_json::Value,
    link_header: Option<&str>,
    current: &reqwest::Url,
) -> Result<Option<reqwest::Url>> {
    // RFC 8288 Link headers take precedence over vendor-specific JSON envelopes.
    let candidate = link_header.and_then(|header| {
        header.split(',').find_map(|part| {
            let (target, params) = part.trim().split_once(';')?;
            let is_next = params.split(';').any(|param| {
                param.trim().trim_matches('"').eq_ignore_ascii_case("rel=next")
                    || param.trim().eq_ignore_ascii_case("rel=\"next\"")
            });
            if !is_next { return None; }
            target.trim().strip_prefix('<')?.strip_suffix('>').map(str::to_owned)
        })
    }).or_else(|| {
        let candidates = [
            payload.pointer("/next"),
            payload.pointer("/next_url"),
            payload.pointer("/links/next"),
            payload.pointer("/pagination/next"),
            payload.pointer("/meta/next"),
        ];
        candidates.into_iter().flatten().find_map(|value| {
            if let Some(url) = value.as_str() {
                Some(url.to_owned())
            } else {
                value.get("href").or_else(|| value.get("url"))
                    .and_then(serde_json::Value::as_str).map(str::to_owned)
            }
        })
    });

    let Some(candidate) = candidate.filter(|value| !value.trim().is_empty()) else {
        return Ok(None);
    };
    // A cursor token is not a URL. Only follow values that are clearly URL references.
    let candidate = candidate.trim();
    if !(candidate.contains("://") || candidate.starts_with('/') || candidate.starts_with('?')
        || candidate.starts_with("./") || candidate.starts_with("../")) {
        return Ok(None);
    }
    let next = current.join(candidate)
        .map_err(|e| format!("API 다음 페이지 주소가 올바르지 않습니다: {e}"))?;
    if !matches!(next.scheme(), "http" | "https") || !next.username().is_empty() || next.password().is_some() {
        return Err("API 다음 페이지 주소는 사용자 정보가 없는 HTTP 또는 HTTPS URL이어야 합니다".into());
    }
    Ok(Some(next))
}

pub(crate) async fn fetch_api_to_temp(connector: &SavedConnector, credentials: &Credentials) -> Result<std::path::PathBuf> {
    const MAX_API_PAGES: usize = 100;
    let parsed = reqwest::Url::parse(&connector.path).map_err(|e| format!("API URL이 올바르지 않습니다: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("API 주소는 사용자 정보가 포함되지 않은 HTTP 또는 HTTPS URL이어야 합니다".into());
    }
    let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::limited(5)).build()
        .map_err(|e| format!("HTTP 클라이언트를 만들 수 없습니다: {e}"))?;
    let token = credentials.secret_for(connector.credential_ref.as_deref(), &url_origin(&parsed))?.filter(|token| !token.trim().is_empty());
    if token.is_some() && !may_carry_token(&parsed) {
        return Err("토큰은 HTTPS 주소로만 보냅니다 (이 PC의 localhost는 예외)".into());
    }

    let initial_origin = url_origin(&parsed);
    let mut next_url = Some(parsed);
    let mut visited = std::collections::HashSet::<String>::new();
    let mut total_bytes = 0usize;
    let mut rows = Vec::new();

    for page in 0..MAX_API_PAGES {
        let url = next_url.take().ok_or_else(|| "API 페이지 주소가 누락되었습니다".to_string())?;
        if !visited.insert(url.as_str().to_owned()) {
            return Err("API 페이지 연결에서 순환 참조가 감지되었습니다".into());
        }
        // A next-page link may point at another host. Never forward a saved bearer
        // token to a different origin, even when the endpoint advertises that URL.
        if token.is_some() && url_origin(&url) != initial_origin {
            return Err("API 다음 페이지가 다른 출처를 가리킵니다. 보안을 위해 Bearer 토큰을 전달하지 않았습니다.".into());
        }
        if token.is_some() && !may_carry_token(&url) {
            return Err("토큰은 HTTPS 주소로만 보냅니다 (이 PC의 localhost는 예외)".into());
        }

        let mut request = client.get(url.clone());
        if let Some(secret) = token.as_deref() {
            request = request.bearer_auth(secret);
        }
        let mut response = request.send().await.map_err(|e| format!("API 요청에 실패했습니다: {e}"))?;
        if !response.status().is_success() {
            let message = format!("API 응답 오류: HTTP {}", response.status());
            // 401 Unauthorized, 403 Forbidden: the token is missing, wrong or expired.
            if matches!(response.status().as_u16(), 401 | 403) {
                return Err(RefreshError::Auth(message));
            }
            return Err(failed(message));
        }
        if response.content_length().is_some_and(|size| total_bytes.saturating_add(size as usize) > MAX_API_RESPONSE_BYTES) {
            return Err("API 전체 페이지 응답이 50MB 제한을 초과했습니다".into());
        }
        let link_header = response.headers().get(reqwest::header::LINK)
            .and_then(|value| value.to_str().ok()).map(str::to_owned);
        // Read in chunks so responses without Content-Length cannot exceed the
        // aggregate 50 MiB limit while being buffered.
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| format!("API 응답을 읽지 못했습니다: {e}"))? {
            if total_bytes.saturating_add(body.len()).saturating_add(chunk.len()) > MAX_API_RESPONSE_BYTES {
                return Err("API 전체 페이지 응답이 50MB 제한을 초과했습니다".into());
            }
            body.extend_from_slice(&chunk);
        }
        total_bytes = total_bytes.saturating_add(body.len());
        let payload: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|e| format!("API 응답이 유효한 JSON이 아닙니다: {e}"))?;
        rows.extend(api_rows(payload.clone(), connector.query.as_deref().unwrap_or(""))?);
        if rows.len() > MAX_API_ROWS {
            return Err(failed(format!("API 전체 페이지 행이 제한({MAX_API_ROWS})을 초과했습니다")));
        }

        next_url = api_next_url(&payload, link_header.as_deref(), &url)?;
        if next_url.is_none() { break; }
        if page + 1 == MAX_API_PAGES {
            return Err(failed(format!("API 페이지 수가 제한({MAX_API_PAGES})을 초과했습니다")));
        }
    }

    if rows.is_empty() { return Err("API 응답에 가져올 행이 없습니다".into()); }
    let mut columns = Vec::<String>::new();
    for row in &rows {
        for key in row.keys() {
            if !columns.iter().any(|column| column == key) { columns.push(key.clone()); }
        }
    }
    if columns.is_empty() { return Err("API 응답에 열이 없습니다".into()); }
    let id = crate::refresh::TEMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("cellx-api-{}-{id}.csv", std::process::id()));
    let write_result = (|| -> Result<()> {
        let mut writer = csv::Writer::from_path(&path).map_err(|e| format!("API 임시 파일을 만들 수 없습니다: {e}"))?;
        writer.write_record(&columns).map_err(|e| format!("API 열 이름을 기록하지 못했습니다: {e}"))?;
        for row in &rows {
            let values = columns.iter().map(|column| row.get(column).map(json_cell).unwrap_or_default());
            writer.write_record(values).map_err(|e| format!("API 데이터를 기록하지 못했습니다: {e}"))?;
        }
        writer.flush().map_err(|e| format!("API 임시 파일을 저장하지 못했습니다: {e}"))?;
        Ok(())
    })();
    if let Err(error) = write_result { let _ = std::fs::remove_file(&path); return Err(error); }
    Ok(path)
}

#[cfg(test)]
mod remote_api_tests {
    use super::*;

    #[test]
    fn extracts_records_from_nested_json_path() {
        let payload = serde_json::json!({
            "data": { "items": [
                { "id": 1, "name": "alpha" },
                { "id": 2, "name": "beta" }
            ]}
        });
        let rows = api_rows(payload, "data.items").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("name").and_then(|v| v.as_str()), Some("alpha"));
    }

    #[test]
    fn accepts_top_level_array_without_path() {
        let payload = serde_json::json!([{ "value": 10 }]);
        let rows = api_rows(payload, "").unwrap();
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn rejects_missing_or_non_array_json_path() {
        let payload = serde_json::json!({ "data": { "item": { "id": 1 } } });
        assert!(api_rows(payload.clone(), "missing").is_err());
        assert!(api_rows(payload, "data.item").is_err());
    }

    #[test]
    fn tokens_go_only_to_https_or_this_machine() {
        let url = |s: &str| reqwest::Url::parse(s).unwrap();
        assert!(may_carry_token(&url("https://api.example.com/v1")));
        assert!(may_carry_token(&url("http://localhost:8080/x")));
        assert!(may_carry_token(&url("http://127.0.0.1/x")));
        assert!(!may_carry_token(&url("http://api.example.com/v1")));
        assert_eq!(url_origin(&url("https://api.example.com/v1/items?x=1")), "https://api.example.com");
        assert_ne!(url_origin(&url("https://api.example.com/")), url_origin(&url("https://api.example.com.evil.test/")));
        assert_ne!(url_origin(&url("https://api.example.com/")), url_origin(&url("https://api.example.com:8443/")));
    }

    #[test]
    fn serializes_nested_values_as_json_text() {
        let value = serde_json::json!({ "nested": [1, 2, 3] });
        assert_eq!(json_cell(&value), r#"{"nested":[1,2,3]}"#);
    }
}

#[cfg(test)]
mod pagination_tests {
    use super::*;

    #[test]
    fn follows_absolute_and_relative_json_next_links() {
        let current = reqwest::Url::parse("https://api.example.com/v1/items?page=1").unwrap();
        let payload = serde_json::json!({"next": "/v1/items?page=2"});
        let next = api_next_url(&payload, None, &current).unwrap().unwrap();
        assert_eq!(next.as_str(), "https://api.example.com/v1/items?page=2");

        let payload = serde_json::json!({"links": {"next": {"href": "https://api.example.com/v1/items?page=3"}}});
        let next = api_next_url(&payload, None, &current).unwrap().unwrap();
        assert_eq!(next.as_str(), "https://api.example.com/v1/items?page=3");
    }

    #[test]
    fn prefers_rfc_link_header_and_stops_without_next_url() {
        let current = reqwest::Url::parse("https://api.example.com/items?page=1").unwrap();
        let payload = serde_json::json!({"next": "/json-next"});
        let next = api_next_url(&payload, Some("</items?page=2>; rel=\"next\", </items?page=9>; rel=\"last\""), &current)
            .unwrap().unwrap();
        assert_eq!(next.as_str(), "https://api.example.com/items?page=2");

        let payload = serde_json::json!({"next": null, "data": []});
        assert!(api_next_url(&payload, None, &current).unwrap().is_none());
    }

    #[test]
    fn ignores_opaque_cursors_and_rejects_unsafe_next_urls() {
        let current = reqwest::Url::parse("https://api.example.com/items").unwrap();
        let payload = serde_json::json!({"next": "eyJjdXJzb3IiOiIxMjMifQ=="});
        assert!(api_next_url(&payload, None, &current).unwrap().is_none());

        let payload = serde_json::json!({"next": "file:///etc/passwd"});
        assert!(api_next_url(&payload, None, &current).is_err());

        let payload = serde_json::json!({"next": "https://user:pass@example.com/items"});
        assert!(api_next_url(&payload, None, &current).is_err());
    }
}
