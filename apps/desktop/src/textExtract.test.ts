import { describe, expect, it } from "vitest";
import type { TransformStep } from "./api";
import { emptyExtractDraft, extractDraft, extractStep } from "./textExtract";
import { describeStep, fitsForm, selectionAfterSteps } from "./transformSteps";

describe("extract text", () => {
  it("builds each kind of extract and round-trips through the form", () => {
    expect(extractStep(emptyExtractDraft())).toBeNull();
    const domain = extractStep({ column: "email", choice: "after", amount: "@", asName: " domain " });
    expect(domain).toEqual({ type: "extract_text", column: "email", extract: { kind: "after", delimiter: "@", from_end: false }, as_name: "domain" });
    const tld = extractStep({ column: "email", choice: "after_last", amount: ".", asName: "" })!;
    expect(tld).toMatchObject({ extract: { kind: "after", delimiter: ".", from_end: true }, as_name: null });
    const prefix = extractStep({ column: "code", choice: "first", amount: "3", asName: "prefix" })!;
    expect(prefix).toMatchObject({ extract: { kind: "first", count: 3 } });
    for (const step of [domain!, tld, prefix]) expect(extractStep(extractDraft(step)!)).toEqual(step);
    expect(describeStep(domain!)).toBe('텍스트 추출: email → domain: 첫 구분자 뒤 (TEXTAFTER) "@"');
  });

  it("rejects a bad count or an empty delimiter", () => {
    expect(() => extractStep({ column: "code", choice: "last", amount: "0", asName: "" })).toThrow();
    expect(() => extractStep({ column: "code", choice: "first", amount: "1.5", asName: "" })).toThrow();
    expect(() => extractStep({ column: "code", choice: "before", amount: "", asName: "" })).toThrow();
  });

  it("sits after letter case in the form and adds its new column to the selection", () => {
    const step = extractStep({ column: "email", choice: "after", amount: "@", asName: "domain" })!;
    const letterCase: TransformStep = { type: "change_case", column: "email", case: "lower" };
    expect(fitsForm([letterCase, step])).toBe(true);
    expect(fitsForm([step, letterCase])).toBe(false);
    expect(selectionAfterSteps(["email"], [step])).toEqual(["email", "domain"]);
    const inPlace = extractStep({ column: "email", choice: "after", amount: "@", asName: "" })!;
    expect(selectionAfterSteps(["email"], [inPlace])).toEqual(["email"]);
  });
});
