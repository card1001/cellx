import type { ColumnKind, CompareOperator, FilterExpr, TextMatchMode, TransformStep, TransformValue } from "./api";
import { tr } from "./i18n";

/** What one rule of the "conditional column" form checks. */
export type ConditionTest = CompareOperator | "contains" | "starts_with" | "ends_with" | "is_null" | "is_not_null";

export const CONDITION_TESTS: ConditionTest[] = [
  "equal", "not_equal", "greater_than", "greater_than_or_equal", "less_than", "less_than_or_equal",
  "contains", "starts_with", "ends_with", "is_null", "is_not_null",
];

/** One row of the form: if `column` passes `test` against `operand`, the new column gets `output`. */
export interface ConditionalRuleDraft { column: string; test: ConditionTest; operand: string; output: string }

export interface ConditionalDraft { asName: string; rules: ConditionalRuleDraft[]; otherwise: string }

export const emptyConditionalDraft = (): ConditionalDraft => ({ asName: "group", rules: [], otherwise: "" });

export const newConditionalRule = (column = ""): ConditionalRuleDraft => ({ column, test: "equal", operand: "", output: "" });

export function conditionTestLabel(test: ConditionTest): string {
  switch (test) {
    case "equal": return "=";
    case "not_equal": return "≠";
    case "greater_than": return ">";
    case "greater_than_or_equal": return "≥";
    case "less_than": return "<";
    case "less_than_or_equal": return "≤";
    case "contains": return tr("포함");
    case "starts_with": return tr("시작 문자");
    case "ends_with": return tr("끝 문자");
    case "is_null": return tr("빈 값");
    case "is_not_null": return tr("빈 값 아님");
  }
}

export const testNeedsOperand = (test: ConditionTest) => test !== "is_null" && test !== "is_not_null";

const isNumberText = (text: string) => text.trim() !== "" && Number.isFinite(Number(text));

/**
 * A typed value for text typed into the form. Numbers stay numbers (so `100`
 * gives a number column, as Excel's IF would), `TRUE`/`FALSE` are true/false,
 * anything else is text.
 */
export function outputValue(text: string): TransformValue {
  if (isNumberText(text)) return { type: "number", value: Number(text) };
  const upper = text.trim().toUpperCase();
  if (upper === "TRUE" || upper === "FALSE") return { type: "boolean", value: upper === "TRUE" };
  return { type: "text", value: text };
}

/** The value a column is compared with, typed by the column's kind (unknown: by what was typed). */
function operandValue(column: string, text: string, kind: ColumnKind | undefined): TransformValue {
  if (kind === "Number" || (kind === undefined && isNumberText(text))) {
    if (!isNumberText(text)) throw new Error(tr("숫자 열 「{0}」과 비교할 값은 숫자여야 합니다.").replace("{0}", column));
    return { type: "number", value: Number(text) };
  }
  if (kind === "Bool") return { type: "boolean", value: text.trim().toUpperCase() === "TRUE" };
  return { type: "text", value: text };
}

function ruleCondition(rule: ConditionalRuleDraft, kinds: Record<string, ColumnKind>): FilterExpr {
  switch (rule.test) {
    case "is_null": return { op: "is_null", column: rule.column, negated: false };
    case "is_not_null": return { op: "is_null", column: rule.column, negated: true };
    case "contains": case "starts_with": case "ends_with": {
      if (!rule.operand) throw new Error(tr("조건 열: 찾을 텍스트를 입력하세요."));
      return { op: "text_match", column: rule.column, mode: rule.test as TextMatchMode, text: rule.operand, case_sensitive: false };
    }
    default:
      return { op: "compare", column: rule.column, operator: rule.test, value: operandValue(rule.column, rule.operand, kinds[rule.column]) };
  }
}

/**
 * The step the form describes, or null when no rule has a column yet.
 * `kinds` maps the source table's column names to their kinds; columns made
 * by earlier steps are missing from it.
 */
export function conditionalStep(draft: ConditionalDraft, kinds: Record<string, ColumnKind>): TransformStep | null {
  const rules = draft.rules.filter((rule) => rule.column);
  if (!rules.length) return null;
  if (!draft.asName.trim()) throw new Error(tr("조건 열 이름을 입력하세요."));
  return {
    type: "conditional_column",
    as_name: draft.asName.trim(),
    rules: rules.map((rule) => {
      if (rule.output === "") throw new Error(tr("조건 열: 조건마다 넣을 값을 입력하세요."));
      return { condition: ruleCondition(rule, kinds), value: outputValue(rule.output) };
    }),
    default: draft.otherwise === "" ? null : outputValue(draft.otherwise),
  };
}

const valueText = (value: TransformValue) =>
  value.type === "boolean" ? (value.value ? "TRUE" : "FALSE") : String(value.value);

/** The form fields for a saved step; null when a condition is one the form cannot show (and/or/not). */
export function conditionalDraft(step: TransformStep): ConditionalDraft | null {
  if (step.type !== "conditional_column") return null;
  const rules: ConditionalRuleDraft[] = [];
  for (const rule of step.rules) {
    const c = rule.condition;
    const output = valueText(rule.value);
    if (c.op === "is_null") rules.push({ column: c.column, test: c.negated ? "is_not_null" : "is_null", operand: "", output });
    else if (c.op === "text_match" && c.mode !== "not_contains" && !c.case_sensitive) rules.push({ column: c.column, test: c.mode, operand: c.text, output });
    else if (c.op === "compare") rules.push({ column: c.column, test: c.operator, operand: valueText(c.value), output });
    else return null;
  }
  return { asName: step.as_name, rules, otherwise: step.default ? valueText(step.default) : "" };
}

/** A short summary for the step list: `band: amount ≥ 100 → large, … (else small)`. */
export function describeConditional(step: Extract<TransformStep, { type: "conditional_column" }>): string {
  const draft = conditionalDraft(step);
  const first = draft?.rules[0];
  const head = first
    ? `${first.column} ${conditionTestLabel(first.test)}${testNeedsOperand(first.test) ? ` ${first.operand}` : ""} → ${first.output}`
    : tr("조건 {0}개").replace("{0}", String(step.rules.length));
  const more = step.rules.length > 1 ? ", …" : "";
  const otherwise = step.default ? ` (${tr("그 외")} ${valueText(step.default)})` : "";
  return `${step.as_name}: ${head}${more}${otherwise}`;
}
