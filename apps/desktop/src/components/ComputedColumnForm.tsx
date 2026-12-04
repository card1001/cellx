import { tr } from "../i18n";
import type { ArithmeticOperator } from "../api";
import { ARITHMETIC_OPERATORS, operatorSymbol, type ComputedDraft, type OperandDraft } from "../computedColumn";

const NUMBER = "\u0000number";

function OperandField({ label, draft, columns, onChange }: {
  label: string;
  draft: OperandDraft;
  columns: string[];
  onChange: (draft: OperandDraft) => void;
}) {
  return <>
    <label>{label}
      <select value={draft.kind === "number" ? NUMBER : draft.value} onChange={(e) => onChange(
        e.target.value === NUMBER ? { kind: "number", value: draft.kind === "number" ? draft.value : "1" } : { kind: "column", value: e.target.value },
      )}>
        <option value="">{tr("열 선택")}</option>
        {columns.map((name) => <option key={name} value={name}>{name}</option>)}
        <option value={NUMBER}>{tr("숫자 입력")}</option>
      </select>
    </label>
    {draft.kind === "number" && <label>{tr("숫자")}
      <input type="number" value={draft.value} onChange={(e) => onChange({ kind: "number", value: e.target.value })} />
    </label>}
  </>;
}

/** The "computed column" part of the data cleaning form (an Excel formula such as `=B2*C2`). */
export function ComputedColumnForm({ draft, columns, onChange }: {
  draft: ComputedDraft;
  columns: string[];
  onChange: (draft: ComputedDraft) => void;
}) {
  return <>
    <h5>{tr("계산 열")}</h5>
    <label>{tr("계산 열 이름")}
      <input value={draft.asName} placeholder={tr("비우면 계산 열 없음")}
        onChange={(e) => onChange({ ...draft, asName: e.target.value })} />
    </label>
    {draft.asName.trim() && <>
      <OperandField label={tr("왼쪽 값")} draft={draft.left} columns={columns} onChange={(left) => onChange({ ...draft, left })} />
      <label>{tr("연산")}
        <select value={draft.operator} onChange={(e) => onChange({ ...draft, operator: e.target.value as ArithmeticOperator })}>
          {ARITHMETIC_OPERATORS.map((op) => <option key={op} value={op}>{operatorSymbol(op)}</option>)}
        </select>
      </label>
      <OperandField label={tr("오른쪽 값")} draft={draft.right} columns={columns} onChange={(right) => onChange({ ...draft, right })} />
      <label>{tr("반올림 자릿수")}
        <input type="number" min={-15} max={15} value={draft.round} placeholder={tr("비우면 반올림 안 함")}
          onChange={(e) => onChange({ ...draft, round: e.target.value })} />
      </label>
    </>}
  </>;
}
