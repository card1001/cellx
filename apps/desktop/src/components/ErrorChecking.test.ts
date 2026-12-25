import { describe, expect, it } from "vitest";
import { DEFAULT_ERROR_PREFS, errorFixes, parseErrorPrefs } from "../errorCheck";
import { errorMenu, type ErrorActions } from "./ErrorChecking";

describe("오류 검사", () => {
  it("leaves empty references off and reads saved options", () => {
    expect(DEFAULT_ERROR_PREFS.rules).not.toContain("emptyCellReference");
    expect(parseErrorPrefs(null)).toEqual(DEFAULT_ERROR_PREFS);
    expect(parseErrorPrefs('{"background":false,"rules":["formula","nope"]}')).toEqual({ background: false, rules: ["formula"] });
    expect(errorFixes("twoDigitTextYear").map((f) => f.century)).toEqual([19, 20]);
    expect(errorFixes("evalError")).toEqual([]);
  });

  it("fixes the selection when the cell is in it, else the cell", async () => {
    const ranges: unknown[] = [];
    const actions = { fix: async (r: unknown) => void ranges.push(r), ignore: async () => {} } as unknown as ErrorActions;
    const error = { row: 2, col: 1, rule: "numberStoredAsText" as const, fix: null };
    const selection = { r0: 1, c0: 1, r1: 5, c1: 1 };
    const convert = (s: typeof selection) => errorMenu(error, s, actions).find((i) => i.label === "숫자로 변환")?.onClick?.();
    convert(selection);
    convert({ r0: 8, c0: 1, r1: 9, c1: 1 });
    expect(ranges).toEqual([selection, { r0: 2, c0: 1, r1: 2, c1: 1 }]);
  });
});
