import { tr } from "../i18n";
import {
  CONDITION_TESTS, conditionTestLabel, newConditionalRule, testNeedsOperand,
  type ConditionalDraft, type ConditionalRuleDraft, type ConditionTest,
} from "../conditionalColumn";

/**
 * The "conditional column" part of the data cleaning form (Excel IF/IFS,
 * Power Query "Conditional column"): rules checked from the top, first match wins.
 */
export function ConditionalColumnForm({ draft, columns, onChange }: {
  draft: ConditionalDraft;
  columns: string[];
  onChange: (draft: ConditionalDraft) => void;
}) {
  const setRule = (index: number, patch: Partial<ConditionalRuleDraft>) =>
    onChange({ ...draft, rules: draft.rules.map((rule, i) => (i === index ? { ...rule, ...patch } : rule)) });
  return <>
    <h5>{tr("조건 열 추가")}</h5>
    {draft.rules.map((rule, index) => (
      <div className="transform-rule" key={index}>
        <span>{index === 0 ? tr("만약") : tr("아니면 만약")}</span>
        <select aria-label={tr("조건 열")} value={rule.column} onChange={(e) => setRule(index, { column: e.target.value })}>
          <option value="">{tr("열 선택")}</option>
          {columns.map((name) => <option key={name} value={name}>{name}</option>)}
        </select>
        <select aria-label={tr("조건")} value={rule.test} onChange={(e) => setRule(index, { test: e.target.value as ConditionTest })}>
          {CONDITION_TESTS.map((test) => <option key={test} value={test}>{conditionTestLabel(test)}</option>)}
        </select>
        {testNeedsOperand(rule.test) &&
          <input aria-label={tr("비교 값")} value={rule.operand} onChange={(e) => setRule(index, { operand: e.target.value })} />}
        <span>→</span>
        <input aria-label={tr("넣을 값")} placeholder={tr("넣을 값")} value={rule.output}
          onChange={(e) => setRule(index, { output: e.target.value })} />
        <button type="button" onClick={() => onChange({ ...draft, rules: draft.rules.filter((_, i) => i !== index) })}>
          {tr("삭제")}
        </button>
      </div>
    ))}
    <button type="button" onClick={() => onChange({ ...draft, rules: [...draft.rules, newConditionalRule(columns[0] ?? "")] })}>
      {tr("조건 추가")}
    </button>
    {draft.rules.length > 0 && <>
      <label>{tr("그 외 값")}
        <input value={draft.otherwise} placeholder={tr("비우면 빈 값(NULL)")}
          onChange={(e) => onChange({ ...draft, otherwise: e.target.value })} />
      </label>
      <label>{tr("결과 열 이름")}
        <input value={draft.asName} onChange={(e) => onChange({ ...draft, asName: e.target.value })} />
      </label>
      <p className="muted">{tr("위에서부터 처음 맞는 조건의 값을 넣습니다. 숫자만 넣으면 숫자 열, 섞이면 텍스트 열이 됩니다.")}</p>
    </>}
  </>;
}
