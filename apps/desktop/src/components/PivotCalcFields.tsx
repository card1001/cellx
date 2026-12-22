// 계산 필드 in the pivot dialog's field list: use as a value, add, edit and delete.
import { useState } from "react";
import { api, errorText, type PivotCalcField, type PivotDef } from "../api";
import { tr } from "../i18n";
import { deleteCalculated, fieldInFormula, putCalculated, removeFieldValues } from "../pivotCalc";

type Draft = PivotCalcField & { old: string | null };

export function PivotCalcFields(props: { def: PivotDef; fields: string[]; onChange(def: PivotDef): void }) {
  const { def } = props;
  const list = def.calculated ?? [];
  const [draft, setDraft] = useState<Draft | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");

  /** Shows a change only when the core can compute it. */
  const apply = async (next: PivotDef) => {
    setBusy(true);
    setError("");
    try {
      props.onChange({ ...next, calculated: await api.checkPivotCalculated(next) });
      setDraft(null);
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  };
  const edit = (next: Draft | null) => {
    setDraft(next);
    setError("");
  };
  const save = () => {
    if (draft && !busy && draft.name.trim() && draft.formula.trim()) void apply(putCalculated(def, draft.old, { name: draft.name, formula: draft.formula }));
  };
  const names = [...props.fields, ...list.map((c) => c.name).filter((n) => n !== draft?.old)];

  return (
    <details open className="pivot-calc">
      <summary>{tr("계산 필드")}</summary>
      {list.map((c) => {
        const used = def.values.some((v) => !v.measure && v.field === c.name);
        return (
          <div key={c.name} className="pivot-field">
            <label className="check" title={`= ${c.formula}`}>
              <input
                type="checkbox"
                checked={used}
                disabled={busy || !!draft}
                onChange={() => props.onChange(used ? removeFieldValues(def, c.name) : { ...def, values: [...def.values, { field: c.name, agg: "Sum" }] })}
              />{" "}
              {c.name}
            </label>
            <span>
              <button type="button" disabled={busy || !!draft} aria-label={`${c.name} ${tr("편집")}`} onClick={() => edit({ ...c, old: c.name })}>{tr("편집")}</button>
              <button type="button" disabled={busy || !!draft} aria-label={`${c.name} ${tr("삭제")}`} onClick={() => void apply(deleteCalculated(def, c.name))}>{tr("삭제")}</button>
            </span>
          </div>
        );
      })}
      {draft ? (
        <div className="pivot-calc-form" onKeyDown={(e) => e.key === "Enter" && e.target instanceof HTMLInputElement && !e.nativeEvent.isComposing && (e.preventDefault(), save())}>
          <label>
            {tr("이름")}
            <input autoFocus value={draft.name} onChange={(e) => setDraft({ ...draft, name: e.target.value })} />
          </label>
          <label>
            {tr("수식")}
            <input value={draft.formula} spellCheck={false} onChange={(e) => setDraft({ ...draft, formula: e.target.value })} />
          </label>
          <select value="" aria-label={tr("필드 삽입")} onChange={(e) => e.target.value && setDraft({ ...draft, formula: `${draft.formula}${/[\s(]$|^$/.test(draft.formula) ? "" : " "}${fieldInFormula(e.target.value)}` })}>
            <option value="">{tr("필드 삽입")}</option>
            {names.map((n) => <option key={n} value={n}>{n}</option>)}
          </select>
          <div className="muted">{tr("각 필드의 합계로 계산합니다. 공백이나 기호가 있는 이름은 작은따옴표로 묶으세요.")}</div>
          <div className="cf-row">
            <button type="button" disabled={busy || !draft.name.trim() || !draft.formula.trim()} onClick={save}>{tr(draft.old === null ? "추가" : "수정")}</button>
            <button type="button" disabled={busy} onClick={() => edit(null)}>{tr("취소")}</button>
          </div>
        </div>
      ) : (
        <button type="button" disabled={busy} onClick={() => edit({ old: null, name: "", formula: "" })}>{tr("계산 필드 추가...")}</button>
      )}
      {error && <div role="alert" className="err-text">{error}</div>}
    </details>
  );
}
