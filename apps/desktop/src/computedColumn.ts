import type { ArithmeticOperator, Operand, TransformStep } from "./api";
import { tr } from "./i18n";

/** One side of the form: a column name, or a number typed in. */
export interface OperandDraft { kind: "column" | "number"; value: string }

export interface ComputedDraft { asName: string; left: OperandDraft; operator: ArithmeticOperator; right: OperandDraft; round: string }

export const ARITHMETIC_OPERATORS: ArithmeticOperator[] = ["add", "subtract", "multiply", "divide"];

export const emptyComputedDraft = (): ComputedDraft => ({
  asName: "", left: { kind: "column", value: "" }, operator: "multiply", right: { kind: "column", value: "" }, round: "",
});

export function operatorSymbol(operator: ArithmeticOperator): string {
  switch (operator) {
    case "add": return "+";
    case "subtract": return "−";
    case "multiply": return "×";
    case "divide": return "÷";
  }
}

function operand(draft: OperandDraft): Operand | null {
  if (draft.kind === "column") return draft.value ? { kind: "column", name: draft.value } : null;
  const text = draft.value.trim();
  const value = Number(text);
  if (!text || !Number.isFinite(value)) throw new Error(tr("계산 열의 숫자를 입력하세요."));
  return { kind: "number", value };
}

/** The step the form describes, or null when no new column name is given. */
export function computedStep(draft: ComputedDraft): TransformStep | null {
  const asName = draft.asName.trim();
  if (!asName) return null;
  const left = operand(draft.left);
  const right = operand(draft.right);
  if (!left || !right) throw new Error(tr("계산할 열을 고르세요."));
  let round: number | null = null;
  if (draft.round.trim()) {
    round = Number(draft.round);
    if (!Number.isInteger(round) || round < -15 || round > 15) throw new Error(tr("반올림 자릿수는 -15부터 15까지의 정수여야 합니다."));
  }
  return { type: "computed_column", as_name: asName, left, operator: draft.operator, right, round };
}

const operandDraft = (operand: Operand): OperandDraft =>
  operand.kind === "column" ? { kind: "column", value: operand.name } : { kind: "number", value: String(operand.value) };

export function computedDraft(step: TransformStep): ComputedDraft | null {
  if (step.type !== "computed_column") return null;
  return {
    asName: step.as_name, left: operandDraft(step.left), operator: step.operator, right: operandDraft(step.right),
    round: step.round == null ? "" : String(step.round),
  };
}

/** `amount = price × qty (ROUND 2)` for the step list. */
export function describeComputed(step: Extract<TransformStep, { type: "computed_column" }>): string {
  const side = (operand: Operand) => (operand.kind === "column" ? operand.name : String(operand.value));
  const text = `${step.as_name} = ${side(step.left)} ${operatorSymbol(step.operator)} ${side(step.right)}`;
  return step.round == null ? text : `${text} (${tr("반올림")} ${step.round})`;
}
