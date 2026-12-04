import type { TextExtract, TransformStep } from "./api";
import { tr } from "./i18n";

/** The choices of the "extract text" form; `before_last`/`after_last` use the last delimiter. */
export type ExtractChoice = "first" | "last" | "before" | "after" | "before_last" | "after_last";

export const EXTRACT_CHOICES: ExtractChoice[] = ["first", "last", "before", "after", "before_last", "after_last"];

export interface ExtractDraft { column: string; choice: ExtractChoice; amount: string; asName: string }

export const emptyExtractDraft = (): ExtractDraft => ({ column: "", choice: "after", amount: "@", asName: "" });

export const choiceTakesCount = (choice: ExtractChoice) => choice === "first" || choice === "last";

export function extractChoiceLabel(choice: ExtractChoice): string {
  switch (choice) {
    case "first": return tr("앞 n글자 (LEFT)");
    case "last": return tr("뒤 n글자 (RIGHT)");
    case "before": return tr("첫 구분자 앞 (TEXTBEFORE)");
    case "after": return tr("첫 구분자 뒤 (TEXTAFTER)");
    case "before_last": return tr("마지막 구분자 앞");
    case "after_last": return tr("마지막 구분자 뒤");
  }
}

/** The step the form describes, or null when no column is chosen. */
export function extractStep(draft: ExtractDraft): TransformStep | null {
  if (!draft.column) return null;
  let extract: TextExtract;
  if (choiceTakesCount(draft.choice)) {
    const count = Number(draft.amount);
    if (!Number.isInteger(count) || count < 1) throw new Error(tr("추출할 글자 수는 1 이상의 정수여야 합니다."));
    extract = { kind: draft.choice as "first" | "last", count };
  } else {
    if (!draft.amount) throw new Error(tr("추출 구분자를 입력하세요."));
    const fromEnd = draft.choice.endsWith("_last");
    extract = { kind: draft.choice.startsWith("before") ? "before" : "after", delimiter: draft.amount, from_end: fromEnd };
  }
  const asName = draft.asName.trim();
  return { type: "extract_text", column: draft.column, extract, as_name: asName || null };
}

export function extractDraft(step: TransformStep): ExtractDraft | null {
  if (step.type !== "extract_text") return null;
  const e = step.extract;
  const asName = step.as_name ?? "";
  if ("count" in e) return { column: step.column, choice: e.kind, amount: String(e.count), asName };
  const choice: ExtractChoice = e.from_end ? `${e.kind}_last` : e.kind;
  return { column: step.column, choice, amount: e.delimiter, asName };
}

/** `email → domain: after "@"` for the step list. */
export function describeExtract(step: Extract<TransformStep, { type: "extract_text" }>): string {
  const draft = extractDraft(step)!;
  const target = step.as_name ? `${step.column} → ${step.as_name}` : step.column;
  const amount = choiceTakesCount(draft.choice) ? draft.amount : `"${draft.amount}"`;
  return `${target}: ${extractChoiceLabel(draft.choice)} ${amount}`;
}
