import { tr } from "../i18n";
import type { AggregateFunction } from "../api";
import { AGGREGATE_FUNCTIONS } from "../transformSteps";
import type { PivotDraft } from "../pivotColumn";

/** The "pivot column" part of the data cleaning form (Power Query "Pivot column", an Excel pivot's column labels). */
export function PivotColumnForm({ draft, columns, busy, onChange, onLoadValues }: {
  draft: PivotDraft;
  columns: string[];
  busy: boolean;
  onChange: (draft: PivotDraft) => void;
  /** Fill the values from the data (the column's distinct values after the earlier steps). */
  onLoadValues: () => void;
}) {
  return <>
    <h5>{tr("열 피벗")}</h5>
    <label>{tr("값을 새 열로 만들 열")}
      <select value={draft.column} onChange={(e) => onChange({ ...draft, column: e.target.value })}>
        <option value="">{tr("열 피벗 안 함")}</option>
        {columns.map((name) => <option key={name} value={name}>{name}</option>)}
      </select>
    </label>
    {draft.column && <>
      <label>{tr("새 열이 될 값 (쉼표로 구분)")}
        <input value={draft.valuesText} placeholder={tr("예: 1월, 2월, 3월")}
          onChange={(e) => onChange({ ...draft, valuesText: e.target.value })} />
      </label>
      <button type="button" disabled={busy} onClick={onLoadValues}>{tr("데이터에서 값 불러오기")}</button>
      <label>{tr("값 열")}
        <select value={draft.valueColumn} onChange={(e) => onChange({ ...draft, valueColumn: e.target.value })}>
          <option value="">{tr("행 개수 세기")}</option>
          {columns.filter((name) => name !== draft.column).map((name) => <option key={name} value={name}>{name}</option>)}
        </select>
      </label>
      {draft.valueColumn && <label>{tr("집계 함수")}
        <select value={draft.function} onChange={(e) => onChange({ ...draft, function: e.target.value as AggregateFunction })}>
          {AGGREGATE_FUNCTIONS.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
        </select>
      </label>}
      <p className="muted">{tr("나머지 열 값이 같은 행끼리 한 행으로 모으고, 값마다 새 열에 집계합니다. 목록에 없는 값의 행은 빠집니다.")}</p>
    </>}
  </>;
}
