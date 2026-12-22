import { describe, expect, it } from "vitest";
import type { Viewport } from "./api";
import { buttonPosition, planTotals, shapeOf, suggestCharts, totalCells } from "./quickAnalysis";

/** A sheet from rows of text; numbers are numeric cells. Records what was read. */
function sheet(rows: string[][]) {
  const reads: number[] = [];
  const viewport = async (_s: number, r0: number, c0: number, r1: number, c1: number): Promise<Viewport> => {
    reads.push((r1 - r0 + 1) * (c1 - c0 + 1));
    const cells = [];
    for (let row = r0; row <= Math.min(r1, rows.length); row++)
      for (let col = c0; col <= c1; col++) {
        const text = rows[row - 1]?.[col - 1] ?? "";
        if (text) cells.push({ row, col, text, numeric: !Number.isNaN(Number(text)), error: false, bridge: false });
      }
    return { cells };
  };
  return { viewport, reads };
}

const DATA = [
  ["지역", "1분기", "2분기"],
  ["서울", "10", "20"],
  ["부산", "30", "40"],
];
const range = { r0: 1, c0: 1, r1: 3, c1: 3 };
const plan = (rows: string[][], fn: "sum" | "percent", dir: "below" | "right") =>
  planTotals({ sheet: 0, fn, dir, range, lastRow: rows.length, lastCol: 3, label: "합계", viewport: sheet(rows).viewport });

describe("quick analysis totals", () => {
  it("leaves names out and labels the row below", async () => {
    expect(await plan(DATA, "sum", "below")).toMatchObject({
      at: 4,
      adjacent: true,
      cells: [
        [4, 1, "합계"],
        [4, 2, "=SUM(B2:B3)"],
        [4, 3, "=SUM(C2:C3)"],
      ],
    });
  });

  it("takes the first empty row instead of overwriting", async () => {
    const p = await plan([...DATA, ["", "99"], ["메모"]], "sum", "below");
    expect(p).toMatchObject({ at: 6, adjacent: false });
  });

  it("writes to the right with a header", async () => {
    expect(await plan(DATA, "percent", "right")).toMatchObject({
      at: 4,
      target: { r0: 2, c0: 4, r1: 3, c1: 4 },
      cells: [
        [1, 4, "합계"],
        [2, 4, "=SUM(B2:C2)/SUM($B$2:$C$3)"],
        [3, 4, "=SUM(B3:C3)/SUM($B$2:$C$3)"],
      ],
    });
  });

  it("accumulates along the totals", () => {
    const body = { r0: 2, c0: 2, r1: 3, c1: 3 };
    expect(totalCells("running", "below", body, 4).map((c) => c[2])).toEqual(["=SUM($B2:B3)", "=SUM($B2:C3)"]);
    expect(totalCells("running", "right", body, 4).map((c) => c[2])).toEqual(["=SUM(B$2:C2)", "=SUM(B$2:C3)"]);
  });

  it("samples a large selection and refuses too many formulas", async () => {
    const s = sheet(DATA);
    const p = await planTotals({ sheet: 0, fn: "sum", dir: "right", range: { r0: 1, c0: 1, r1: 1_048_576, c1: 3 }, lastRow: 2_000_000, lastCol: 3, label: "", viewport: s.viewport });
    expect(p).toBe("tooLarge");
    expect(s.reads).toEqual([150]);
  });
});

describe("quick analysis charts and button", () => {
  const shape = async (rows: string[][]) => shapeOf(await sheet(rows).viewport(0, 1, 1, rows.length, rows[0].length), { r0: 1, c0: 1, r1: rows.length, c1: rows[0].length });

  it("suggests types that suit the data", async () => {
    expect(suggestCharts(await shape(DATA))).toEqual(["Column", "Bar"]);
    expect(suggestCharts(await shape([["품목", "값"], ["a", "1"], ["b", "2"]]))).toContain("Pie");
    expect(suggestCharts(await shape([["월", "값"], ["1월", "1"], ["2월", "2"]]))[0]).toBe("Line");
    expect(suggestCharts(await shape([["1", "2"], ["3", "4"]]))[0]).toBe("Scatter");
    expect(suggestCharts(await shape([["a"], ["b"]]))).toEqual([]);
  });

  it("stays clear of the fill handle and inside the view", () => {
    const view = { width: 500, height: 300 };
    for (const sel of [{ x: 10, y: 10, w: 100, h: 40 }, { x: 390, y: 250, w: 100, h: 45 }, { x: 0, y: 0, w: 900, h: 900 }]) {
      const at = buttonPosition(sel, view)!;
      const handle = { x: sel.x + sel.w - 1, y: sel.y + sel.h - 1 };
      const covers = handle.x + 5 > at.x && handle.x - 5 < at.x + 22 && handle.y + 5 > at.y && handle.y - 5 < at.y + 22;
      expect(covers).toBe(false);
      expect(at.x + 22).toBeLessThanOrEqual(view.width);
      expect(at.y + 22).toBeLessThanOrEqual(view.height);
    }
    expect(buttonPosition({ x: 600, y: 10, w: 10, h: 10 }, view)).toBeNull();
  });
});
