//! Failure notices to a chat webhook (Slack, Teams, or plain JSON).
//!
//! The address is a secret: it lives in the OS credential store (or the
//! `CELLX_SECRET_<KEY>` environment variables), never in the project, the
//! history or a log. Only the report's name, status, the failing step, the
//! error text and the computer's name are sent. A webhook that cannot be
//! reached never changes a run's result.

use std::time::Duration;

use cellx_core::report::{NotifyWhen, Webhook, WebhookKind};
use serde_json::{json, Value};

use crate::runner::{RunRecord, RunStatus, StepStatus};
use crate::Credentials;

/// The fixed origin a webhook address is saved under. The address is the
/// secret itself and is only ever sent to itself, so there is no other
/// origin to pin it to.
pub const WEBHOOK_ORIGIN: &str = "webhook";

const TIMEOUT: Duration = Duration::from_secs(10);
const RETRY_WAIT: Duration = Duration::from_secs(2);

/// Whether a run with `status` is announced.
pub fn should_notify(when: NotifyWhen, status: RunStatus) -> bool {
    match status {
        // Nothing ran: not a failure and not worth a message.
        RunStatus::Skipped => false,
        RunStatus::Succeeded | RunStatus::Warning => when == NotifyWhen::Always,
        RunStatus::Failed | RunStatus::Partial | RunStatus::Missed => true,
    }
}

fn status_label(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Succeeded => "성공",
        RunStatus::Warning => "경고와 함께 성공",
        RunStatus::Failed => "실패",
        RunStatus::Partial => "일부만 완료",
        RunStatus::Skipped => "건너뜀",
        RunStatus::Missed => "놓침",
    }
}

fn status_key(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Succeeded => "succeeded",
        RunStatus::Warning => "warning",
        RunStatus::Failed => "failed",
        RunStatus::Partial => "partial",
        RunStatus::Skipped => "skipped",
        RunStatus::Missed => "missed",
    }
}

/// The name of this computer, for the message.
pub fn computer_name() -> String {
    for var in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(v) = std::env::var(var) {
            if !v.trim().is_empty() {
                return v.trim().to_string();
            }
        }
    }
    std::fs::read_to_string("/etc/hostname").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "알 수 없음".into())
}

/// The failing step (first one that did not succeed), as `종류 대상: 문구`.
fn failed_step(record: &RunRecord) -> Option<String> {
    let step = record.steps.iter().find(|s| s.status == StepStatus::Failed)?;
    let mut text = if step.target.is_empty() { step.kind.clone() } else { format!("{} {}", step.kind, step.target) };
    if let Some(m) = &step.message {
        text.push_str(": ");
        text.push_str(m);
    }
    Some(text)
}

/// A few lines of text: what the Slack and Teams messages show.
pub fn summary_lines(record: &RunRecord, computer: &str) -> Vec<String> {
    let mut lines = vec![format!("CellX 자동 보고서 '{}': {}", record.report_name, status_label(record.status))];
    if let Some(step) = failed_step(record) {
        lines.push(format!("실패한 단계: {step}"));
    }
    if let Some(error) = &record.error {
        lines.push(format!("오류: {error}"));
    }
    lines.push(format!("컴퓨터: {computer}"));
    lines
}

/// The request body for `kind`. No data values, no paths of secrets.
pub fn payload(kind: WebhookKind, record: &RunRecord, computer: &str) -> Value {
    let lines = summary_lines(record, computer);
    match kind {
        WebhookKind::Slack => json!({ "text": lines.join("\n") }),
        WebhookKind::Teams => json!({
            "type": "message",
            "attachments": [{
                "contentType": "application/vnd.microsoft.card.adaptive",
                "content": {
                    "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
                    "type": "AdaptiveCard",
                    "version": "1.4",
                    "body": lines.iter().enumerate().map(|(i, l)| json!({
                        "type": "TextBlock",
                        "text": l,
                        "wrap": true,
                        "weight": if i == 0 { "Bolder" } else { "Default" },
                    })).collect::<Vec<_>>(),
                }
            }]
        }),
        WebhookKind::Json => json!({
            "app": "cellx",
            "report_id": record.report_id,
            "report_name": record.report_name,
            "status": status_key(record.status),
            "exit_code": record.exit_code,
            "failed_step": failed_step(record),
            "error": record.error,
            "computer": computer,
            "started_at": record.started_at,
            "run_id": record.run_id,
        }),
    }
}

/// An address may only be used when it is HTTPS without user info.
pub fn check_url(address: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(address.trim()).map_err(|_| "웹후크 주소가 올바르지 않습니다".to_string())?;
    if url.scheme() != "https" {
        return Err("웹후크 주소는 HTTPS여야 합니다".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("웹후크 주소에 사용자 정보를 넣을 수 없습니다".into());
    }
    Ok(url)
}

/// Where an error message may mention the target: the host only, never the
/// path (which usually holds the secret token).
fn host_of(url: &reqwest::Url) -> String {
    url.host_str().unwrap_or("?").to_string()
}

async fn post_once(client: &reqwest::Client, url: &reqwest::Url, body: &Value) -> Result<(), String> {
    let response = client.post(url.clone()).json(body).send().await.map_err(|e| {
        // reqwest's text may contain the full address.
        let kind = if e.is_timeout() { "시간 초과" } else if e.is_connect() { "연결 실패" } else { "전송 실패" };
        format!("{} 웹후크: {kind}", host_of(url))
    })?;
    let status = response.status();
    if status.is_success() {
        Ok(())
    } else {
        Err(format!("{} 웹후크: HTTP {}", host_of(url), status.as_u16()))
    }
}

/// Sends `body` to `address`: 10 seconds a try, one more try after a failure.
pub async fn post(address: &str, body: &Value) -> Result<(), String> {
    let url = check_url(address)?;
    let client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "HTTP 클라이언트를 만들 수 없습니다".to_string())?;
    match post_once(&client, &url, body).await {
        Ok(()) => Ok(()),
        Err(first) => {
            tokio::time::sleep(RETRY_WAIT).await;
            post_once(&client, &url, body).await.map_err(|second| if second == first { second } else { format!("{first}; 다시 시도: {second}") })
        }
    }
}

fn block_on<T>(future: impl std::future::Future<Output = T>) -> Result<T, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "웹후크를 보낼 실행 환경을 만들 수 없습니다".to_string())?;
    Ok(runtime.block_on(future))
}

fn address(webhook: &Webhook, credentials: &Credentials) -> Result<String, String> {
    match credentials.secret_for(Some(&webhook.credential_ref), WEBHOOK_ORIGIN) {
        Ok(Some(a)) if !a.trim().is_empty() => Ok(a),
        Ok(_) => Err("웹후크 주소가 저장되어 있지 않습니다".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// Announces `record` when the report's setting says so. `Ok(false)`: not
/// announced because the status does not call for it.
pub fn notify(webhook: &Webhook, record: &RunRecord, credentials: &Credentials) -> Result<bool, String> {
    if !should_notify(webhook.when, record.status) {
        return Ok(false);
    }
    let address = address(webhook, credentials)?;
    let body = payload(webhook.kind, record, &computer_name());
    block_on(post(&address, &body))??;
    Ok(true)
}

/// A test message ("시험 보내기"): same shape, a made-up successful run.
pub fn send_test(webhook: &Webhook, report_name: &str, credentials: &Credentials) -> Result<(), String> {
    let address = address(webhook, credentials)?;
    let mut record = RunRecord::new(std::path::Path::new(""), "manual", true);
    record.report_name = report_name.to_string();
    record.status = RunStatus::Succeeded;
    let mut body = payload(webhook.kind, &record, &computer_name());
    // Say it is a test in the visible text.
    match webhook.kind {
        WebhookKind::Slack => body["text"] = json!(format!("(시험) {}", body["text"].as_str().unwrap_or(""))),
        WebhookKind::Teams => body["attachments"][0]["content"]["body"][0]["text"] = json!(format!("(시험) CellX 자동 보고서 '{report_name}'")),
        WebhookKind::Json => body["test"] = json!(true),
    }
    block_on(post(&address, &body))?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::StepRecord;

    fn failed_record() -> RunRecord {
        let mut r = RunRecord::new(std::path::Path::new("/p.cellx"), "os-schedule", false);
        r.report_id = "daily".into();
        r.report_name = "매일 매출".into();
        r.status = RunStatus::Failed;
        r.exit_code = 4;
        r.error = Some("자격 증명 없음".into());
        r.steps.push(StepRecord { kind: "refresh".into(), target: "orders".into(), status: StepStatus::Failed, rows: None, ms: 5, message: Some("연결 거부".into()) });
        r
    }

    #[test]
    fn when_rules() {
        assert!(should_notify(NotifyWhen::Failure, RunStatus::Failed));
        assert!(should_notify(NotifyWhen::Failure, RunStatus::Partial));
        assert!(!should_notify(NotifyWhen::Failure, RunStatus::Succeeded));
        assert!(!should_notify(NotifyWhen::Failure, RunStatus::Warning));
        assert!(should_notify(NotifyWhen::Always, RunStatus::Succeeded));
        assert!(!should_notify(NotifyWhen::Always, RunStatus::Skipped));
        assert!(!should_notify(NotifyWhen::Failure, RunStatus::Skipped));
    }

    #[test]
    fn slack_text_has_name_step_error_computer() {
        let p = payload(WebhookKind::Slack, &failed_record(), "PC1");
        let text = p["text"].as_str().unwrap();
        assert!(text.contains("매일 매출") && text.contains("실패"));
        assert!(text.contains("refresh orders: 연결 거부"));
        assert!(text.contains("자격 증명 없음") && text.contains("PC1"));
    }

    #[test]
    fn teams_is_an_adaptive_card() {
        let p = payload(WebhookKind::Teams, &failed_record(), "PC1");
        assert_eq!(p["type"], "message");
        let body = p["attachments"][0]["content"]["body"].as_array().unwrap();
        assert!(body.len() >= 3);
        assert_eq!(body[0]["weight"], "Bolder");
    }

    #[test]
    fn json_has_machine_fields_and_no_project_path() {
        let p = payload(WebhookKind::Json, &failed_record(), "PC1");
        assert_eq!(p["status"], "failed");
        assert_eq!(p["exit_code"], 4);
        assert_eq!(p["report_id"], "daily");
        assert!(!p.to_string().contains("/p.cellx"));
    }

    #[test]
    fn only_https_without_user_info() {
        assert!(check_url("https://hooks.example.com/x").is_ok());
        assert!(check_url("http://hooks.example.com/x").is_err());
        assert!(check_url("https://u:p@hooks.example.com/x").is_err());
        assert!(check_url("nonsense").is_err());
    }

    #[test]
    fn error_text_never_has_the_address() {
        let url = check_url("https://hooks.example.com/secret-token").unwrap();
        assert_eq!(host_of(&url), "hooks.example.com");
        let err = block_on(post_once(&reqwest::Client::new(), &reqwest::Url::parse("https://127.0.0.1:9/secret-token").unwrap(), &json!({}))).unwrap().unwrap_err();
        assert!(!err.contains("secret-token"), "{err}");
    }

    #[test]
    fn missing_address_is_reported_not_sent() {
        let wh = Webhook { kind: WebhookKind::Json, credential_ref: "hook1".into(), when: NotifyWhen::Failure };
        let creds = Credentials::env_only(|_| None);
        let err = notify(&wh, &failed_record(), &creds).unwrap_err();
        assert!(err.contains("저장되어 있지 않습니다"));
        // Not announced at all: no lookup, no error.
        let mut ok = failed_record();
        ok.status = RunStatus::Succeeded;
        assert_eq!(notify(&wh, &ok, &creds), Ok(false));
    }
}
