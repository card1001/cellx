import { describe, expect, it } from "vitest";
import type { TransformStep } from "./api";
import { conditionalDraft, conditionalStep, newConditionalRule, outputValue } from "./conditionalColumn";
import { describeStep, fitsForm } from "./transformSteps";

describe("conditional column", () => {
  const kinds = { amount: "Number", code: "Text" } as const;

  it("builds rules in order with typed comparison and output values", () => {
    const step = conditionalStep({
      asName: " band ",
      rules: [
        { column: "amount", test: "greater_than_or_equal", operand: "100", output: "large" },
        { column: "code", test: "starts_with", operand: "A-", output: "7" },
        { column: "code", test: "is_null", operand: "", output: "TRUE" },
        newConditionalRule(), // no column yet: ignored
      ],
      otherwise: "",
    }, { ...kinds });
    expect(step).toEqual({
      type: "conditional_column",
      as_name: "band",
      rules: [
        { condition: { op: "compare", column: "amount", operator: "greater_than_or_equal", value: { type: "number", value: 100 } }, value: { type: "text", value: "large" } },
        { condition: { op: "text_match", column: "code", mode: "starts_with", text: "A-", case_sensitive: false }, value: { type: "number", value: 7 } },
        { condition: { op: "is_null", column: "code", negated: false }, value: { type: "boolean", value: true } },
      ],
      default: null,
    });
    // A text column compared with digits stays a text comparison (codes like 001).
    const code = conditionalStep({ asName: "x", rules: [{ column: "code", test: "equal", operand: "001", output: "a" }], otherwise: "b" }, { ...kinds });
    expect(code?.type === "conditional_column" && code.rules[0].condition).toMatchObject({ value: { type: "text", value: "001" } });
    expect(code?.type === "conditional_column" && code.default).toEqual({ type: "text", value: "b" });
  });

  it("rejects incomplete rules and is skipped without any", () => {
    expect(conditionalStep({ asName: "x", rules: [], otherwise: "" }, {})).toBeNull();
    expect(() => conditionalStep({ asName: "x", rules: [{ column: "amount", test: "equal", operand: "abc", output: "1" }], otherwise: "" }, { ...kinds })).toThrow();
    expect(() => conditionalStep({ asName: "x", rules: [{ column: "amount", test: "equal", operand: "1", output: "" }], otherwise: "" }, { ...kinds })).toThrow();
    expect(() => conditionalStep({ asName: " ", rules: [{ column: "amount", test: "equal", operand: "1", output: "a" }], otherwise: "" }, { ...kinds })).toThrow();
    expect(outputValue(" 2.5 ")).toEqual({ type: "number", value: 2.5 });
    expect(outputValue("false")).toEqual({ type: "boolean", value: false });
  });

  it("round-trips through the form and shows in the step list", () => {
    const draft = { asName: "band", rules: [
      { column: "amount", test: "less_than" as const, operand: "10", output: "small" },
      { column: "code", test: "is_not_null" as const, operand: "", output: "coded" },
    ], otherwise: "0" };
    const step = conditionalStep(draft, { ...kinds })!;
    expect(conditionalDraft(step)).toEqual(draft);
    expect(describeStep(step)).toBe("조건 열: band: amount < 10 → small, … (그 외 0)");
    const trim: TransformStep = { type: "trim_column", column: "code" };
    const datePart: TransformStep = { type: "date_part", column: "d", part: "year", as_name: "y" };
    expect(fitsForm([trim, datePart, step])).toBe(true);
    expect(fitsForm([step, datePart])).toBe(false);
    const nested: TransformStep = { ...step, rules: [{ condition: { op: "or", conditions: [] }, value: { type: "number", value: 1 } }] } as TransformStep;
    expect(conditionalDraft(nested)).toBeNull();
    expect(fitsForm([nested])).toBe(false);
  });
});
