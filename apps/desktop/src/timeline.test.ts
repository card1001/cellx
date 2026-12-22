import { describe, expect, it } from "vitest";
import { barPeriods, periodIndex, periodRange, selectionText, spanOf } from "./timeline";

describe("timeline periods", () => {
  it("numbers years, quarters, months and days", () => {
    expect(periodRange("Years", periodIndex("Years", "2026-05-05"))).toEqual(["2026-01-01", "2026-12-31"]);
    expect(periodRange("Quarters", periodIndex("Quarters", "2026-05-05"))).toEqual(["2026-04-01", "2026-06-30"]);
    expect(periodRange("Months", periodIndex("Months", "2024-02-10"))).toEqual(["2024-02-01", "2024-02-29"]);
    expect(periodRange("Days", periodIndex("Days", "2026-12-31") + 1)).toEqual(["2027-01-01", "2027-01-01"]);
  });

  it("shows whole years around the data", () => {
    expect(barPeriods("Months", ["2025-11-03", "2026-02-01"]).count).toBe(24);
    expect(barPeriods("Days", ["2026-03-01", "2026-03-02"]).count).toBe(365);
    expect(barPeriods("Years", [null, undefined]).count).toBe(0);
  });

  it("spans a drag and extends with Shift", () => {
    const m = (d: string) => periodIndex("Months", d);
    expect(spanOf("Months", m("2026-03-01"), m("2026-01-01"))).toEqual(["2026-01-01", "2026-03-31"]);
    expect(spanOf("Months", m("2026-05-01"), m("2026-05-01"), ["2026-01-01", "2026-01-31"])).toEqual(["2026-01-01", "2026-05-31"]);
  });

  it("names whole periods and gives dates otherwise", () => {
    expect(selectionText("Quarters", "2026-01-01", "2026-06-30", "en-US")).toBe("2026 Q1 ~ 2026 Q2");
    expect(selectionText("Months", "2026-01-15", "2026-01-31", "en-US")).toBe("2026-01-15 ~ 2026-01-31");
  });
});
