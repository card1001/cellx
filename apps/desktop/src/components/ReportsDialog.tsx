// 데이터 탭 → 자동 보고서: report definitions, 'run now' and run history
// (docs/design/auto-report.md). Schedules and failure notices come later.
import { useEffect, useMemo, useState } from "react";
import { api } from "../api";
import type { ReportOutput, ReportSpec, ReportsInfo, RunRecord, SavedPipeline, TableInfo } from "../api";
import { tr } from "../i18n";
import { emptyReport, newOutput, newReportId, outputTarget, runSummary, togglePipeline, withFormat } from "../reports";
import { Modal } from "./Dialogs";

export function ReportsDialog(props: { tables: TableInfo[]; sheets: string[]; onChanged(): void; onClose(): void }) {
  const [info, setInfo] = useState<ReportsInfo | null>(null);
  const [reports, setReports] = useState<ReportSpec[]>([]);
  const [pipelines, setPipelines] = useState<SavedPipeline[]>([]);
  const [sel, setSel] = useState(0);
  const [history, setHistory] = useState<RunRecord[]>([]);
  const [previews, setPreviews] = useState<string[]>([]);
  const [running, setRunning] = useState(false);
  const [changed, setChanged] = useState(false);
  const [error, setError] = useState("");
  const [note, setNote] = useState("");

  const apply = (i: ReportsInfo) => {
    setInfo(i);
    setReports(i.reports);
    setChanged(false);
  };
  useEffect(() => {
    void (async () => {
      try {
        setPipelines(await api.transformPipelines());
        apply(await api.listReports());
      } catch (e) {
        setError(String(e));
      }
    })();
  }, []);

  const cur = reports[sel] as ReportSpec | undefined;
  const update = (patch: Partial<ReportSpec>) => {
    setReports((rs) => rs.map((r, i) => (i === sel ? { ...r, ...patch } : r)));
    setChanged(true);
  };
  const setOutput = (index: number, o: ReportOutput) => update({ outputs: cur!.outputs.map((x, i) => (i === index ? o : x)) });

  const loadHistory = async () => {
    if (!cur || !info?.has_project) return setHistory([]);
    setHistory(await api.reportHistory(cur.id, 10).catch(() => []));
  };
  useEffect(() => {
    void loadHistory();
  }, [cur?.id, info?.has_project]);
  useEffect(() => {
    if (!cur) return setPreviews([]);
    void Promise.all(cur.outputs.map((o) => api.previewReportPath(o.path, cur.id).catch((e) => String(e)))).then(setPreviews);
  }, [cur?.outputs, cur?.id]);

  const guard = async (work: () => Promise<void>) => {
    setError("");
    setNote("");
    try {
      await work();
    } catch (e) {
      setError(String(e));
    }
  };
  const save = () =>
    guard(async () => {
      apply(await api.saveReports(reports));
      props.onChanged();
      setNote(tr("보고서 정의를 적용했습니다. 프로젝트를 저장하면 파일에 기록됩니다."));
    });
  const run = (dry: boolean) =>
    guard(async () => {
      if (changed) apply(await api.saveReports(reports));
      props.onChanged();
      setRunning(true);
      try {
        const r = await api.runReport(cur!.id, dry);
        setNote(`${tr(r.status === "failed" ? "실패했습니다" : "끝났습니다")}: ${runSummary(r)}${r.error ? ` — ${r.error}` : ""}`);
        await loadHistory();
      } finally {
        setRunning(false);
      }
    });
  const add = () => {
    const name = tr("새 보고서");
    const id = newReportId(name, reports.map((r) => r.id));
    setReports([...reports, emptyReport(id, `${name} ${reports.length + 1}`)]);
    setSel(reports.length);
    setChanged(true);
  };
  const remove = () => {
    setReports(reports.filter((_, i) => i !== sel));
    setSel(Math.max(0, sel - 1));
    setChanged(true);
  };

  const problems = useMemo(() => (info && !changed ? info.problems[sel] ?? [] : []), [info, sel, changed]);
  const outputKinds: [ReportOutput["kind"], string][] = [
    ["workbook", tr("통합 문서(xlsx)")],
    ["data_sheet", tr("데이터 시트")],
    ["sheet_csv", tr("시트 CSV")],
  ];

  return (
    <Modal title={tr("자동 보고서")} wide onClose={props.onClose}>
      <div className="modal-body">
        <div className="cf-row">
          <select value={sel} onChange={(e) => setSel(Number(e.target.value))} disabled={reports.length === 0} aria-label={tr("보고서")}>
            {reports.map((r, i) => (
              <option key={r.id} value={i}>{r.name}</option>
            ))}
          </select>
          <button onClick={add}>{tr("새로 만들기...")}</button>
          <button disabled={!cur} onClick={remove}>{tr("삭제")}</button>
        </div>
        {!cur && <p className="muted">{tr("정의된 보고서가 없습니다. 새로 만들어 단계와 출력을 정하세요.")}</p>}
        {cur && (
          <div className="fmt-form">
            <label>
              {tr("이름")}
              <input value={cur.name} onChange={(e) => update({ name: e.target.value })} />
            </label>
            <label>
              <input type="checkbox" checked={cur.refresh.mode !== "none"} onChange={(e) => update({ refresh: { mode: e.target.checked ? "all" : "none" } })} />
              {tr("실행할 때 모든 연결을 새로 고침")}
            </label>
            <label>
              {tr("새로 고침이 실패하면")}
              <select value={cur.on_refresh_error} onChange={(e) => update({ on_refresh_error: e.target.value as ReportSpec["on_refresh_error"] })}>
                <option value="fail">{tr("중단")}</option>
                <option value="continue">{tr("계속")}</option>
              </select>
            </label>
            <fieldset>
              <legend>{tr("데이터 정리")}</legend>
              {pipelines.length === 0 && <p className="muted">{tr("저장된 데이터 정리가 없습니다.")}</p>}
              {pipelines.map((p) => {
                const run = cur.pipelines.find((x) => x.pipeline_id === p.id);
                return (
                  <div key={p.id} className="cf-row">
                    <label>
                      <input type="checkbox" checked={!!run} onChange={(e) => update(togglePipeline(cur, p, e.target.checked))} />
                      {p.name}
                    </label>
                    {run && (
                      <>
                        <input
                          aria-label={tr("결과 표 이름")}
                          value={run.output_table}
                          onChange={(e) => update({ pipelines: cur.pipelines.map((x) => (x === run ? { ...x, output_table: e.target.value } : x)) })}
                        />
                        <label>
                          <input
                            type="checkbox"
                            checked={!!run.incremental}
                            onChange={(e) => update({ pipelines: cur.pipelines.map((x) => (x === run ? { ...x, incremental: e.target.checked } : x)) })}
                          />
                          {tr("증분")}
                        </label>
                      </>
                    )}
                  </div>
                );
              })}
            </fieldset>
            <label>
              {tr("데이터 품질 규칙에 어긋나면")}
              <select value={cur.quality} onChange={(e) => update({ quality: e.target.value as ReportSpec["quality"] })}>
                <option value="ignore">{tr("무시")}</option>
                <option value="warn">{tr("경고만")}</option>
                <option value="fail">{tr("실패로 처리")}</option>
              </select>
            </label>
            <label>
              <input type="checkbox" checked={cur.refresh_pivots} onChange={(e) => update({ refresh_pivots: e.target.checked })} />
              {tr("피벗 테이블 새로 고침")}
            </label>
            <fieldset>
              <legend>{tr("출력")}</legend>
              <p className="muted">{tr("경로에는 {date}·{time}·{project}·{report} 같은 틀을 쓸 수 있습니다.")}</p>
              {cur.outputs.map((o, i) => (
                <div key={i} className="cf-row">
                  <span>{outputKinds.find(([k]) => k === o.kind)?.[1]}</span>
                  {o.kind === "data_sheet" && (
                    <>
                      <select value={o.table} onChange={(e) => setOutput(i, { ...o, table: e.target.value })} aria-label={tr("데이터 시트")}>
                        {[...new Set([o.table, ...props.tables.map((t) => t.name), ...cur.pipelines.map((p) => p.output_table)])].map((t) => (
                          <option key={t} value={t}>{t}</option>
                        ))}
                      </select>
                      <select value={o.format} onChange={(e) => setOutput(i, withFormat(o, e.target.value as "csv" | "xlsx" | "parquet"))} aria-label={tr("형식")}>
                        <option value="csv">CSV</option>
                        <option value="xlsx">Excel</option>
                        <option value="parquet">Parquet</option>
                      </select>
                    </>
                  )}
                  {o.kind === "sheet_csv" && (
                    <select value={o.sheet} onChange={(e) => setOutput(i, { ...o, sheet: e.target.value })} aria-label={tr("시트")}>
                      {[...new Set([o.sheet, ...props.sheets])].map((s) => (
                        <option key={s} value={s}>{s}</option>
                      ))}
                    </select>
                  )}
                  <input value={o.path} onChange={(e) => setOutput(i, { ...o, path: e.target.value })} aria-label={tr("경로")} />
                  <select value={o.overwrite ?? "replace"} onChange={(e) => setOutput(i, { ...o, overwrite: e.target.value as ReportOutput["overwrite"] })} aria-label={tr("같은 이름이 있으면")}>
                    <option value="replace">{tr("덮어쓰기")}</option>
                    <option value="keep">{tr("실패로 처리")}</option>
                    <option value="number">{tr("번호 붙이기")}</option>
                  </select>
                  <button onClick={() => update({ outputs: cur.outputs.filter((_, j) => j !== i) })}>{tr("삭제")}</button>
                  <span className="muted" title={outputTarget(o)}>→ {previews[i] ?? ""}</span>
                </div>
              ))}
              <div className="cf-row">
                {outputKinds.map(([kind, label]) => (
                  <button
                    key={kind}
                    onClick={() => update({ outputs: [...cur.outputs, newOutput(kind, kind === "data_sheet" ? props.tables[0]?.name ?? "" : props.sheets[0] ?? "")] })}
                    disabled={(kind === "data_sheet" && props.tables.length === 0) || (kind === "sheet_csv" && props.sheets.length === 0)}
                  >
                    + {label}
                  </button>
                ))}
              </div>
            </fieldset>
            <label>
              <input type="checkbox" checked={cur.save_project} onChange={(e) => update({ save_project: e.target.checked })} />
              {tr("끝나면 프로젝트 저장 (앱에서 열려 있으면 저장하지 않음)")}
            </label>
            {problems.length > 0 && (
              <ul role="alert" style={{ color: "var(--danger, #b42318)" }}>
                {problems.map((p, i) => (
                  <li key={i}>{p.field}: {p.message}</li>
                ))}
              </ul>
            )}
            <div className="actions">
              <button className="primary" disabled={!changed || running} onClick={() => void save()}>{tr("적용")}</button>
              <button disabled={running || !info?.has_project || reports.length === 0} onClick={() => void run(false)}>{tr("지금 실행")}</button>
              <button disabled={running || !info?.has_project} onClick={() => void run(true)}>{tr("점검만 실행")}</button>
              <button disabled={!running} onClick={() => void api.cancelReportRun()}>{tr("실행 취소")}</button>
            </div>
            {info && !info.has_project && <p className="muted">{tr("실행하려면 프로젝트(.cellx)로 저장하세요.")}</p>}
            {info?.has_project && info.dirty && <p className="muted">{tr("저장하지 않은 변경이 있으면 실행하기 전에 프로젝트를 저장하세요. 실행은 저장된 파일을 씁니다.")}</p>}
            <fieldset>
              <legend>{tr("실행 기록")}</legend>
              {history.length === 0 && <p className="muted">{tr("실행 기록이 없습니다.")}</p>}
              {history.map((h) => (
                <details key={h.run_id}>
                  <summary>{runSummary(h)}{h.dry_run ? ` (${tr("점검")})` : ""}</summary>
                  {h.error && <p role="alert">{h.error}</p>}
                  <ul>
                    {h.steps.map((s, i) => (
                      <li key={i}>{s.kind} {s.target} · {s.status} · {s.ms}ms{s.message ? ` — ${s.message}` : ""}</li>
                    ))}
                    {h.outputs.map((o, i) => (
                      <li key={`o${i}`}>{o.path} · {o.written ? "OK" : o.error ?? "-"}</li>
                    ))}
                  </ul>
                </details>
              ))}
            </fieldset>
          </div>
        )}
        {note && <p>{note}</p>}
        {error && <p role="alert" style={{ color: "var(--danger, #b42318)" }}>{error}</p>}
      </div>
      <div className="actions">
        <button onClick={props.onClose}>{tr("닫기")}</button>
      </div>
    </Modal>
  );
}
