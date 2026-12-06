//! The `run` command line, shared by the app's executable (`CellX run …`)
//! and the development tool (`cellx run …`).
//!
//! ```text
//! run <프로젝트.cellx> [--report 이름] [--no-save] [--out-dir 폴더]
//!     [--if-open readonly|skip] [--timeout 2h] [--dry-run] [--json] [--log 파일]
//!     [--trigger cli|os-schedule|app-schedule]
//! ```
//! The exit code is the run's ([`crate::runner::exit`]); 2 for bad arguments.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use crate::runner::{exit, run, IfOpen, RunOptions, RunRecord, StepStatus, Trigger};

pub const USAGE: &str = "사용법: run <프로젝트.cellx> [--report 이름] [--no-save] [--out-dir 폴더] [--if-open readonly|skip]\n\
        \x20       [--timeout 2h] [--dry-run] [--json] [--log 파일] [--trigger cli|os-schedule|app-schedule]";

/// A parsed command line.

pub struct CliArgs {
    pub project: PathBuf,
    pub options: RunOptions,
    pub json: bool,
    pub log: Option<PathBuf>,
}

/// `90`, `30s`, `15m`, `2h`, `1h30m`: seconds when there is no unit.
pub fn parse_duration(text: &str) -> Result<Duration, String> {
    let bad = || format!("시간 제한을 읽을 수 없습니다: {text} (예: 90, 30s, 15m, 2h, 1h30m)");
    let text = text.trim();
    if text.is_empty() {
        return Err(bad());
    }
    let mut total = 0u64;
    let mut number = String::new();
    let mut seen_unit = false;
    for c in text.chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let n: u64 = number.parse().map_err(|_| bad())?;
        number.clear();
        total = total
            .checked_add(n.checked_mul(match c.to_ascii_lowercase() {
                's' => 1,
                'm' => 60,
                'h' => 3600,
                _ => return Err(bad()),
            }).ok_or_else(bad)?)
            .ok_or_else(bad)?;
        seen_unit = true;
    }
    if !number.is_empty() {
        if seen_unit {
            return Err(bad());
        }
        total = number.parse().map_err(|_| bad())?;
    }
    if total == 0 {
        return Err(bad());
    }
    Ok(Duration::from_secs(total))
}

/// Parses the arguments after `run`.
pub fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<CliArgs, String> {
    let mut args = args.into_iter();
    let mut project: Option<PathBuf> = None;
    let mut options = RunOptions::new();
    let (mut json, mut log) = (false, None);
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} 다음에 값이 필요합니다"));
        match arg.as_str() {
            "--report" => options.report = Some(value("--report")?),
            "--no-save" => options.save = Some(false),
            "--out-dir" => options.out_dir = Some(PathBuf::from(value("--out-dir")?)),
            "--if-open" => {
                options.if_open = match value("--if-open")?.as_str() {
                    "readonly" => IfOpen::ReadOnly,
                    "skip" => IfOpen::Skip,
                    other => return Err(format!("--if-open은 readonly 또는 skip입니다: {other}")),
                }
            }
            "--timeout" => options.timeout = parse_duration(&value("--timeout")?)?,
            "--dry-run" => options.dry_run = true,
            "--json" => json = true,
            "--log" => log = Some(PathBuf::from(value("--log")?)),
            "--trigger" => {
                options.trigger = match value("--trigger")?.as_str() {
                    "cli" => Trigger::Cli,
                    "os-schedule" => Trigger::OsSchedule,
                    "app-schedule" => Trigger::AppSchedule,
                    other => return Err(format!("--trigger는 cli, os-schedule, app-schedule 중 하나입니다: {other}")),
                }
            }
            flag if flag.starts_with("--") => return Err(format!("알 수 없는 옵션입니다: {flag}")),
            _ => {
                if project.replace(PathBuf::from(&arg)).is_some() {
                    return Err("프로젝트 파일은 하나만 줄 수 있습니다".into());
                }
            }
        }
    }
    let project = project.ok_or("프로젝트 파일을 알려 주세요")?;
    Ok(CliArgs { project, options, json, log })
}

fn step_mark(s: StepStatus) -> &'static str {
    match s {
        StepStatus::Ok => "✓",
        StepStatus::Warning => "!",
        StepStatus::Failed => "✗",
    }
}

/// The human-readable report of a run, one line per step and output.
pub fn format_record(r: &RunRecord) -> String {
    let mut out = String::new();
    let dry = if r.dry_run { " (점검만)" } else { "" };
    out.push_str(&format!("{} [{}]{dry}: {:?}, 종료 코드 {}\n", r.report_name, r.project, r.status, r.exit_code));
    for s in &r.steps {
        out.push_str(&format!("  {} {} {}", step_mark(s.status), s.kind, s.target));
        if let Some(rows) = s.rows {
            out.push_str(&format!(" · {rows}행"));
        }
        out.push_str(&format!(" · {}ms", s.ms));
        if let Some(m) = &s.message {
            out.push_str(&format!(" — {m}"));
        }
        out.push('\n');
    }
    for o in &r.outputs {
        out.push_str(&format!("  → {}{}\n", o.path, if o.written { "" } else { " (쓰지 않음)" }));
        if let Some(e) = &o.error {
            out.push_str(&format!("    {e}\n"));
        }
    }
    if let Some(n) = &r.save_note {
        out.push_str(&format!("  {n}\n"));
    }
    for p in &r.problems {
        out.push_str(&format!("  문제: {p:?}\n"));
    }
    if let Some(e) = &r.error {
        out.push_str(&format!("  오류: {e}\n"));
    }
    out
}

/// Runs the command with the arguments after `run`, prints the result, and
/// returns the process's exit code.
pub fn cli_main<I: IntoIterator<Item = String>>(args: I) -> i32 {
    let wanted_help = |a: &String| a == "--help" || a == "-h";
    let args: Vec<String> = args.into_iter().collect();
    if args.iter().any(wanted_help) {
        println!("{USAGE}");
        return exit::OK;
    }
    let parsed = match parse_args(args) {
        Ok(p) => p,
        Err(message) => {
            eprintln!("{message}\n{USAGE}");
            return exit::INVALID;
        }
    };
    let record = run(&parsed.project, &parsed.options);
    let text = if parsed.json { serde_json::to_string_pretty(&record).unwrap_or_default() + "\n" } else { format_record(&record) };
    print!("{text}");
    let _ = std::io::stdout().flush();
    if let Some(path) = &parsed.log {
        let line = format!("{} {}", record.started_at, text);
        let written = std::fs::OpenOptions::new().create(true).append(true).open(path).and_then(|mut f| f.write_all(line.as_bytes()));
        if let Err(e) = written {
            eprintln!("로그 파일을 쓰지 못했습니다: {}: {e}", path.display());
        }
    }
    record.exit_code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("90").unwrap(), Duration::from_secs(90));
        assert_eq!(parse_duration("2h").unwrap(), Duration::from_secs(7200));
        assert_eq!(parse_duration("1h30m").unwrap(), Duration::from_secs(5400));
        assert_eq!(parse_duration("15M").unwrap(), Duration::from_secs(900));
        for bad in ["", "0", "h", "1x", "1h30", "-5"] {
            assert!(parse_duration(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn arguments() {
        let p = parse_args(a(&["x.cellx", "--report", "daily", "--no-save", "--if-open", "skip", "--timeout", "10m", "--dry-run", "--json", "--trigger", "os-schedule", "--out-dir", "o", "--log", "l.txt"])).unwrap();
        assert_eq!(p.project, PathBuf::from("x.cellx"));
        assert_eq!(p.options.report.as_deref(), Some("daily"));
        assert_eq!(p.options.save, Some(false));
        assert_eq!(p.options.if_open, IfOpen::Skip);
        assert_eq!(p.options.timeout, Duration::from_secs(600));
        assert!(p.options.dry_run && p.json);
        assert_eq!(p.options.trigger, Trigger::OsSchedule);
        assert_eq!(p.options.out_dir, Some(PathBuf::from("o")));
        assert_eq!(p.log, Some(PathBuf::from("l.txt")));

        assert!(parse_args(a(&[])).is_err());
        assert!(parse_args(a(&["a.cellx", "b.cellx"])).is_err());
        assert!(parse_args(a(&["a.cellx", "--nope"])).is_err());
        assert!(parse_args(a(&["a.cellx", "--report"])).is_err());
        assert!(parse_args(a(&["a.cellx", "--if-open", "x"])).is_err());
    }
}
