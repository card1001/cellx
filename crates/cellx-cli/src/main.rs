//! `cellx` — command-line checks for the CellX engines.
//!
//! ```text
//! cellx compat <파일 또는 폴더>...      Excel 저장값과 CellX 계산값 비교
//! cellx gen-data --rows 1000000 -o x.csv  합성 주문 데이터 생성
//! cellx bench-data x.csv                  데이터 시트 + 수식→SQL 성능 측정
//! cellx bench-data-gen --rows 100000000 --db x.duckdb   같은 측정을 DuckDB 안에서 만든 데이터로
//! cellx bench-scale --rows 1000000,5000000   100만·500만 행 가져오기·정렬·필터·집계·내보내기·SQL 편집기
//! cellx bench-scale --model-only --rows 100000000   데이터 모델만 (CSV 없이)
//! cellx bench-calc --rows 25000           계산 엔진 성능 측정
//! cellx bench-sheet --rows 100000         큰 시트 작업(저장·열기·정렬·필터…) 측정
//! cellx run <프로젝트.cellx> [옵션]      창 없이 자동 보고서 실행(종료 코드 0~5)
//! cellx eval <파일.xlsx> <셀>             파일을 열어 한 셀의 값 확인
//! cellx compare <이전.xlsx> <새.xlsx>      두 통합 문서의 값·수식·서식 차이(행 삽입 정렬)
//!   [--report 보고서.xlsx] [--marked 사본.xlsx]  차이 보고서·색칠한 사본 내보내기
//! cellx bench-compare --rows 100000       큰 시트 비교·보고서 시간 측정
//! cellx audit <파일.xlsx>                  수식 감사(#REF!·외부 연결·빈 셀 참조·덮인 수식·불일치 수식)
//! ```

mod bench;
mod compat;
mod inspect;
mod project_tools;

use std::path::PathBuf;

use anyhow::{bail, Result};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(name = "cellx", version, about = "CellX 엔진 호환성·성능 점검 도구")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// Opens a workbook; the password of an encrypted one comes from the
/// `CELLX_PASSWORD` environment variable (never from an argument).
pub(crate) fn open_workbook(path: &std::path::Path) -> anyhow::Result<cellx_core::Workbook> {
    let password = std::env::var("CELLX_PASSWORD").ok().map(cellx_core::crypt::Password::new);
    cellx_core::Workbook::open_xlsx_with_password(path, password.as_ref().map(|p| p.as_str())).map_err(|e| {
        match e {
            cellx_core::CellxError::PasswordRequired => anyhow::anyhow!(
                "{}: 암호로 보호된 파일입니다. 환경 변수 CELLX_PASSWORD에 암호를 넣고 다시 실행하세요",
                path.display()
            ),
            e => e.into(),
        }
    })
}

#[derive(Subcommand)]
enum Command {
    /// 프로젝트 이력, 계보, 템플릿과 데이터 시트 비교
    Project { #[command(subcommand)] tool: project_tools::Tool },
    /// xlsx 파일의 Excel 저장값과 CellX 재계산값을 셀 단위로 비교합니다.
    Compat {
        /// xlsx 파일 또는 폴더(하위 폴더 포함)
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
        /// 결과를 JSON으로 저장
        #[arg(long)]
        json: Option<PathBuf>,
        /// 파일별 불일치 예시 출력
        #[arg(short, long)]
        verbose: bool,
        /// 일치율이 이 값(%) 미만이면 실패 코드로 종료
        #[arg(long)]
        min_rate: Option<f64>,
        /// 파일 하나당 제한 시간(초)
        #[arg(long, default_value_t = 120)]
        timeout: u64,
    },
    /// (내부용) 파일 하나를 검사해 JSON으로 출력합니다.
    #[command(hide = true)]
    CompatOne { file: PathBuf },
    /// 성능 측정용 합성 주문 데이터(CSV)를 만듭니다.
    GenData {
        #[arg(long, default_value_t = 1_000_000)]
        rows: u64,
        #[arg(short, long)]
        out: PathBuf,
    },
    /// CSV를 데이터 시트로 가져와 수식→SQL 변환 성능을 측정합니다.
    BenchData {
        csv: PathBuf,
        #[arg(long, default_value_t = 5)]
        runs: usize,
    },
    /// 주문 데이터를 DuckDB 파일 안에서 바로 만들어 측정합니다 (CSV로 두기 어려운 1억 행 등).
    BenchDataGen {
        #[arg(long, default_value_t = 10_000_000)]
        rows: u64,
        /// 데이터 파일 경로 (측정 후 지워도 됩니다)
        #[arg(long)]
        db: PathBuf,
        #[arg(long, default_value_t = 5)]
        runs: usize,
    },
    /// 정해진 행 수(기본 100만·500만·1,000만)로 가져오기·정렬·필터·집계·내보내기를 측정합니다.
    BenchScale {
        /// 쉼표로 구분한 행 수
        #[arg(long, default_value = "1000000,5000000,10000000", value_delimiter = ',')]
        rows: Vec<u64>,
        /// 데이터 모델 측정만 (CSV 없이 DuckDB 안에서 표를 만듦, 1억 행용)
        #[arg(long, conflicts_with_all = ["json", "baseline"])]
        model_only: bool,
        /// 측정용 CSV를 잠시 만들 폴더
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// 결과 JSON
        #[arg(long)]
        json: Option<PathBuf>,
        /// 결과 표(Markdown)
        #[arg(long)]
        markdown: Option<PathBuf>,
        /// 비교할 기준 JSON (느려진 항목에 ⚠ 표시, 실패시키지는 않음)
        #[arg(long)]
        baseline: Option<PathBuf>,
        /// 기준 대비 이 배수보다 느리면 ⚠
        #[arg(long, default_value_t = 1.5)]
        tolerance: f64,
    },
    /// 일반 수식으로 채운 시트에서 계산 엔진 성능을 측정합니다.
    BenchCalc {
        #[arg(long, default_value_t = 25_000)]
        rows: i32,
    },
    /// 큰 시트 두 판(행 삽입·삭제·수정)의 비교·차이 보고서·색칠한 사본 시간을 측정합니다.
    BenchCompare {
        #[arg(long, default_value_t = 100_000)]
        rows: i32,
        /// 측정용 xlsx를 잠시 저장할 폴더
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
    /// 큰 일반 시트에서 저장·열기·정렬·필터·행 삽입 등 작업 시간을 측정합니다.
    BenchSheet {
        #[arg(long, default_value_t = 100_000)]
        rows: i32,
        /// 측정용 xlsx를 잠시 저장할 폴더
        #[arg(long, default_value = ".")]
        dir: PathBuf,
    },
    /// CSV를 데이터 시트로 넣은 예제 프로젝트(.cellx)를 만듭니다.
    MakeDemo {
        csv: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
    },
    /// 창 없이 프로젝트의 자동 보고서를 실행합니다(앱 실행 파일의 `run`과 같은 인수).
    #[command(disable_help_flag = true)]
    Run {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// xlsx를 열고 다시 계산한 뒤 셀 값을 출력합니다. 예: Sheet1!B3
    Eval { file: PathBuf, cell: String },
    /// 두 xlsx의 값·수식·서식 차이를 시트·셀 단위로 비교합니다(행 삽입·삭제 정렬).
    Compare {
        old: PathBuf,
        new: PathBuf,
        /// 결과를 JSON으로 저장
        #[arg(long)]
        json: Option<PathBuf>,
        /// 출력·저장할 셀 차이 수 상한(개수는 끝까지 셈)
        #[arg(long, default_value_t = 10_000)]
        limit: usize,
        /// 서식 차이 무시
        #[arg(long)]
        no_format: bool,
        /// 행·열 맞춤 없이 같은 위치끼리 비교
        #[arg(long)]
        no_align: bool,
        /// 이름 정의·데이터 유효성·조건부 서식 규칙 비교 안 함
        #[arg(long)]
        no_rules: bool,
        /// 차이가 있으면 종료 코드 1
        #[arg(long)]
        fail_on_diff: bool,
        /// 차이 보고서 xlsx 저장(요약, 시트별 목록, 규칙)
        #[arg(long)]
        report: Option<PathBuf>,
        /// 새 문서의 사본에 차이 셀을 종류별 색으로 칠하고 이전 내용을 메모로 달아 저장
        #[arg(long)]
        marked: Option<PathBuf>,
        /// 차이 목록을 터미널에 출력하지 않음(요약만)
        #[arg(long)]
        quiet: bool,
    },
    /// xlsx의 수식 문제(#REF!·없는 시트·오류 값·외부 연결·빈 셀 참조·덮인 수식·불일치 수식)를 찾습니다.
    Audit {
        file: PathBuf,
        /// 결과를 JSON으로 저장
        #[arg(long)]
        json: Option<PathBuf>,
        /// 출력·저장할 항목 수 상한
        #[arg(long, default_value_t = 10_000)]
        limit: usize,
        /// 빈 셀 참조 검사 끄기
        #[arg(long)]
        no_blank: bool,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if let Command::Run { args } = cli.command {
        std::process::exit(cellx_run::cli_main(args));
    }
    match cli.command {
        Command::Project { tool } => project_tools::run(tool)?,
        Command::CompatOne { file } => compat::run_one(&file),
        Command::Compat { inputs, json, verbose, min_rate, timeout } => {
            let report = compat::run(&inputs, std::time::Duration::from_secs(timeout));
            compat::print(&report, verbose);
            if let Some(path) = json {
                std::fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
                println!("\nJSON 저장: {}", path.display());
            }
            if let Some(min) = min_rate {
                if report.match_rate * 100.0 < min {
                    bail!("일치율 {:.2}%가 기준 {min}% 미만입니다", report.match_rate * 100.0);
                }
            }
        }
        Command::GenData { rows, out } => {
            bench::generate(rows, &out)?;
            let size = std::fs::metadata(&out)?.len();
            println!("{} 행, {:.1} MB → {}", rows, size as f64 / 1e6, out.display());
        }
        Command::BenchData { csv, runs } => bench::bench_data(&csv, runs)?,
        Command::BenchDataGen { rows, db, runs } => bench::bench_data_generated(rows, &db, runs)?,
        Command::BenchScale { rows, model_only: true, dir, markdown, .. } => {
            let md = bench::bench_model_only(&rows, &dir)?;
            println!("\n{md}");
            if let Some(path) = markdown {
                std::fs::write(&path, md)?;
            }
        }
        Command::BenchScale { rows, dir, json, markdown, baseline, tolerance, model_only: false } => {
            let report = bench::bench_scale(&rows, &dir)?;
            let base = match baseline {
                Some(path) if path.exists() => Some(serde_json::from_slice::<bench::ScaleReport>(&std::fs::read(&path)?)?),
                _ => None,
            };
            let (md, _) = bench::scale_markdown(&report, base.as_ref(), tolerance);
            println!("\n{md}");
            if let Some(path) = json {
                std::fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
            }
            if let Some(path) = markdown {
                std::fs::write(&path, md)?;
            }
        }
        Command::BenchCalc { rows } => bench::bench_calc(rows)?,
        Command::BenchSheet { rows, dir } => bench::bench_sheet(rows, &dir)?,
        Command::BenchCompare { rows, dir } => bench::bench_compare(rows, &dir)?,
        Command::Run { .. } => unreachable!(),
        Command::MakeDemo { csv, out } => bench::make_demo(&csv, &out)?,
        Command::Compare { old, new, json, limit, no_format, no_align, no_rules, fail_on_diff, report, marked, quiet } => {
            let opts = cellx_core::compare::CompareOptions {
                max_diffs: limit,
                align_rows: !no_align,
                align_cols: !no_align,
                rules: !no_rules,
                formats: !no_format,
                ..Default::default()
            };
            let out = inspect::CompareOutputs { json: json.as_deref(), report: report.as_deref(), marked: marked.as_deref(), quiet };
            let same = inspect::compare(&old, &new, &opts, &out)?;
            if fail_on_diff && !same {
                std::process::exit(1);
            }
        }
        Command::Audit { file, json, limit, no_blank } => {
            let opts = cellx_core::formula_audit::AuditOptions { max_findings: limit, blank_references: !no_blank };
            inspect::audit(&file, &opts, json.as_deref())?;
        }
        Command::Eval { file, cell } => {
            let mut wb = open_workbook(&file)?;
            wb.recalc()?;
            let (sheet_name, addr) = match cell.split_once('!') {
                Some((s, a)) => (Some(s.trim_matches('\'').to_string()), a.to_string()),
                None => (None, cell.clone()),
            };
            let sheet = match sheet_name {
                Some(n) => wb
                    .sheet_names()
                    .iter()
                    .position(|s| s.eq_ignore_ascii_case(&n))
                    .ok_or_else(|| anyhow::anyhow!("시트가 없습니다: {n}"))? as u32,
                None => 0,
            };
            let Some((row, col)) = cellx_core::bridge::parse_a1(&addr) else {
                bail!("셀 주소가 잘못되었습니다: {addr}");
            };
            let d = wb.detail(sheet, row, col)?;
            println!("입력: {}\n값:   {}", d.input, d.text);
        }
    }
    Ok(())
}
