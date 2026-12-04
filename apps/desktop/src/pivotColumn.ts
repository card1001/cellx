import type { AggregateFunction, Scalar, TransformPreview, TransformStep } from "./api";
import { tr } from "./i18n";

/** The "pivot column" form: the column whose values become columns, those values, and what each cell holds. */
export interface PivotDraft { column: string; valuesText: string; valueColumn: string; function: AggregateFunction }

export const MAX_PIVOT_VALUES = 1024;

export const emptyPivotDraft = (): PivotDraft => ({ column: "", valuesText: "", valueColumn: "", function: "sum" });

/** The values typed in the form, comma separated; a value with a comma is written in double quotes. */
export function parsePivotValues(text: string): string[] {
  const values: string[] = [];
  const pattern = /\s*(?:"((?:[^"]|"")*)"|([^,]*))\s*(?:,|$)/g;
  let match: RegExpExecArray | null;
  while (pattern.lastIndex < text.length && (match = pattern.exec(text))) {
    const value = match[1] !== undefined ? match[1].replace(/""/g, "\"") : match[2].trim();
    if (value) values.push(value);
    if (match[0] === "") break;
  }
  return values;
}

export function formatPivotValues(values: string[]): string {
  return values.map((value) => (/[",]|^\s|\s$/.test(value) ? `"${value.replace(/"/g, "\"\"")}"` : value)).join(", ");
}

/** The step the form describes, or null when no column is picked. */
export function pivotStep(draft: PivotDraft): TransformStep | null {
  if (!draft.column) return null;
  const values = parsePivotValues(draft.valuesText);
  if (!values.length) throw new Error(tr("새 열로 만들 값을 입력하세요."));
  if (values.length > MAX_PIVOT_VALUES) throw new Error(tr("새 열로 만들 값은 1,024개까지입니다."));
  const valueColumn = draft.valueColumn || null;
  if (valueColumn === draft.column) throw new Error(tr("피벗할 열과 값 열은 달라야 합니다."));
  if (!valueColumn && draft.function !== "count") throw new Error(tr("개수 외 집계에는 값 열을 고르세요."));
  return { type: "pivot_column", column: draft.column, values, value_column: valueColumn, function: valueColumn ? draft.function : "count" };
}

export function pivotDraft(step: TransformStep): PivotDraft | null {
  if (step.type !== "pivot_column") return null;
  return { column: step.column, valuesText: formatPivotValues(step.values), valueColumn: step.value_column ?? "", function: step.function };
}

/**
 * Steps that list the distinct values of `column` as text
 * after `before` (the steps ahead of the pivot), in the column's sort order.
 * Each value is cast to text the way the pivot compares it, so `1.0` in a number column is listed as "1.0".
 */
export function pivotValueSteps(before: TransformStep[], column: string): TransformStep[] {
  return [
    ...before,
    { type: "select_columns", columns: [column] },
    { type: "filter", predicate: { op: "is_null", column, negated: true } },
    { type: "remove_duplicates", columns: [column] },
    // Sorted by the column's own type (2 before 10), then turned into text.
    { type: "sort", keys: [{ column, descending: false }] },
    { type: "cast_column", column, target: "text", invalid_to_null: true },
    { type: "limit", rows: MAX_PIVOT_VALUES + 1 },
  ];
}

/** The values a `pivotValueSteps` preview found; `more` when there are more than a pivot can take. */
export function pivotValuesFromPreview(preview: TransformPreview): { values: string[]; more: boolean } {
  const text = (value: Scalar) => ("v" in value ? String(value.v) : "");
  const values = preview.rows.map((row) => text(row[0])).filter((value) => value.trim() && value.toLowerCase() !== "_rid");
  return { values: values.slice(0, MAX_PIVOT_VALUES), more: values.length > MAX_PIVOT_VALUES };
}

/** `month → 1, 2, 3 (SUM amount)` for the step list. */
export function describePivot(step: Extract<TransformStep, { type: "pivot_column" }>): string {
  const shown = step.values.length > 5 ? `${step.values.slice(0, 5).join(", ")} … (${step.values.length})` : step.values.join(", ");
  const cell = step.value_column ? `${step.function.toUpperCase()} ${step.value_column}` : "COUNT";
  return `${step.column} → ${shown} (${cell})`;
}
