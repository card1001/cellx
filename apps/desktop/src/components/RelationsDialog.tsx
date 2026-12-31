// 데이터 탭 → 관계: the relationships of the data model (docs/design/data-model.md),
// like Excel's "Manage Relationships".
import { useEffect, useState } from "react";
import { errorText, api } from "../api";
import type { RelationshipKeys, RelationshipStatus, TableInfo } from "../api";
import { tr } from "../i18n";
import { keyColumns, relationshipEnd } from "../relationships";
import { Modal } from "./Dialogs";

export function RelationsDialog(props: { tables: TableInfo[]; onChanged(): void; onClose(): void }) {
  const [list, setList] = useState<RelationshipStatus[]>([]);
  const [suggestions, setSuggestions] = useState<RelationshipKeys[]>([]);
  const [sel, setSel] = useState<number | null>(null);
  const [draft, setDraft] = useState<RelationshipKeys | null>(null);
  const [busy, setBusy] = useState(true);
  const [error, setError] = useState("");

  const load = async () => {
    setList(await api.relationships());
    setSuggestions(await api.suggestRelationships());
  };
  /** Runs one change (or the first load), then reads the model again. */
  const run = async (change?: () => Promise<unknown>) => {
    setBusy(true);
    setError("");
    try {
      if (change) {
        await change();
        props.onChanged();
      }
      await load();
      return true;
    } catch (e) {
      setError(errorText(e));
      return false;
    } finally {
      setBusy(false);
    }
  };
  useEffect(() => {
    void run();
  }, []);

  const columnsOf = (table: string) => props.tables.find((t) => t.name === table)?.columns ?? [];
  const startDraft = () => {
    const from = props.tables[0];
    const to = props.tables[1];
    setError("");
    setDraft({ from_table: from.name, from_column: from.columns[0]?.name ?? "", to_table: to.name, to_column: keyColumns(to.columns, from.columns[0])[0]?.name ?? "" });
  };

  const side = (label: string, table: string, column: string, columns: TableInfo["columns"], onTable: (t: string) => void, onColumn: (c: string) => void) => (
    <fieldset>
      <legend>{label}</legend>
      <label>
        {tr("데이터 시트")}
        <select value={table} onChange={(e) => onTable(e.target.value)}>
          {props.tables.map((t) => (
            <option key={t.name} value={t.name}>{t.name}</option>
          ))}
        </select>
      </label>
      <label>
        {tr("열")}
        <select value={column} onChange={(e) => onColumn(e.target.value)}>
          {columns.map((c) => (
            <option key={c.name} value={c.name}>{c.name}</option>
          ))}
        </select>
      </label>
    </fieldset>
  );

  /** Keeps the one-side column valid for the chosen many-side column. */
  const change = (patch: Partial<RelationshipKeys>) => {
    const next = { ...draft!, ...patch };
    const fromColumns = columnsOf(next.from_table);
    if (!fromColumns.some((c) => c.name === next.from_column)) next.from_column = fromColumns[0]?.name ?? "";
    const allowed = keyColumns(columnsOf(next.to_table), fromColumns.find((c) => c.name === next.from_column));
    if (!allowed.some((c) => c.name === next.to_column)) next.to_column = allowed[0]?.name ?? "";
    setDraft(next);
  };

  return (
    <Modal title={tr(draft ? "새 관계" : "관계 관리")} wide onClose={props.onClose}>
      <div className="modal-body">
        {draft ? (
          <form
            className="fmt-form"
            onSubmit={async (e) => {
              e.preventDefault();
              if (await run(() => api.addRelationship(draft))) setDraft(null);
            }}
          >
            {side(tr("다 쪽 (외래 키)"), draft.from_table, draft.from_column, columnsOf(draft.from_table), (t) => change({ from_table: t }), (c) => change({ from_column: c }))}
            {side(
              tr("일 쪽 (고유 키)"),
              draft.to_table,
              draft.to_column,
              keyColumns(columnsOf(draft.to_table), columnsOf(draft.from_table).find((c) => c.name === draft.from_column)),
              (t) => change({ to_table: t }),
              (c) => change({ to_column: c }),
            )}
            <p className="muted">{tr("일 쪽 열의 값은 중복이 없어야 합니다. 두 열의 형식이 같아야 합니다.")}</p>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || !draft.from_column || !draft.to_column}>{tr("확인")}</button>
              <button type="button" onClick={() => (setDraft(null), setError(""))}>{tr("취소")}</button>
            </div>
          </form>
        ) : (
          <>
            <div className="cf-row">
              <button disabled={busy || props.tables.length < 2} onClick={startDraft}>{tr("새로 만들기...")}</button>
              <button disabled={busy || sel === null} onClick={() => void run(() => api.deleteRelationship(sel!)).then(() => setSel(null))}>{tr("삭제")}</button>
            </div>
            {props.tables.length < 2 && <p className="muted">{tr("관계를 만들려면 데이터 시트가 두 개 이상 필요합니다.")}</p>}
            <table className="cf-table">
              <thead>
                <tr>
                  <th>{tr("다 쪽 (외래 키)")}</th>
                  <th>{tr("일 쪽 (고유 키)")}</th>
                  <th>{tr("상태")}</th>
                </tr>
              </thead>
              <tbody>
                {list.length === 0 && (
                  <tr>
                    <td colSpan={3} className="muted">{busy ? tr("확인 중…") : tr("정의된 관계가 없습니다.")}</td>
                  </tr>
                )}
                {list.map((r) => (
                  <tr key={r.id} className={sel === r.id ? "on" : ""} aria-selected={sel === r.id} tabIndex={0} onClick={() => setSel(r.id)} onKeyDown={(e) => e.key === " " && (e.preventDefault(), setSel(r.id))}>
                    <td>{relationshipEnd(r.from_table, r.from_column)}</td>
                    <td>{relationshipEnd(r.to_table, r.to_column)}</td>
                    <td>{r.status.state === "ok" ? tr("사용 가능") : r.message}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            {suggestions.length > 0 && (
              <>
                <p>{tr("추천 (이름이 같은 열)")}</p>
                <table className="cf-table">
                  <tbody>
                    {suggestions.map((s) => (
                      <tr key={`${s.from_table}[${s.from_column}]${s.to_table}`}>
                        <td>{relationshipEnd(s.from_table, s.from_column)} → {relationshipEnd(s.to_table, s.to_column)}</td>
                        <td><button disabled={busy} onClick={() => void run(() => api.addRelationship(s))}>{tr("추가")}</button></td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </>
            )}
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
