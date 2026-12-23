import { describe, expect, it, vi } from "vitest";
import { analysisOptions, defaultInputs, type AnalysisForm } from "./components/AnalysisDialog";

vi.mock("./i18n", () => ({ tr: (s: string) => s }));

const form: AnalysisForm = {
  kind: "t_paired", input: "A1:A9", input2: "B1:B9", byRows: true, labels: true, newSheet: true, output: "", alpha: "0.05", difference: "0",
  variance1: "", variance2: "", rows: "2", interval: "3", damping: "0.3", errors: false, summary: true, confidenceOn: false, confidence: "95",
  largestOn: false, largest: "1", smallestOn: false, smallest: "1", constantZero: false, residuals: false, standardized: false,
};

describe("data analysis dialog", () => {
  it("splits a two-column selection between two samples", () => {
    const area = { r0: 1, c0: 2, r1: 9, c1: 3 };
    expect(defaultInputs("t_paired", area)).toEqual(["B1:B9", "C1:C9"]);
    expect(defaultInputs("correlation", area)).toEqual(["B1:C9", ""]);
  });

  it("builds the request, ignoring fields of other tools", () => {
    expect(analysisOptions(form)).toEqual({
      tool: { kind: "t_paired", alpha: 0.05, difference: 0 },
      input: "A1:A9",
      input2: "B1:B9",
      by_rows: false,
      labels: true,
      output: null,
      overwrite: false,
    });
    expect(analysisOptions({ ...form, kind: "correlation", newSheet: false, output: "E1" })).toMatchObject({ input2: "", by_rows: true, output: "E1" });
  });

  it("says what is missing", () => {
    expect(analysisOptions({ ...form, alpha: "" })).toBe("숫자 입력란을 확인하세요.");
    expect(analysisOptions({ ...form, kind: "z_test" })).toBe("숫자 입력란을 확인하세요.");
    expect(analysisOptions({ ...form, input2: " " })).toBe("입력 범위를 입력하세요.");
    expect(analysisOptions({ ...form, newSheet: false })).toBe("출력 범위를 입력하세요.");
  });
});
