// 데이터 탭 → 측정값: the measures of the data model (docs/design/data-model.md),
// like Excel Power Pivot's "Manage Measures".
import { useEffect, useState } from "react";
import { api, errorText } from "../api";
import type { Measure, TableInfo } from "../api";
import { tr } from "../i18n";
import { Modal } from "./Dialogs";

type Draft = Measure & { old: string | null };

export function MeasuresDialog(props: { tables: TableInfo[]; onChanged(): void; onClose(): void }) {
  const [list, setList] = useState<Measure[]>([]);
  const [sel, setSel] = useState<string | null>(null);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [preview, setPreview] = useState<string | null>(null);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState("");

  /** Runs one job; a change is followed by reading the measures again. */
  const run = async (job: () => Promise<unknown>) => {
    setBusy(true);
    setError("");
    try {
      await job();
      return true;
    } catch (e) {
      setError(errorText(e));
      return false;
    } finally {
      setBusy(false);
    }
  };
  const load = async () => setList(await api.measures());
  const change = (job: () => Promise<unknown>) =>
    run(async () => {
      await job();
      props.onChanged();
      await load();
    });
  useEffect(() => {
    void run(load);
  }, []);

  const edit = (next: Draft | null) => {
    setDraft(next);
    setPreview(null);
    setError("");
  };
  const patch = (p: Partial<Draft>) => {
    setDraft({ ...draft!, ...p });
    setPreview(null);
  };
  const selected = list.find((m) => m.name === sel);

  return (
    <Modal title={tr(draft ? (draft.old ? "측정값 편집" : "새 측정값") : "측정값 관리")} wide onClose={props.onClose}>
      <div className="modal-body">
        {draft ? (
          <form
            className="fmt-form"
            onSubmit={async (e) => {
              e.preventDefault();
              const { old, ...measure } = draft;
              if (await change(() => api.saveMeasure(old, measure))) {
                setSel(measure.name.trim());
                edit(null);
              }
            }}
          >
            <label>
              {tr("홈 표")}
              <select value={draft.table} onChange={(e) => patch({ table: e.target.value })}>
                {props.tables.map((t) => (
                  <option key={t.name} value={t.name}>{t.name}</option>
                ))}
              </select>
            </label>
            <label>
              {tr("이름")}
              <input autoFocus value={draft.name} onChange={(e) => patch({ name: e.target.value })} />
            </label>
            <label>
              {tr("식")}
              <textarea value={draft.expression} spellCheck={false} onChange={(e) => patch({ expression: e.target.value })} placeholder={`SUM(${draft.table}[${props.tables.find((t) => t.name === draft.table)?.columns[0]?.name ?? ""}])`} />
            </label>
            <p className="muted">{tr("사용할 수 있는 함수:")} SUM, AVERAGE, MIN, MAX, COUNT, COUNTROWS, DISTINCTCOUNT, DISTINCTCOUNTNOBLANK, DIVIDE, CALCULATE, ALL</p>
            <label>
              {tr("소수 자릿수")}
              <input type="number" min={0} max={6} value={draft.decimals ?? ""} onChange={(e) => patch({ decimals: e.target.value === "" ? null : Math.min(6, Math.max(0, Number(e.target.value))) })} />
            </label>
            <div className="cf-row">
              <button type="button" disabled={busy || !draft.expression.trim()} onClick={() => void run(async () => setPreview(await api.measurePreview(draft.expression, draft.decimals)))}>{tr("미리 보기")}</button>
              {preview !== null && <span role="status">{tr("전체 값:")} {preview === "" ? tr("(빈 값)") : preview}</span>}
            </div>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || !draft.name.trim() || !draft.expression.trim()}>{tr("확인")}</button>
              <button type="button" onClick={() => edit(null)}>{tr("취소")}</button>
            </div>
          </form>
        ) : (
          <>
            <div className="cf-row">
              <button disabled={busy || props.tables.length === 0} onClick={() => edit({ old: null, name: "", table: selected?.table ?? props.tables[0].name, expression: "", decimals: null })}>{tr("새로 만들기...")}</button>
              <button disabled={busy || !selected} onClick={() => edit({ ...selected!, old: selected!.name })}>{tr("편집")}</button>
              <button disabled={busy || !selected} onClick={() => void change(() => api.deleteMeasure(selected!.name)).then((ok) => ok && setSel(null))}>{tr("삭제")}</button>
            </div>
            {props.tables.length === 0 && <p className="muted">{tr("측정값을 만들려면 데이터 시트가 필요합니다.")}</p>}
            <table className="cf-table">
              <thead>
                <tr>
                  <th>{tr("이름")}</th>
                  <th>{tr("홈 표")}</th>
                  <th>{tr("식")}</th>
                </tr>
              </thead>
              <tbody>
                {list.length === 0 && (
                  <tr>
                    <td colSpan={3} className="muted">{busy ? tr("확인 중…") : tr("정의된 측정값이 없습니다.")}</td>
                  </tr>
                )}
                {list.map((m) => (
                  <tr key={m.name} className={sel === m.name ? "on" : ""} aria-selected={sel === m.name} tabIndex={0} onClick={() => setSel(m.name)} onDoubleClick={() => edit({ ...m, old: m.name })} onKeyDown={(e) => e.key === " " && (e.preventDefault(), setSel(m.name))}>
                    <td>{m.name}</td>
                    <td>{m.table}</td>
                    <td>{m.expression}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </>
        )}
        {error && <p role="alert" style={{ color: "var(--danger, #b42318)" }}>{error}</p>}
      </div>
      {!draft && (
        <div className="actions">
          <button onClick={props.onClose}>{tr("닫기")}</button>
        </div>
      )}
    </Modal>
  );
}
