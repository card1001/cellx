// 데이터 탭 → Power Query 가져오기: the queries an xlsx keeps (customXml
// DataMashup), which of them to bring in, how far each converts, and the M code
// and reason of the step where it stopped (docs/design/power-query.md 5단계).
import { useEffect, useMemo, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { errorText, api } from "../api";
import type { PqAppliedView, PqDbLogin, PqQueryView, PqSourceView, PqStepView, PqStoppedView } from "../api";
import { tr } from "../i18n";
import { appliedStatus, databaseLogins, defaultSelection, neededDatabases, neededFiles, queryStatus, withDependencies } from "../powerQuery";
import type { PqStatus } from "../powerQuery";
import { Modal } from "./Dialogs";

function statusText(status: PqStatus | { kind: "failed" }): string {
  switch (status.kind) {
    case "all":
      return tr("모두 바뀜");
    case "partial":
      return `${tr("바뀐 M 단계")}: ${status.steps}`;
    case "source":
      return tr("원본을 읽을 수 없음");
    case "check":
      return tr("가져올 때 원본 열로 확인");
    case "failed":
      return tr("가져오지 못함");
  }
}

function sourceText(source: PqSourceView): string {
  const kind = {
    workbook_table: tr("이 통합 문서의 표·이름 범위"),
    csv: tr("CSV 파일"),
    excel: tr("Excel 파일"),
    database: tr("데이터베이스"),
    query: tr("다른 쿼리"),
    unsupported: tr("지원하지 않는 원본"),
  }[source.kind];
  return source.kind === "unsupported" ? kind : `${kind}: ${source.detail}`;
}

/** Converted steps, then the stopped step's M code and reason. */
function StepList(props: { steps: PqStepView[]; stopped: PqStoppedView | null; skipped: string[] }) {
  return (
    <>
      {props.steps.length > 0 && (
        <details>
          <summary>{tr("바뀐 단계")} ({props.steps.length})</summary>
          <ul className="pq-steps">
            {props.steps.map((s, i) => (
              <li key={i}>
                <b>{s.names.join(", ")}</b>
                {s.transforms === 0 && <span className="muted"> — {tr("CellX에서는 할 일 없음")}</span>}
                <pre className="pq-code">{s.code}</pre>
              </li>
            ))}
          </ul>
        </details>
      )}
      {props.stopped && (
        <div className="pq-stopped">
          <div>
            {tr("멈춘 단계")}: <b>{props.stopped.name}</b>
          </div>
          <div className="err-text">{props.stopped.reason}</div>
          <pre className="pq-code">{props.stopped.code}</pre>
          {props.skipped.length > 0 && (
            <div className="muted">
              {tr("바꾸지 않은 뒤 단계")}: {props.skipped.join(", ")}
            </div>
          )}
        </div>
      )}
    </>
  );
}

export function PowerQueryDialog(props: { onApplied(firstSheet: string | null): void; onClose(): void }) {
  const [queries, setQueries] = useState<PqQueryView[] | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [current, setCurrent] = useState<string | null>(null);
  const [files, setFiles] = useState<Record<string, string>>({});
  const [logins, setLogins] = useState<Record<string, PqDbLogin>>({});
  const [results, setResults] = useState<PqAppliedView[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  useEffect(() => {
    void api.powerQueries().then(
      (list) => {
        setQueries(list);
        setSelected(defaultSelection(list));
        setCurrent(list[0]?.name ?? null);
        const drafts = list.flatMap((q) => (q.source.database ? [[q.name, q.source.database] as const] : []));
        setLogins(Object.fromEntries(drafts.map(([name, d]) => [name, { id: crypto.randomUUID(), server: d.server, database: d.database, user: "", password: "", tls_off: false }])));
      },
      (e) => setError(errorText(e)),
    );
  }, []);

  const list = queries ?? [];
  const applied = useMemo(() => new Set(withDependencies(list, selected)), [list, selected]);
  const needed = useMemo(() => neededFiles(list, selected), [list, selected]);
  const databases = useMemo(() => neededDatabases(list, selected), [list, selected]);
  const cur = list.find((q) => q.name === current) ?? null;
  const editLogin = (name: string, patch: Partial<PqDbLogin>) => setLogins((l) => ({ ...l, [name]: { ...l[name], ...patch } }));

  const toggle = (name: string) =>
    setSelected((s) => {
      const next = new Set(s);
      if (next.has(name)) next.delete(name);
      else next.add(name);
      return next;
    });
  const pickFile = async (path: string) => {
    const picked = await openDialog({ multiple: false });
    if (picked && !Array.isArray(picked)) setFiles((f) => ({ ...f, [path]: picked }));
  };
  const apply = async () => {
    setBusy(true);
    setError("");
    try {
      const out = await api.applyPowerQueries([...selected], files, databaseLogins(databases, logins));
      setResults(out);
      props.onApplied(out.find((r) => r.sheet && !r.dependency)?.sheet ?? out.find((r) => r.sheet)?.sheet ?? null);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };

  if (results) {
    return (
      <Modal title={tr("Power Query 가져오기")} onClose={props.onClose} wide>
        <div className="modal-body pq-body">
          <table className="cf-table">
            <thead>
              <tr>
                <th>{tr("쿼리")}</th>
                <th>{tr("결과")}</th>
                <th>{tr("데이터 시트")}</th>
                <th>{tr("행")}</th>
              </tr>
            </thead>
            <tbody>
              {results.map((r) => (
                <tr key={r.name}>
                  <td>
                    {r.name}
                    {r.dependency && <span className="muted"> ({tr("참조되어 함께 가져옴")})</span>}
                  </td>
                  <td className={r.complete ? "" : "err-text"}>{statusText(appliedStatus(r))}</td>
                  <td>{r.sheet ?? ""}</td>
                  <td>{r.rows ?? ""}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {results
            .filter((r) => !r.complete)
            .map((r) => (
              <div key={r.name} className="pq-detail">
                <h4>{r.name}</h4>
                {r.error && <p className="err-text">{r.error}</p>}
                <StepList steps={r.steps} stopped={r.stopped} skipped={r.skipped} />
              </div>
            ))}
          <p className="muted">
            {tr("바꾼 단계는 저장된 파이프라인(쿼리 이름)으로 남고, 원래 M 코드와 단계 이름도 함께 저장됩니다. 멈춘 단계부터는 데이터 정리 화면에서 이어서 만드세요.")}
          </p>
        </div>
        <div className="actions">
          <button onClick={props.onClose}>{tr("닫기")}</button>
        </div>
      </Modal>
    );
  }

  return (
    <Modal title={tr("Power Query 가져오기")} onClose={props.onClose} wide>
      <div className="modal-body pq-body">
        {queries === null && !error && <p className="muted">{tr("확인 중…")}</p>}
        {queries !== null && queries.length === 0 && <p className="muted">{tr("이 통합 문서에는 Power Query 쿼리가 없습니다.")}</p>}
        {list.length > 0 && (
          <div className="pq-split">
            <table className="cf-table pq-list">
              <thead>
                <tr>
                  <th></th>
                  <th>{tr("쿼리")}</th>
                  <th>{tr("Excel 로드 설정")}</th>
                  <th>{tr("변환")}</th>
                </tr>
              </thead>
              <tbody>
                {list.map((q) => (
                  <tr key={q.name} className={q.name === current ? "on" : ""} onClick={() => setCurrent(q.name)}>
                    <td>
                      <input type="checkbox" checked={selected.has(q.name)} onChange={() => toggle(q.name)} aria-label={tr("가져오기")} />
                    </td>
                    <td>
                      {q.name}
                      {!selected.has(q.name) && applied.has(q.name) && <span className="muted"> ({tr("참조되어 함께 가져옴")})</span>}
                    </td>
                    <td>
                      {q.load_to_sheet
                        ? `${tr("시트 표")}${q.target_table ? `: ${q.target_table}` : ""}`
                        : q.load_to_data_model
                          ? tr("데이터 모델")
                          : tr("연결만")}
                    </td>
                    <td>{statusText(queryStatus(q))}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            {cur && (
              <div className="pq-detail">
                <h4>{cur.name}</h4>
                <div>
                  {tr("원본")}: {sourceText(cur.source)}
                </div>
                {cur.source.database_error && <div className="err-text">{cur.source.database_error}</div>}
                <div>
                  {tr("데이터 시트")}: {cur.sheet}
                </div>
                {cur.uses.length > 0 && (
                  <div>
                    {tr("참조하는 쿼리")}: {cur.uses.join(", ")}
                  </div>
                )}
                <StepList steps={cur.steps} stopped={cur.stopped} skipped={cur.skipped} />
                <details>
                  <summary>{tr("M 코드")}</summary>
                  <pre className="pq-code">{cur.code}</pre>
                </details>
              </div>
            )}
          </div>
        )}
        {needed.length > 0 && (
          <div className="pq-files">
            <div>{tr("쿼리가 읽는 파일 (다른 PC의 경로라면 지금 위치를 고르세요)")}</div>
            {needed.map((path) => (
              <div key={path} className="cf-row">
                <span className="pq-path" title={path}>{path}</span>
                <span>→</span>
                <input value={files[path] ?? ""} placeholder={tr("적힌 경로 그대로")} onChange={(e) => setFiles((f) => ({ ...f, [path]: e.target.value }))} />
                <button onClick={() => void pickFile(path)}>{tr("찾아보기...")}</button>
              </div>
            ))}
          </div>
        )}
        {databases.length > 0 && (
          <div className="pq-files">
            <div>{tr("데이터베이스 원본: 계정을 넣으면 CellX DB 연결을 만들어 가져옵니다. 사용자를 비우면 같은 서버의 위 계정을 씁니다.")}</div>
            {databases.map((q) => {
              const login = logins[q.name];
              if (!login) return null;
              return (
                <div key={q.name} className="pq-detail">
                  <b>{q.name}</b>
                  <div className="cf-row">
                    <label>{tr("서버")} <input type="text" value={login.server} onChange={(e) => editLogin(q.name, { server: e.target.value })} /></label>
                    <label>{tr("데이터베이스")} <input type="text" value={login.database} onChange={(e) => editLogin(q.name, { database: e.target.value })} /></label>
                    <label>{tr("사용자")} <input type="text" value={login.user} autoComplete="off" onChange={(e) => editLogin(q.name, { user: e.target.value })} /></label>
                    <label>{tr("비밀번호 (선택)")} <input type="password" value={login.password} autoComplete="off" onChange={(e) => editLogin(q.name, { password: e.target.value })} /></label>
                    <label><input type="checkbox" checked={login.tls_off} onChange={(e) => editLogin(q.name, { tls_off: e.target.checked })} /> {tr("TLS 없이 연결")}</label>
                  </div>
                  <pre className="pq-code">{q.source.database?.query}</pre>
                </div>
              );
            })}
          </div>
        )}
        <p className="muted">
          {tr("고른 쿼리와 그 쿼리가 참조하는 쿼리를 데이터 시트로 가져옵니다. 같은 이름의 데이터 시트는 바뀝니다. 바꿀 수 없는 단계에서 멈추고, 그 앞까지만 가져옵니다.")}
        </p>
        {error && <p role="alert" className="err-text">{error}</p>}
      </div>
      <div className="actions">
        <button className="primary" disabled={busy || selected.size === 0} onClick={() => void apply()}>
          {busy ? tr("가져오는 중…") : tr("가져오기")}
        </button>
        {busy && databases.length > 0 && (
          <button onClick={() => databases.forEach((q) => void api.cancelConnectorFetch(logins[q.name]?.id ?? ""))}>{tr("중지")}</button>
        )}
        <button onClick={props.onClose}>{tr("취소")}</button>
      </div>
    </Modal>
  );
}
