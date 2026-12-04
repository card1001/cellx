import { describe, expect, it } from "vitest";
import type { TransformPreview, TransformStep } from "./api";
import { emptyPivotDraft, formatPivotValues, parsePivotValues, pivotDraft, pivotStep, pivotValueSteps, pivotValuesFromPreview } from "./pivotColumn";
import { describeStep, fitsForm, selectionAfterSteps } from "./transformSteps";

describe("pivot column", () => {
  it("builds the step and round-trips through the form", () => {
    expect(pivotStep(emptyPivotDraft())).toBeNull();
    const sum = pivotStep({ column: "month", valuesText: " 1월, 2월 ,,3월", valueColumn: "amount", function: "sum" })!;
    expect(sum).toEqual({ type: "pivot_column", column: "month", values: ["1월", "2월", "3월"], value_column: "amount", function: "sum" });
    // Without a value column the cells count rows.
    const count = pivotStep({ column: "month", valuesText: "1", valueColumn: "", function: "count" })!;
    expect(count).toMatchObject({ value_column: null, function: "count" });
    for (const step of [sum, count]) expect(pivotStep(pivotDraft(step)!)).toEqual(step);
    expect(describeStep(sum)).toBe("열 피벗: month → 1월, 2월, 3월 (SUM amount)");
    expect(describeStep(count)).toBe("열 피벗: month → 1 (COUNT)");
  });

  it("reads quoted values with commas and writes them back quoted", () => {
    expect(parsePivotValues('a, "b, c", "say ""hi"""')).toEqual(["a", "b, c", 'say "hi"']);
    expect(formatPivotValues(["a", "b, c", 'say "hi"'])).toBe('a, "b, c", "say ""hi"""');
    expect(parsePivotValues(formatPivotValues([" x", "y"]))).toEqual([" x", "y"]);
  });

  it("rejects no values, the same value column, and a non-count aggregate without values", () => {
    expect(() => pivotStep({ column: "m", valuesText: " , ", valueColumn: "a", function: "sum" })).toThrow();
    expect(() => pivotStep({ column: "m", valuesText: "1", valueColumn: "m", function: "sum" })).toThrow();
    expect(() => pivotStep({ column: "m", valuesText: "1", valueColumn: "", function: "sum" })).toThrow();
    const many = Array.from({ length: 1025 }, (_, i) => `v${i}`).join(",");
    expect(() => pivotStep({ column: "m", valuesText: many, valueColumn: "a", function: "sum" })).toThrow();
  });

  it("replaces the pivot and value columns with the new columns and comes after group by in the form", () => {
    const step: TransformStep = { type: "pivot_column", column: "month", values: ["1", "2"], value_column: "amount", function: "sum" };
    expect(selectionAfterSteps(["region", "month", "amount"], [step])).toEqual(["region", "1", "2"]);
    const filter: TransformStep = { type: "filter", predicate: { op: "is_null", column: "x", negated: true } };
    const group: TransformStep = { type: "group_by", columns: ["a"], aggregates: [] };
    expect(fitsForm([filter, step])).toBe(true);
    expect(fitsForm([step, filter])).toBe(false);
    expect(fitsForm([group, step])).toBe(false);
    expect(fitsForm([step, { type: "select_columns", columns: ["region"] }])).toBe(false);
  });

  it("lists distinct values after the earlier steps, sorted by type then as text", () => {
    const filter: TransformStep = { type: "filter", predicate: { op: "is_null", column: "x", negated: true } };
    const steps = pivotValueSteps([filter], "month");
    expect(steps[0]).toBe(filter);
    expect(steps.map((s) => s.type)).toEqual(["filter", "select_columns", "filter", "remove_duplicates", "sort", "cast_column", "limit"]);
    const preview: TransformPreview = { columns: ["month"], truncated: false, rows: [[{ t: "Text", v: "1" }], [{ t: "Text", v: " " }], [{ t: "Text", v: "10" }]] };
    expect(pivotValuesFromPreview(preview)).toEqual({ values: ["1", "10"], more: false });
    const many: TransformPreview = { columns: ["m"], truncated: false, rows: Array.from({ length: 1025 }, (_, i) => [{ t: "Number", v: i }]) };
    expect(pivotValuesFromPreview(many)).toMatchObject({ more: true });
  });
});
