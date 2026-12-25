// 데이터 탭 → 자동 보고서: report definitions, 'run now' and run history
// (docs/design/auto-report.md). Failure notices (webhook) and schedules (turned on per
// computer, run by the app while it is open) are set here.
import { useEffect, useMemo, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { errorText, api } from "../api";
import type { ReportOutput, ReportSchedule, ReportWebhook, WebhookKind, ReportSpec, ReportsInfo, RunRecord, SavedPipeline, ScheduleStatus, TableInfo } from "../api";
import { tr } from "../i18n";
import { WEEKDAYS, addTime, defaultSchedule, defaultWebhook, emptyReport, newOutput, newReportId, normalizeTimes, outputTarget, runSummary, scheduleState, toggleWeekday, togglePickedSheet, togglePipeline, withFormat, withRepeat, withWebhook } from "../reports";
import { Modal } from "./Dialogs";
import { OsTaskPanel } from "./OsTaskPanel";

export function ReportsDialog(props: { tables: TableInfo[]; sheets: string[]; onChanged(): void; onClose(): void }) {
  const [info, setInfo] = useState<ReportsInfo | null>(null);
  const [reports, setReports] = useState<ReportSpec[]>([]);
  const [pipelines, setPipelines] = useState<SavedPipeline[]>([]);
  const [sel, setSel] = useState(0);
  const [history, setHistory] = useState<RunRecord[]>([]);
  const [previews, setPreviews] = useState<string[]>([]);
  const [running, setRunning] = useState(false);
  // Steps finished so far in the run in progress.
  const [live, setLive] = useState<{ kind: string; target: string; status: string; ms: number }[]>([]);
  const [changed, setChanged] = useState(false);
  const [error, setError] = useState("");
  const [note, setNote] = useState("");
  const [address, setAddress] = useState("");
  const [hasAddress, setHasAddress] = useState(false);
  const [schedules, setSchedules] = useState<ScheduleStatus[]>([]);

  const apply = (i: ReportsInfo) => {
    setInfo(i);
    setReports(i.reports);
    setChanged(false);
    if (i.has_project) void api.reportSchedules().then(setSchedules, () => setSchedules([]));
    else setSchedules([]);
  };
  useEffect(() => {
    void (async () => {
      try {
        setPipelines(await api.transformPipelines());
        apply(await api.listReports());
      } catch (e) {
        setError(errorText(e));
      }
    })();
  }, []);

  useEffect(() => {
    let off: (() => void) | undefined;
    let gone = false;
    void listen<{ kind: string; target: string; status: string; ms: number }>("report-step", (e) => setLive((l) => [...l, e.payload])).then((f) => {
      if (gone) f();
      else off = f;
    }, () => {});
    return () => {
      gone = true;
      off?.();
    };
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

  const webhook = cur?.notify?.webhook ?? null;
  const webhookRef = webhook?.credential_ref ?? "";
  useEffect(() => {
    setAddress("");
    if (!webhookRef.trim()) return setHasAddress(false);
    void api.hasWebhookAddress(webhookRef).then(setHasAddress, () => setHasAddress(false));
  }, [webhookRef]);
  const setWebhook = (patch: Partial<ReportWebhook>) => update(withWebhook(cur!, { ...webhook!, ...patch }));
  const schedule = cur?.schedule ?? null;
  const setSchedule = (next: ReportSchedule | null) => update({ schedule: next });
  const status = schedules.find((x) => x.report_id === cur?.id);
  const state = cur ? scheduleState(cur, status) : "none";
  const weekdayNames: Record<string, string> = {
    mon: tr("월요일"), tue: tr("화요일"), wed: tr("수요일"), thu: tr("목요일"), fri: tr("금요일"), sat: tr("토요일"), sun: tr("일요일"),
  };

  const guard = async (work: () => Promise<void>) => {
    setError("");
    setNote("");
    try {
      await work();
    } catch (e) {
      setError(errorText(e));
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
      setLive([]);
      try {
        const r = await api.runReport(cur!.id, dry);
        setNote(`${tr(r.status === "failed" ? "실패했습니다" : "끝났습니다")}: ${runSummary(r)}${r.error ? ` — ${r.error}` : ""}`);
        await loadHistory();
        if (!dry) apply(await api.listReports());
      } finally {
        setRunning(false);
        if (!dry) props.onChanged();
      }
    });
  const saveAddress = () =>
    guard(async () => {
      await api.setWebhookAddress(webhookRef, address);
      setAddress("");
      setHasAddress(true);
      setNote(tr("웹후크 주소를 이 PC의 자격 증명 저장소에 저장했습니다."));
    });
  const removeAddress = () =>
    guard(async () => {
      await api.deleteWebhookAddress(webhookRef);
      setHasAddress(false);
    });
  const sendTest = () =>
    guard(async () => {
      await api.sendWebhookTest(webhook!, cur!.name);
      setNote(tr("시험 메시지를 보냈습니다."));
    });
  const enableSchedule = () =>
    guard(async () => {
      setSchedules(await api.enableReportSchedule(cur!.id));
      setNote(tr("이 PC에서 예약을 켰습니다. 앱이 켜져 있는 동안 정한 시각에 실행합니다."));
    });
  const disableSchedule = () =>
    guard(async () => {
      setSchedules(await api.disableReportSchedule(cur!.id));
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
                  {o.kind === "workbook" && (
                    <>
                      <label>
                        <input type="checkbox" checked={!o.sheets} onChange={(e) => setOutput(i, { ...o, sheets: e.target.checked ? null : [...props.sheets] })} />
                        {tr("모든 시트")}
                      </label>
                      {o.sheets && [...new Set([...props.sheets, ...o.sheets])].map((s) => (
                        <label key={s}>
                          <input type="checkbox" checked={o.sheets!.includes(s)} onChange={() => setOutput(i, { ...o, sheets: togglePickedSheet(o.sheets!, s, props.sheets) })} />
                          {s}
                        </label>
                      ))}
                      <label title={tr("모든 데이터 시트를 값만 탭으로 넣습니다. 1,048,575행을 넘으면 여러 탭으로 나눕니다.")}>
                        <input type="checkbox" checked={o.data_sheets ?? false} onChange={(e) => setOutput(i, { ...o, data_sheets: e.target.checked })} />
                        {tr("데이터 시트도 탭으로 넣기")}
                      </label>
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
            <fieldset>
              <legend>{tr("실패 알림 (웹후크)")}</legend>
              <label>
                <input
                  type="checkbox"
                  checked={!!webhook}
                  onChange={(e) => update(withWebhook(cur, e.target.checked ? defaultWebhook(cur.id) : null))}
                />
                {tr("실행 결과를 웹후크로 알림")}
              </label>
              {webhook && (
                <>
                  <div className="cf-row">
                    <select value={webhook.kind} onChange={(e) => setWebhook({ kind: e.target.value as WebhookKind })} aria-label={tr("종류")}>
                      <option value="slack">Slack</option>
                      <option value="teams">Microsoft Teams</option>
                      <option value="json">{tr("일반 JSON")}</option>
                    </select>
                    <select value={webhook.when} onChange={(e) => setWebhook({ when: e.target.value as ReportWebhook["when"] })} aria-label={tr("알릴 때")}>
                      <option value="failure">{tr("실패했을 때만")}</option>
                      <option value="always">{tr("매번")}</option>
                    </select>
                    <input value={webhook.credential_ref} onChange={(e) => setWebhook({ credential_ref: e.target.value })} aria-label={tr("자격 증명 키")} />
                  </div>
                  <div className="cf-row">
                    <input
                      type="password"
                      autoComplete="off"
                      value={address}
                      placeholder={hasAddress ? tr("주소가 저장되어 있습니다") : "https://"}
                      onChange={(e) => setAddress(e.target.value)}
                      aria-label={tr("웹후크 주소")}
                    />
                    <button disabled={!address.trim() || !webhookRef.trim() || changed} onClick={() => void saveAddress()}>{tr("주소 저장")}</button>
                    <button disabled={!hasAddress} onClick={() => void removeAddress()}>{tr("주소 삭제")}</button>
                    <button disabled={!hasAddress || changed || !webhookRef.trim()} onClick={() => void sendTest()}>{tr("시험 보내기")}</button>
                  </div>
                  <p className="muted">{tr("주소는 프로젝트 파일이 아니라 이 PC의 자격 증명 저장소에 저장됩니다. 예약 실행 환경에서는 환경 변수 CELLX_SECRET_<키>로 줄 수도 있습니다. HTTPS 주소만 쓸 수 있습니다.")}</p>
                </>
              )}
            </fieldset>
            <fieldset>
              <legend>{tr("예약 (이 PC에서 켠 것만 실행)")}</legend>
              <label>
                <input type="checkbox" checked={!!schedule} onChange={(e) => setSchedule(e.target.checked ? defaultSchedule() : null)} />
                {tr("정한 시각에 실행")}
              </label>
              {schedule && (
                <>
                  <div className="cf-row">
                    <select value={schedule.repeat.kind} onChange={(e) => setSchedule(withRepeat(schedule, e.target.value as "daily" | "weekly"))} aria-label={tr("반복")}>
                      <option value="daily">{tr("매일")}</option>
                      <option value="weekly">{tr("매주")}</option>
                    </select>
                    {schedule.repeat.kind === "weekly" && WEEKDAYS.map((d) => (
                      <label key={d}>
                        <input type="checkbox" checked={schedule.repeat.kind === "weekly" && schedule.repeat.days.includes(d)} onChange={() => setSchedule(toggleWeekday(schedule, d))} />
                        {weekdayNames[d]}
                      </label>
                    ))}
                  </div>
                  <div className="cf-row">
                    {schedule.times.map((t, i) => (
                      <span key={i}>
                        <input
                          type="time"
                          value={t}
                          aria-label={tr("시각")}
                          onChange={(e) => setSchedule({ ...schedule, times: schedule.times.map((x, j) => (j === i ? e.target.value : x)) })}
                          onBlur={() => setSchedule({ ...schedule, times: normalizeTimes(schedule.times) })}
                        />
                        <button disabled={schedule.times.length <= 1} onClick={() => setSchedule({ ...schedule, times: schedule.times.filter((_, j) => j !== i) })} aria-label={tr("시각 삭제")}>×</button>
                      </span>
                    ))}
                    <button disabled={schedule.times.length >= 24} onClick={() => setSchedule(addTime(schedule))}>+ {tr("시각")}</button>
                  </div>
                  <label>
                    <input type="checkbox" checked={!!schedule.catch_up} onChange={(e) => setSchedule({ ...schedule, catch_up: e.target.checked })} />
                    {tr("놓친 실행은 앱을 켤 때 그날 마지막 것 한 번만 실행")}
                  </label>
                </>
              )}
              {(schedule || status?.enabled) && (
                <div className="cf-row">
                  <span>
                    {state === "on" && `${tr("이 PC에서 켜져 있습니다")}${status?.next_run ? ` · ${tr("다음 실행")}: ${status.next_run.slice(0, 16).replace("T", " ")}` : ""}`}
                    {state === "off" && tr("이 PC에서는 꺼져 있습니다")}
                    {state === "credentials" && `${tr("로그인이 연속 2번 실패해 예약을 멈췄습니다. 자격 증명을 확인한 뒤 다시 켜세요.")}${status?.paused?.kind === "credentials" && status.paused.message ? ` (${status.paused.message})` : ""}`}
                    {state === "changed" && tr("이 PC에서 예약을 켠 뒤 보고서 정의가 바뀌었습니다. 확인한 뒤 다시 켜세요.")}
                    {state === "removed" && tr("이 보고서에는 예약이 없습니다. 이 PC의 예약을 끄세요.")}
                  </span>
                  {state !== "on" && state !== "removed" && schedule && (
                    <button disabled={changed || problems.length > 0 || !info?.has_project} onClick={() => void enableSchedule()}>
                      {state === "off" ? tr("이 PC에서 켜기") : tr("다시 켜기")}
                    </button>
                  )}
                  {status?.enabled && <button onClick={() => void disableSchedule()}>{tr("이 PC에서 끄기")}</button>}
                </div>
              )}
              {schedule && (
                <p className="muted">
                  {tr("예약은 앱이 켜져 있는 동안만 이 PC의 시간으로 실행합니다. 열려 있는 프로젝트는 앱 안에서(저장하지 않음), 다른 프로젝트는 따로 실행해 저장합니다. 앱이 꺼져 있어도 돌리려면 OS 작업 스케줄러에 등록하세요.")}
                  {status?.other_app ? ` ${tr("다른 CellX 창이 예약을 실행하고 있습니다.")}` : ""}
                </p>
              )}
              {schedule && <OsTaskPanel key={cur.id} reportId={cur.id} disabled={changed || problems.length > 0 || !info?.has_project} unsaved={!!info?.dirty} />}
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
            {running && (
              <ol aria-live="polite">
                {live.map((s, i) => (
                  <li key={i}>{s.kind} {s.target} · {s.status} · {s.ms}ms</li>
                ))}
                <li className="muted">{tr("실행 중…")} ({live.length})</li>
              </ol>
            )}
            {info && !info.has_project && <p className="muted">{tr("실행하려면 프로젝트(.cellx)로 저장하세요.")}</p>}
            {info?.has_project && info.dirty && <p className="muted">{tr("저장하지 않은 변경도 함께 실행합니다. 실행은 프로젝트 파일을 저장하지 않으니, 끝난 뒤 저장하세요.")}</p>}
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
