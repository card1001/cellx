//! Project inspection never refreshes external connections. Outputs use new paths only.
use anyhow::{bail, ensure, Context, Result};
use cellx_core::{
    dashboard::Widget, data::quote_ident, extras::PivotSource,
    project::{open_project_assets, save_project_assets, SavedPipeline},
    transform::TransformPipeline, Scalar, Workbook,
};
use clap::Subcommand;
use std::{fs::{self, File, OpenOptions}, io::Write, path::{Path, PathBuf}};

#[derive(Subcommand)]
pub enum Tool {
    /// XLSX에서 같은 이름의 시트 표로 구성된 데이터 모델 관계만 새 프로젝트로 만듭니다.
    ImportModel { file: PathBuf, out: PathBuf },
    /// 프로젝트에서 참조하는 표와 피벗, 대시보드, 보고서를 Graphviz DOT로 출력합니다.
    Lineage { file: PathBuf },
    /// 저장된 파이프라인을 1단계부터 순서대로 누적 실행한 시간을 출력합니다.
    Profile { file: PathBuf, id: String },
    /// 데이터 시트의 전체 행을 중복까지 고려해 비교합니다. 행 순서는 무시합니다.
    Diff { file: PathBuf, left: String, right: String },
    /// 프로젝트의 Excel 내보내기 제한을 JSON으로 출력합니다.
    Preflight { file: PathBuf },
    /// 새 파일에 원본 그대로의 버전을 저장합니다.
    Snapshot { file: PathBuf, out: PathBuf },
    /// 과거 버전을 새 경로에 복원합니다. 원본은 덮어쓰지 않습니다.
    Restore { file: PathBuf, out: PathBuf },
    /// 데이터와 연결 정보를 제외한 변환 정의만 JSON으로 저장합니다.
    Template { file: PathBuf, id: String, out: PathBuf },
    /// 템플릿을 검증하고 별도 프로젝트로 저장합니다.
    Apply { file: PathBuf, template: PathBuf, id: String, out: PathBuf },
}

fn new_file(path: &Path) -> Result<File> {
    Ok(OpenOptions::new().write(true).create_new(true).open(path)?)
}

fn project_path(path: &Path) -> Result<()> {
    ensure!(path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cellx")), ".cellx 경로가 필요합니다");
    Ok(())
}

fn diff(wb: &mut Workbook, left: &str, right: &str) -> Result<(u64, u64)> {
    let a = wb.data().table_info(left)?;
    let b = wb.data().table_info(right)?;
    let schema = |t: &cellx_core::data::TableInfo| t.columns.iter()
        .map(|c| (c.name.clone(), c.sql_type.clone())).collect::<Vec<_>>();
    ensure!(schema(&a) == schema(&b), "열 이름, 순서 또는 형식이 다릅니다");
    let cols = a.columns.iter().map(|c| quote_ident(&c.name)).collect::<Vec<_>>().join(", ");
    let count = |x: &str, y: &str| -> Result<u64> {
        let sql = format!("SELECT count(*) FROM (SELECT {cols} FROM {} EXCEPT ALL SELECT {cols} FROM {}) d",
                          quote_ident(x), quote_ident(y));
        match wb.data_store().scalar(&sql, &[])? {
            Scalar::Number(n) => Ok(n as u64),
            _ => bail!("비교 실패"),
        }
    };
    Ok((count(left, right)?, count(right, left)?))
}

fn edge(a: &str, b: &str) {
    println!("  {} -> {};", serde_json::to_string(a).unwrap(), serde_json::to_string(b).unwrap());
}

pub fn run(tool: Tool) -> Result<()> {
    use Tool::*;
    let input = match &tool {
        ImportModel { file, out } => {
            project_path(out)?;
            let mut model = Workbook::from_xlsx_model(file)?;
            let tmp = cellx_core::project::new_work_dir()?.join("model.cellx");
            cellx_core::project::save_project(&mut model, &tmp)?;
            let result = run(Restore { file: tmp.clone(), out: out.clone() });
            let _ = fs::remove_file(tmp);
            return result;
        }
        Lineage { file } | Profile { file, .. } | Diff { file, .. } | Preflight { file }
        | Snapshot { file, .. } | Restore { file, .. } | Template { file, .. } | Apply { file, .. } => file,
    };
    project_path(input)?;
    let (mut wb, mut assets) = open_project_assets(input)?;
    match tool {
        ImportModel { .. } => unreachable!(),
        Lineage { .. } => {
            println!("digraph CellX {{");
            for c in &assets.connectors {
                edge(&format!("Connection: {}", c.name), &format!("Table: {}", c.table_name));
            }
            for p in &assets.pipelines {
                let node = format!("Pipeline: {}", p.id);
                edge(&format!("Table: {}", p.pipeline.source_table), &node);
                for t in p.pipeline.required_join_tables() { edge(&format!("Table: {t}"), &node); }
                if let Some(output) = &p.incremental_output_table { edge(&node, &format!("Table: {output}")); }
            }
            for run in &assets.transform_runs {
                if run.status == "completed" {
                    edge(&format!("Pipeline: {}", run.pipeline_id), &format!("Table: {}", run.output_table));
                }
            }
            for p in wb.pivots() {
                let source = match p.source {
                    PivotSource::Table { name } => format!("Table: {name}"),
                    PivotSource::Range { range } => format!("Range: {range}"),
                    PivotSource::Model => "Data Model".to_string(),
                };
                edge(&source, &format!("Pivot: {}", p.id));
            }
            for d in wb.dashboards() {
                for item in d.items {
                    let source = match item.widget {
                        Widget::Card { table, measure, .. } => measure.map_or_else(|| format!("Table: {table}"), |m| format!("Measure: {m}")),
                        Widget::Pivot { pivot_id } => format!("Pivot: {pivot_id}"),
                        Widget::Chart { chart_id } => format!("Chart: {chart_id}"),
                    };
                    edge(&source, &format!("Dashboard: {}", d.name));
                }
            }
            for r in &assets.reports {
                for p in &r.pipelines {
                    let table = format!("Table: {}", p.output_table);
                    edge(&format!("Pipeline: {}", p.pipeline_id), &table);
                    edge(&table, &format!("Report: {}", r.name));
                }
            }
            println!("}}");
        }
        Profile { id, .. } => {
            let mut pipeline = assets.pipelines.iter().find(|p| p.id == id).context("파이프라인 없음")?.pipeline.clone();
            let steps = std::mem::take(&mut pipeline.steps);
            for (i, step) in steps.into_iter().enumerate() {
                pipeline.steps.push(step);
                let plan = wb.data().explain_transform(&pipeline, true)?;
                println!("1..{}: {} ms\n{}", i + 1, plan.elapsed_ms, plan.text);
            }
        }
        Diff { left, right, .. } => {
            let (removed, added) = diff(&mut wb, &left, &right)?;
            println!("{}", serde_json::json!({"removed": removed, "added": added}));
        }
        Preflight { .. } => {
            println!("{}", serde_json::json!({
                "data_tables": wb.data_store().table_names()?,
                "formulas_with_inlined_results": wb.bridge_formula_count(),
                "connections": assets.connectors.len(), "pipelines": assets.pipelines.len(),
                "reports": assets.reports.len(), "dashboards": wb.dashboards().len(),
                "data_model": !wb.data_model().is_empty(), "power_query": assets.power_query.is_some()
            }));
        }
        Snapshot { file, out } | Restore { file, out } => {
            project_path(&out)?;
            let mut src = File::open(file)?;
            let mut dest = new_file(&out)?;
            let copied = (|| -> Result<()> {
                std::io::copy(&mut src, &mut dest)?;
                dest.sync_all()?;
                open_project_assets(&out)?;
                Ok(())
            })();
            drop(dest);
            if copied.is_err() { let _ = fs::remove_file(&out); }
            copied?;
        }
        Template { id, out, .. } => {
            let p = assets.pipelines.iter().find(|p| p.id == id).context("파이프라인 없음")?;
            let bytes = serde_json::to_vec_pretty(&p.pipeline)?;
            new_file(&out)?.write_all(&bytes)?;
        }
        Apply { template, id, out, .. } => {
            project_path(&out)?;
            ensure!(!id.trim().is_empty() && !assets.pipelines.iter().any(|p| p.id == id), "비어 있거나 중복된 ID");
            let mut pipeline: TransformPipeline = serde_json::from_reader(File::open(template)?)?;
            wb.data().fill_sql_step_tables(&mut pipeline)?;
            wb.data().plan_transform(&pipeline)?;
            assets.pipelines.push(SavedPipeline {
                name: id.clone(), id, pipeline, last_incremental_source_rid: None,
                incremental_output_table: None, incremental_source_signature: None, power_query: None,
            });
            let tmp = cellx_core::project::new_work_dir()?.join("applied.cellx");
            save_project_assets(&mut wb, &tmp, &assets)?;
            let result = run(Restore { file: tmp.clone(), out });
            let _ = fs::remove_file(tmp);
            result?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_sensitive_diff_ignores_row_ids_and_order() {
        let mut wb = Workbook::new().unwrap();
        wb.data().create_table_from_sql("old_data", "SELECT * FROM (VALUES (1),(1),(NULL)) t(v)").unwrap();
        wb.data().create_table_from_sql("new_data", "SELECT * FROM (VALUES (NULL),(2),(1)) t(v)").unwrap();
        assert_eq!(diff(&mut wb, "old_data", "new_data").unwrap(), (1, 1));
    }
    #[test]
    fn pipeline_template_is_portable_without_saved_checkpoints() {
        let dir = cellx_core::project::new_work_dir().unwrap();
        let file = dir.join("input.cellx");
        let template = dir.join("steps.json");
        let out = dir.join("copy.cellx");
        let mut wb = Workbook::new().unwrap();
        wb.data().create_table_from_sql("sales", "SELECT 1 AS amount").unwrap();
        use cellx_core::dashboard::{Dashboard, DashboardFilter, RangeKind};
        let dashboard = wb
            .save_dashboard(Dashboard {
                id: 0,
                name: "Sales".into(),
                items: vec![],
                filters: vec![
                    DashboardFilter::Values {
                        column: "amount".into(),
                        values: vec!["1".into()],
                    },
                    DashboardFilter::Range {
                        kind: RangeKind::Number,
                        column: "sales[amount]".into(),
                        from: Some("1".into()),
                        to: None,
                    },
                ],
            })
            .unwrap();
        let recipe = SavedPipeline {
            id: "clean".into(), name: "Clean".into(),
            pipeline: TransformPipeline { source_table: "sales".into(),
                steps: vec![cellx_core::transform::TransformStep::Limit { rows: 1 }] },
            last_incremental_source_rid: Some(1), incremental_output_table: Some("summary".into()),
            incremental_source_signature: None, power_query: None,
        };
        cellx_core::project::save_project_with_pipelines(&mut wb, &file, &[recipe]).unwrap();
        run(Tool::Profile { file: file.clone(), id: "clean".into() }).unwrap();
        run(Tool::Template { file: file.clone(), id: "clean".into(), out: template.clone() }).unwrap();
        run(Tool::Apply { file: file.clone(), template, id: "clone".into(), out: out.clone() }).unwrap();
        let (copy, assets) = open_project_assets(&out).unwrap();
        assert_eq!(copy.dashboards(), vec![dashboard]);
        assert_eq!(assets.pipelines.len(), 2);
        assert_eq!(assets.pipelines[0].pipeline, assets.pipelines[1].pipeline);
        assert!(assets.pipelines[1].last_incremental_source_rid.is_none());
        assert_eq!(open_project_assets(&file).unwrap().1.pipelines.len(), 1);
    }

    #[test]
    fn snapshots_refuse_overwrite_and_can_restore() {
        let dir = cellx_core::project::new_work_dir().unwrap();
        let file = dir.join("original.cellx");
        let out = dir.join("version.cellx");
        cellx_core::project::save_project(&mut Workbook::new().unwrap(), &file).unwrap();
        run(Tool::Snapshot { file: file.clone(), out: out.clone() }).unwrap();
        assert!(run(Tool::Restore { file: out.clone(), out: file.clone() }).is_err());
        assert_eq!(fs::read(file).unwrap(), fs::read(out).unwrap());
        run(Tool::Restore { file: dir.join("version.cellx"), out: dir.join("restored.cellx") }).unwrap();
    }
}
