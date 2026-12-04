import { describe, expect, it } from "vitest";
import type { TransformStep } from "./api";
import { computedDraft, computedStep, emptyComputedDraft } from "./computedColumn";
import { describeStep, fitsForm, selectionAfterSteps } from "./transformSteps";

describe("computed column", () => {
  it("builds column and number operands and round-trips through the form", () => {
    expect(computedStep(emptyComputedDraft())).toBeNull();
    const amount = computedStep({
      asName: " amount ", left: { kind: "column", value: "price" }, operator: "multiply", right: { kind: "column", value: "qty" }, round: "",
    })!;
    expect(amount).toEqual({
      type: "computed_column", as_name: "amount", left: { kind: "column", name: "price" }, operator: "multiply",
      right: { kind: "column", name: "qty" }, round: null,
    });
    const vat = computedStep({
      asName: "vat", left: { kind: "column", value: "amount" }, operator: "multiply", right: { kind: "number", value: "0.1" }, round: "-1",
    })!;
    expect(vat).toMatchObject({ right: { kind: "number", value: 0.1 }, round: -1 });
    for (const step of [amount, vat]) expect(computedStep(computedDraft(step)!)).toEqual(step);
    expect(describeStep(amount)).toBe("계산 열: amount = price × qty");
    expect(describeStep(vat)).toBe("계산 열: vat = amount × 0.1 (반올림 -1)");
  });

  it("rejects a missing column, a bad number or bad rounding digits", () => {
    const base = emptyComputedDraft();
    expect(() => computedStep({ ...base, asName: "x", left: { kind: "column", value: "a" } })).toThrow();
    expect(() => computedStep({ ...base, asName: "x", left: { kind: "column", value: "a" }, right: { kind: "number", value: "abc" } })).toThrow();
    expect(() => computedStep({ ...base, asName: "x", left: { kind: "column", value: "a" }, right: { kind: "number", value: "2" }, round: "16" })).toThrow();
    expect(() => computedStep({ ...base, asName: "x", left: { kind: "column", value: "a" }, right: { kind: "number", value: "2" }, round: "1.5" })).toThrow();
  });

  it("sits between date part and conditional column and adds its column to the selection", () => {
    const step = computedStep({
      asName: "amount", left: { kind: "column", value: "price" }, operator: "add", right: { kind: "number", value: "1" }, round: "",
    })!;
    const datePart: TransformStep = { type: "date_part", column: "d", part: "year", as_name: "year" };
    const conditional: TransformStep = { type: "conditional_column", as_name: "band", rules: [], default: null };
    expect(fitsForm([datePart, step])).toBe(true);
    expect(fitsForm([step, datePart])).toBe(false);
    expect(fitsForm([step, conditional])).toBe(true);
    expect(selectionAfterSteps(["price"], [step])).toEqual(["price", "amount"]);
  });
});
